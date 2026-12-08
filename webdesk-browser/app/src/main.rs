//! Webdesk Browser: a tabbed web browser for the Home Assistant side panel.
//!
//! Runs behind Home Assistant ingress. Access control is delegated to Home Assistant: only the
//! Supervisor ingress gateway (172.30.32.2) may connect, so there is no login of our own.
//! The reverse proxy (`proxy.rs`) is shared with the webdesk project.

mod dns;
mod proxy;

use axum::{
    Json, Router,
    extract::{ConnectInfo, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{any, get},
};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
};
use tower_http::services::ServeDir;

/// Authentication is done by Home Assistant ingress (see `peer_guard`).
mod auth {
    use crate::AppState;
    use axum::http::HeaderMap;

    pub fn is_authenticated(_state: &AppState, _headers: &HeaderMap) -> bool {
        true
    }
}

#[derive(Clone)]
pub struct AppState {
    pub http: reqwest::Client,
    /// Upstream cookies of proxied sites (shared with the WebSocket proxy).
    pub jar: Arc<reqwest::cookie::Jar>,
    data_dir: Arc<PathBuf>,
    static_dir: Arc<PathBuf>,
    write_lock: Arc<tokio::sync::Mutex<()>>,
    allow_invalid_certs: bool,
    log_level: Arc<String>,
    dns: dns::Dns,
    dns_warnings: Arc<Vec<String>>,
}

/// Open the upstream side of a proxied WebSocket, resolving the host with our own DNS settings
/// (the default `connect_async` would use the system resolver only).
pub async fn ws_connect(
    state: &AppState,
    request: axum::http::Request<()>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::Error,
> {
    use tokio_tungstenite::tungstenite::Error;
    let io = |msg: String| Error::Io(std::io::Error::other(msg));
    let uri = request.uri().clone();
    let host = uri
        .host()
        .ok_or_else(|| io("websocket url without host".into()))?;
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("wss") {
            443
        } else {
            80
        });
    let ips = state
        .dns
        .lookup(host.trim_matches(['[', ']']))
        .await
        .map_err(|e| {
            io(format!(
                "dns error: failed to lookup address information for {host}: {e}"
            ))
        })?;
    let mut last = None;
    for ip in ips {
        match tokio::net::TcpStream::connect((ip, port)).await {
            Ok(stream) => {
                return tokio_tungstenite::client_async_tls(request, stream)
                    .await
                    .map(|(s, _)| s);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(Error::Io(
        last.unwrap_or_else(|| std::io::Error::other("no address")),
    ))
}

/// JSON error body: `{"error": "message"}`.
pub fn api_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

/// Only the Supervisor ingress gateway may talk to us (set `ALLOWED_PEER=any` for local dev).
async fn peer_guard(
    State(allowed): State<Option<IpAddr>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    match allowed {
        Some(ip) if peer.ip() != ip => api_error(
            StatusCode::FORBIDDEN,
            "only reachable through Home Assistant (ingress)",
        ),
        _ => next.run(req).await,
    }
}

// ---- start page / static ----

/// Serve index.html with a `<base>` so relative URLs work under the ingress path.
async fn index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let ing = headers
        .get("x-ingress-path")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_end_matches('/'))
        .filter(|v| {
            v.starts_with("/api/hassio_ingress/")
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        })
        .unwrap_or("");
    match tokio::fs::read_to_string(state.static_dir.join("index.html")).await {
        Ok(html) => (
            [(header::CACHE_CONTROL, "no-cache")],
            Html(html.replace("__BASE__", &format!("{ing}/"))),
        )
            .into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- diagnostics ----

async fn info(State(state): State<AppState>, headers: HeaderMap) -> Response {
    Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "ingress_path": headers.get("x-ingress-path").and_then(|v| v.to_str().ok()),
        "forwarded_for": headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()),
        "allow_invalid_certs": state.allow_invalid_certs,
        "log_level": state.log_level.as_str(),
        "dns_servers": state.dns.servers().iter().map(|i| i.to_string()).collect::<Vec<_>>(),
        "dns_warnings": &*state.dns_warnings,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ResolveQuery {
    host: String,
}

/// Resolve a host with both the configured and the system DNS (diagnostics).
async fn resolve(State(state): State<AppState>, Query(q): Query<ResolveQuery>) -> Response {
    let host = q.host.trim().trim_matches(['[', ']']);
    let valid = !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._:".contains(c));
    if !valid {
        return api_error(StatusCode::BAD_REQUEST, "invalid host");
    }
    Json(state.dns.diagnose(host).await).into_response()
}

// ---- favorites ----

#[derive(Serialize, Deserialize, Clone)]
struct Favorite {
    name: String,
    url: String,
}

fn favorites_path(state: &AppState) -> PathBuf {
    state.data_dir.join("favorites.json")
}

async fn get_favorites(State(state): State<AppState>) -> Response {
    let list: Vec<Favorite> = tokio::fs::read_to_string(favorites_path(&state))
        .await
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    Json(list).into_response()
}

/// Replace the whole list (the UI edits it as a unit).
async fn put_favorites(State(state): State<AppState>, Json(list): Json<Vec<Favorite>>) -> Response {
    if list.len() > 500 {
        return api_error(StatusCode::BAD_REQUEST, "too many favorites (max 500)");
    }
    for f in &list {
        let url_ok = f.url.starts_with("http://") || f.url.starts_with("https://");
        if !url_ok || f.url.len() > 2048 || f.name.trim().is_empty() || f.name.len() > 200 {
            return api_error(
                StatusCode::BAD_REQUEST,
                format!("invalid favorite: {}", f.name),
            );
        }
    }
    let _guard = state.write_lock.lock().await;
    let path = favorites_path(&state);
    let tmp = path.with_extension("tmp");
    let json = serde_json::to_string_pretty(&list).unwrap_or_default();
    let res = match tokio::fs::write(&tmp, json).await {
        Ok(()) => tokio::fs::rename(&tmp, &path).await,
        Err(e) => Err(e),
    };
    match res {
        Ok(()) => Json(serde_json::json!({"ok": true})).into_response(),
        Err(e) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cannot save: {e}"),
        ),
    }
}

/// Resolves on SIGTERM / Ctrl-C so `docker stop` is immediate (we run as PID 1).
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() {
    let version = env!("CARGO_PKG_VERSION");
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("webdesk-browser {version}");
        return;
    }
    // Printed before anything else so the add-on log is never empty.
    println!("webdesk-browser {version}: starting");

    let data_dir = PathBuf::from(env_or("DATA_DIR", "/data"));
    let static_dir = PathBuf::from(env_or("STATIC_DIR", "static"));
    let listen = env_or("LISTEN", "0.0.0.0:8099");
    let allowed: Option<IpAddr> = match env_or("ALLOWED_PEER", "172.30.32.2").as_str() {
        "any" => {
            tracing::warn!("ALLOWED_PEER=any: access control disabled (development only)");
            None
        }
        ip => Some(
            ip.parse()
                .expect("ALLOWED_PEER must be an IP address or 'any'"),
        ),
    };

    // Add-on options written by the Supervisor.
    let options: serde_json::Value = std::fs::read_to_string(data_dir.join("options.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let log_level = match options["log_level"].as_str() {
        Some(l @ ("debug" | "info" | "warn")) => l.to_string(),
        _ => "info".to_string(),
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| format!("webdesk_browser={log_level}").into()),
        )
        .init();
    let allow_invalid_certs = options["allow_invalid_certs"].as_bool().unwrap_or(false);
    if allow_invalid_certs {
        tracing::warn!(
            "TLS certificate verification is DISABLED for proxied sites (add-on option)"
        );
    }

    // Optional DNS servers (primary, then secondary), queried before the system resolver.
    let mut dns_warnings = Vec::new();
    let mut servers = Vec::new();
    for key in ["dns_primary", "dns_secondary"] {
        match dns::parse_server(options[key].as_str()) {
            Ok(Some(ip)) if !servers.contains(&ip) => servers.push(ip),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("{key}: {e}");
                dns_warnings.push(format!("{key}: {e}"));
            }
        }
    }
    let dns = dns::Dns::new(servers).unwrap_or_else(|e| {
        tracing::warn!("{e}; using the system resolver");
        dns_warnings.push(e);
        dns::Dns::new(Vec::new()).expect("system resolver")
    });
    if dns.is_custom() {
        tracing::info!("custom DNS servers: {:?}", dns.servers());
    }

    let jar = Arc::new(reqwest::cookie::Jar::default());
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_provider(jar.clone())
        .danger_accept_invalid_certs(allow_invalid_certs);
    if dns.is_custom() {
        builder = builder.dns_resolver(Arc::new(dns.clone()));
    }
    let http = builder.build().expect("http client");
    let state = AppState {
        http,
        jar,
        data_dir: Arc::new(data_dir),
        static_dir: Arc::new(static_dir.clone()),
        write_lock: Arc::default(),
        allow_invalid_certs,
        log_level: Arc::new(log_level),
        dns,
        dns_warnings: Arc::new(dns_warnings),
    };

    let app = Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/api/info", get(info))
        .route("/api/resolve", get(resolve))
        .route("/api/favorites", get(get_favorites).put(put_favorites))
        .route("/proxy/{origin}", any(proxy::handle_root))
        .route("/proxy/{origin}/", any(proxy::handle_root))
        .route("/proxy/{origin}/{*path}", any(proxy::handle))
        .fallback_service(ServeDir::new(static_dir))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            proxy::referer_route,
        ))
        .layer(middleware::from_fn_with_state(allowed, peer_guard))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .unwrap_or_else(|e| {
            eprintln!("cannot bind {listen}: {e}");
            std::process::exit(1);
        });
    tracing::info!(
        "webdesk-browser {} listening on {listen}",
        env!("CARGO_PKG_VERSION")
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("server error");
}
