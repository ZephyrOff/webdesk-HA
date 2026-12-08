//! Reverse proxy for arbitrary http(s) URLs (best-effort rewriting).
//!
//! The upstream origin is hex-encoded in the path: `/proxy/<hex(origin)>/<path>`.
//! Only an authenticated user can reach it; it can contact anything the server can.
//!
//! HTML/CSS responses are rewritten so that root-relative URLs stay under the prefix, and
//! a script is injected that (a) restores the page's *real* path in `location` so SPA
//! routers keep working and (b) redirects fetch/XHR/dynamic elements through the proxy.

use crate::{AppState, api_error};
use axum::{
    body::Body,
    extract::{
        FromRequestParts, Path, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use reqwest::cookie::CookieStore;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest};

const SHIM: &str = include_str!("proxy_shim.js");

pub async fn handle_root(
    state: State<AppState>,
    Path(origin): Path<String>,
    req: Request,
) -> Response {
    let raw = raw_path_after(&req, &origin);
    forward(state.0, origin, raw, req).await
}

pub async fn handle(
    state: State<AppState>,
    Path((origin, _path)): Path<(String, String)>,
    req: Request,
) -> Response {
    let raw = raw_path_after(&req, &origin);
    forward(state.0, origin, raw, req).await
}

/// The still percent-encoded path after `/proxy/<origin>`.
fn raw_path_after(req: &Request, origin: &str) -> String {
    req.uri()
        .path()
        .strip_prefix(&format!("/proxy/{origin}"))
        .unwrap_or("")
        .to_string()
}

/// Requests that escaped the prefix (e.g. a module `import('/x.js')`) are recognised by their
/// Referer, which points into `/proxy/<hex>/...`, and are sent to that upstream instead.
pub async fn referer_route(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let origin = (!req.uri().path().starts_with("/proxy/"))
        .then(|| req.headers().get(header::REFERER))
        .flatten()
        .and_then(|v| v.to_str().ok())
        .and_then(|r| Url::parse(r).ok())
        .and_then(|u| {
            let rest = u.path().strip_prefix("/proxy/")?;
            Some(rest.split('/').next()?.to_string())
        })
        .filter(|o| decode_origin(o).is_some());
    match origin {
        Some(o) if crate::auth::is_authenticated(&state, req.headers()) => {
            let raw = req.uri().path().to_string();
            forward(state, o, raw, req).await
        }
        _ => next.run(req).await,
    }
}

/// Path under which the whole app is mounted by a front proxy (Home Assistant ingress sets
/// `X-Ingress-Path: /api/hassio_ingress/<token>`); empty when served at the root.
fn ingress_path(headers: &HeaderMap) -> String {
    headers
        .get("x-ingress-path")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_end_matches('/'))
        .filter(|v| {
            v.starts_with("/api/hassio_ingress/")
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        })
        .unwrap_or("")
        .to_string()
}

/// Headers describing the hop to *us* (not to the upstream); upstream servers such as Home
/// Assistant reject requests carrying `X-Forwarded-*` from an untrusted proxy.
fn is_proxy_header(name: &str) -> bool {
    name.starts_with("x-forwarded-")
        || matches!(
            name,
            "forwarded" | "x-real-ip" | "x-ingress-path" | "x-hass-source"
        )
        || name.starts_with("x-hass-")
}

const HOP_BY_HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailers",
    "transfer-encoding",
    "upgrade",
];

async fn forward(state: AppState, origin: String, raw_path: String, req: Request) -> Response {
    let Some(base) = decode_origin(&origin) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid proxy origin");
    };
    let ing = ingress_path(req.headers());
    let prefix = format!("{ing}/proxy/{origin}");
    // The raw (still percent-encoded) path, so upstream sees exactly what the page asked for.
    let mut url = format!(
        "{base}{}",
        if raw_path.is_empty() { "/" } else { &raw_path }
    );
    if let Some(q) = req.uri().query() {
        url.push('?');
        url.push_str(q);
    }
    let Ok(req_url) = Url::parse(&url) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid upstream url");
    };

    if req
        .headers()
        .get(header::UPGRADE)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
    {
        return ws_proxy(state, base, req_url, req).await;
    }

    let (parts, body) = req.into_parts();
    let wants_html = parts
        .headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"));
    let mut headers = HeaderMap::new();
    for (k, v) in &parts.headers {
        let n = k.as_str();
        // The webdesk session cookie is never forwarded; upstream cookies come from the jar.
        if HOP_BY_HOP.contains(&n)
            || is_proxy_header(n)
            || matches!(
                n,
                "host" | "cookie" | "accept-encoding" | "content-length" | "origin" | "referer"
            )
        {
            continue;
        }
        headers.append(k.clone(), v.clone());
    }
    // Many servers refuse cross-site writes without a matching Origin/Referer.
    if let Ok(v) = HeaderValue::from_str(&format!("{base}/")) {
        headers.insert(header::REFERER, v);
    }
    if parts.method != Method::GET
        && parts.method != Method::HEAD
        && let Ok(v) = HeaderValue::from_str(&base)
    {
        headers.insert(header::ORIGIN, v);
    }

    let body = reqwest::Body::wrap_stream(body.into_data_stream());
    let method = parts.method.clone();
    let upstream = match state
        .http
        .request(parts.method, req_url.clone())
        .headers(headers)
        .body(body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let cause = error_chain(&e);
            tracing::warn!(%method, url = %req_url, "proxy: upstream request failed: {cause}");
            return if wants_html {
                error_page(&req_url, &cause)
            } else {
                api_error(StatusCode::BAD_GATEWAY, format!("upstream error: {cause}"))
            };
        }
    };

    let status = upstream.status();
    let mut out = HeaderMap::new();
    for (k, v) in upstream.headers() {
        let n = k.as_str();
        if HOP_BY_HOP.contains(&n)
            || matches!(
                n,
                "x-frame-options"
                    | "content-security-policy"
                    | "content-security-policy-report-only"
                    | "content-length"
                    | "content-encoding" // reqwest already decoded the body
                    | "set-cookie" // kept server-side in the cookie jar
                    | "strict-transport-security"
            )
        {
            continue;
        }
        if n == "location"
            && let Some(loc) = v
                .to_str()
                .ok()
                .and_then(|l| rewrite_location(l, &base, &prefix, &ing))
            && let Ok(hv) = HeaderValue::from_str(&loc)
        {
            out.append(header::LOCATION, hv);
            continue;
        }
        out.append(k.clone(), v.clone());
    }

    let ctype = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_html = ctype.starts_with("text/html");
    let is_css = ctype.starts_with("text/css");
    // Documents and errors are logged at info level, everything else only in debug mode.
    if is_html || status.as_u16() >= 400 {
        tracing::info!(%method, url = %req_url, status = status.as_u16(), content_type = %ctype, "proxy");
    } else {
        tracing::debug!(%method, url = %req_url, status = status.as_u16(), content_type = %ctype, "proxy");
    }
    // Rewriting works on UTF-8 text; other declared charsets are passed through untouched.
    let utf8 = !ctype.contains("charset=") || ctype.contains("utf-8") || ctype.contains("utf8");

    let mut resp = if (is_html || is_css) && utf8 {
        let bytes = match upstream.bytes().await {
            Ok(b) => b,
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, format!("upstream error: {e}")),
        };
        match String::from_utf8(bytes.to_vec()) {
            Ok(text) => {
                let ctx = Ctx {
                    prefix: &prefix,
                    base: &base,
                    ing: &ing,
                };
                let body = if is_html {
                    rewrite_html(&text, &ctx, &req_url)
                } else {
                    ctx.rewrite_css(&text)
                };
                Response::new(Body::from(body))
            }
            Err(_) => Response::new(Body::from(bytes)),
        }
    } else {
        Response::new(Body::from_stream(upstream.bytes_stream()))
    };
    *resp.status_mut() = status;
    *resp.headers_mut() = out;
    resp
}

/// `outer: inner: innermost` rendering of an error and its sources (reqwest hides the cause,
/// e.g. the DNS failure, behind "error sending request").
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        source = cause.source();
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A readable page instead of a blank frame when the upstream cannot be reached.
fn error_page(url: &Url, cause: &str) -> Response {
    let hint = if cause.contains("dns error") || cause.contains("lookup address") {
        "Le nom d'hôte n'a pas pu être résolu (DNS) : vérifiez l'adresse saisie et la configuration DNS."
    } else if cause.contains("certificate") || cause.contains("Certificate") {
        "Le certificat HTTPS du site n'est pas accepté (auto-signé ou expiré)."
    } else if cause.contains("timed out") || cause.contains("Connect") {
        "Le site ne répond pas : vérifiez l'adresse, le port et que le service est démarré."
    } else {
        "Le site n'a pas pu être contacté."
    };
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Site injoignable</title>\
<body style=\"font:15px system-ui,sans-serif;margin:0;padding:48px 24px;background:#fafafa;color:#222\">\
<div style=\"max-width:640px;margin:auto\"><h1 style=\"font-weight:500\">Impossible de joindre ce site</h1>\
<p><b>{}</b></p><p>{}</p>\
<pre style=\"white-space:pre-wrap;background:#eee;padding:12px;border-radius:6px;font-size:13px\">{}</pre></div>",
        html_escape(url.as_str()),
        hint,
        html_escape(cause)
    );
    let mut resp = Response::new(Body::from(body));
    *resp.status_mut() = StatusCode::BAD_GATEWAY;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    resp
}

/// Relay a WebSocket: accept the browser side, connect to the upstream, pump both ways.
async fn ws_proxy(state: AppState, base: String, req_url: Url, req: Request) -> Response {
    let (mut parts, _) = req.into_parts();
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    let mut ws_url = req_url.clone();
    let _ = ws_url.set_scheme(if req_url.scheme() == "https" {
        "wss"
    } else {
        "ws"
    });
    let protocols: Vec<String> = parts
        .headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(',').map(|p| p.trim().to_string()))
        .filter(|p| !p.is_empty())
        .collect();
    let cookie = state.jar.cookies(&req_url);
    let ua = parts.headers.get(header::USER_AGENT).cloned();
    tracing::info!(url = %ws_url, "websocket proxied");
    let st = state.clone();
    upgrade
        .protocols(protocols.clone())
        .on_upgrade(move |client| async move {
            let built = ws_url.as_str().into_client_request().map(|mut rq| {
                let h = rq.headers_mut();
                if let Ok(v) = HeaderValue::from_str(&base) {
                    h.insert(header::ORIGIN, v);
                }
                if let Some(c) = cookie {
                    h.insert(header::COOKIE, c);
                }
                if let Some(ua) = ua {
                    h.insert(header::USER_AGENT, ua);
                }
                if !protocols.is_empty()
                    && let Ok(v) = HeaderValue::from_str(&protocols.join(", "))
                {
                    h.insert(header::SEC_WEBSOCKET_PROTOCOL, v);
                }
                rq
            });
            let upstream = match built {
                Ok(rq) => crate::ws_connect(&st, rq).await,
                Err(e) => Err(e),
            };
            match upstream {
                Ok(up) => pump(client, up).await,
                Err(e) => tracing::warn!("websocket upstream error: {e}"),
            }
        })
}

async fn pump(
    client: WebSocket,
    upstream: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) {
    let (mut c_tx, mut c_rx) = client.split();
    let (mut u_tx, mut u_rx) = upstream.split();
    loop {
        tokio::select! {
            m = c_rx.next() => {
                let out = match m {
                    Some(Ok(Message::Text(t))) => tungstenite::Message::Text(t.as_str().into()),
                    Some(Ok(Message::Binary(b))) => tungstenite::Message::Binary(b),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break, // closed or error
                };
                if u_tx.send(out).await.is_err() { break; }
            }
            m = u_rx.next() => {
                let out = match m {
                    Some(Ok(tungstenite::Message::Text(t))) => Message::Text(t.as_str().into()),
                    Some(Ok(tungstenite::Message::Binary(b))) => Message::Binary(b),
                    Some(Ok(tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_))) => continue,
                    _ => break,
                };
                if c_tx.send(out).await.is_err() { break; }
            }
        }
    }
    let _ = c_tx.close().await;
    let _ = u_tx.close().await;
}

fn rewrite_location(loc: &str, base: &str, prefix: &str, ing: &str) -> Option<String> {
    if let Some(rest) = loc.strip_prefix(base) {
        Some(format!("{prefix}{rest}"))
    } else if loc.starts_with('/') && !loc.starts_with("//") {
        Some(format!("{prefix}{loc}"))
    } else {
        // Redirect to another origin: keep the user inside the proxy.
        let url = Url::parse(loc).ok()?;
        let origin = clean_origin(&url)?;
        let rest = &loc[origin.len()..];
        Some(format!("{ing}/proxy/{}{rest}", hex_encode(&origin)))
    }
}

/// `scheme://host[:port]` of an http(s) URL.
fn clean_origin(url: &Url) -> Option<String> {
    matches!(url.scheme(), "http" | "https").then_some(())?;
    url.host_str()?;
    Some(url.origin().ascii_serialization())
}

fn hex_encode(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn decode_origin(hex: &str) -> Option<String> {
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    clean_origin(&Url::parse(&String::from_utf8(bytes?).ok()?).ok()?)
}

/// `/proxy/<hex>` form of an absolute URL (for `<base>` resolution).
fn proxied(url: &Url, own_prefix: &str, own_base: &str, ing: &str) -> String {
    let rest = format!(
        "{}{}",
        url.path(),
        url.query().map(|q| format!("?{q}")).unwrap_or_default()
    );
    match clean_origin(url) {
        Some(o) if o == own_base => format!("{own_prefix}{rest}"),
        Some(o) => format!("{ing}/proxy/{}{rest}", hex_encode(&o)),
        None => url.to_string(),
    }
}

struct Ctx<'a> {
    prefix: &'a str,
    base: &'a str,
    /// Mount path of the whole app (see `ingress_path`).
    ing: &'a str,
}

impl Ctx<'_> {
    /// Map one URL found in a document to its proxied form (other URLs are left alone).
    fn map_url(&self, v: &str) -> String {
        let t = v.trim_start();
        if t.starts_with("//") {
            return v.to_string();
        }
        if t.starts_with('/') {
            return format!("{}{t}", self.prefix);
        }
        if let Some(rest) = t.strip_prefix(self.base)
            && (rest.is_empty() || rest.starts_with(['/', '?', '#']))
        {
            let sep = if rest.starts_with('/') { "" } else { "/" };
            return format!("{}{sep}{rest}", self.prefix);
        }
        v.to_string()
    }

    fn map_srcset(&self, v: &str) -> String {
        v.split(',')
            .map(|cand| {
                let lead = cand.len() - cand.trim_start().len();
                let c = cand.trim_start();
                match c.split_once(char::is_whitespace) {
                    Some((u, d)) => format!("{}{} {d}", &cand[..lead], self.map_url(u)),
                    None => format!("{}{}", &cand[..lead], self.map_url(c)),
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Rewrite `url(...)` and `@import "..."` references in a stylesheet.
    fn rewrite_css(&self, css: &str) -> String {
        let lower = css.to_ascii_lowercase();
        let mut out = String::with_capacity(css.len());
        let mut i = 0;
        while i < css.len() {
            let u = lower[i..].find("url(").map(|p| (i + p, 4, true));
            let m = lower[i..].find("@import").map(|p| (i + p, 7, false));
            let Some((at, len, is_url)) = [u, m].into_iter().flatten().min_by_key(|x| x.0) else {
                break;
            };
            let mut j = at + len;
            out.push_str(&css[i..j]);
            let ws = css[j..].len() - css[j..].trim_start().len();
            out.push_str(&css[j..j + ws]);
            j += ws;
            let quote = css[j..].chars().next().filter(|c| *c == '"' || *c == '\'');
            let start = j + quote.map_or(0, |_| 1);
            let end = match quote {
                Some(q) => css[start..].find(q).map(|p| start + p),
                None if is_url => css[start..].find(')').map(|p| start + p),
                None => None,
            };
            let Some(end) = end else {
                i = j;
                continue;
            };
            out.push_str(&css[j..start]);
            out.push_str(&self.map_url(css[start..end].trim()));
            i = end;
        }
        out.push_str(&css[i..]);
        out
    }

    fn style_attr(&self, v: &str) -> String {
        self.rewrite_css(v)
    }
}

/// An attribute: name and optional (value, quote char).
type Attr<'a> = (&'a str, Option<(&'a str, Option<char>)>);

/// Attributes holding a single URL.
const URL_ATTRS: [&str; 6] = ["href", "src", "action", "formaction", "poster", "data"];

fn esc_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;")
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap_or_default()
        .replace('<', "\\u003c")
}

/// Walk the HTML tag by tag: rewrite URL attributes, drop CSP meta tags and `integrity`
/// attributes, fix `<base>`, rewrite `<style>` contents, then inject `<base>` + the shim.
fn rewrite_html(html: &str, ctx: &Ctx, req_url: &Url) -> String {
    let lower = html.to_ascii_lowercase(); // same byte offsets as `html`
    let b = html.as_bytes();
    let mut out = String::with_capacity(html.len() + 4096);
    let (mut i, mut inject_at, mut has_base) = (0, None::<usize>, false);

    while i < b.len() {
        if b[i] != b'<' {
            let j = html[i..].find('<').map_or(b.len(), |p| i + p);
            out.push_str(&html[i..j]);
            i = j;
            continue;
        }
        if html[i..].starts_with("<!--") {
            let j = html[i + 4..].find("-->").map_or(b.len(), |p| i + 4 + p + 3);
            out.push_str(&html[i..j]);
            i = j;
            continue;
        }
        if !b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
            // closing tag, doctype, or a stray '<'
            let j = html[i + 1..].find('>').map_or(b.len(), |p| i + 1 + p + 1);
            out.push_str(&html[i..j]);
            i = j;
            continue;
        }

        // Opening tag: parse name and attributes.
        let mut j = i + 1;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-') {
            j += 1;
        }
        let name = &lower[i + 1..j];
        let mut attrs: Vec<Attr> = Vec::new();
        let mut self_closing = false;
        loop {
            while j < b.len() && (b[j].is_ascii_whitespace() || b[j] == b'/') {
                self_closing = b[j] == b'/';
                j += 1;
            }
            if j >= b.len() {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            self_closing = false;
            let s = j;
            while j < b.len() && !b[j].is_ascii_whitespace() && !matches!(b[j], b'=' | b'>' | b'/')
            {
                j += 1;
            }
            if j == s {
                j += 1; // stray character: skip to guarantee progress
                continue;
            }
            let an = &html[s..j];
            let mut k = j;
            while k < b.len() && b[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < b.len() && b[k] == b'=' {
                k += 1;
                while k < b.len() && b[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
                    let q = b[k] as char;
                    let vs = k + 1;
                    let ve = html[vs..].find(q).map_or(b.len(), |p| vs + p);
                    attrs.push((an, Some((&html[vs..ve], Some(q)))));
                    j = (ve + 1).min(b.len());
                } else {
                    let vs = k;
                    while k < b.len() && !b[k].is_ascii_whitespace() && b[k] != b'>' {
                        k += 1;
                    }
                    attrs.push((an, Some((&html[vs..k], None))));
                    j = k;
                }
            } else {
                attrs.push((an, None));
            }
        }
        let tag_end = j;

        // A CSP given through <meta> would block our injected script and framing.
        let csp_meta = name == "meta"
            && attrs.iter().any(|(n, v)| {
                n.eq_ignore_ascii_case("http-equiv")
                    && v.is_some_and(|(v, _)| {
                        v.to_ascii_lowercase().contains("content-security-policy")
                    })
            });
        if csp_meta {
            i = tag_end;
            continue;
        }

        out.push('<');
        out.push_str(&html[i + 1..i + 1 + name.len()]);
        for (an, val) in &attrs {
            let al = an.to_ascii_lowercase();
            if al == "integrity" {
                continue; // rewritten resources would fail subresource integrity
            }
            out.push(' ');
            out.push_str(an);
            let Some((v, q)) = val else { continue };
            let new = if name == "base" && al == "href" {
                has_base = true;
                match req_url.join(v) {
                    Ok(u) => proxied(&u, ctx.prefix, ctx.base, ctx.ing),
                    Err(_) => (*v).to_string(),
                }
            } else if URL_ATTRS.contains(&al.as_str()) {
                ctx.map_url(v)
            } else if al == "srcset" || al == "imagesrcset" {
                ctx.map_srcset(v)
            } else if al == "style" {
                ctx.style_attr(v)
            } else {
                (*v).to_string()
            };
            let quote = q.unwrap_or('"');
            out.push('=');
            out.push(quote);
            if name == "base" && al == "href" {
                out.push_str(&esc_attr(&new));
            } else if q.is_none() && new.contains('"') {
                out.push_str(&new.replace('"', "&quot;"));
            } else {
                out.push_str(&new);
            }
            out.push(quote);
        }
        if self_closing {
            out.push('/');
        }
        out.push('>');
        i = tag_end;

        if (name == "head" || name == "html") && (inject_at.is_none() || name == "head") {
            inject_at = Some(out.len());
        }
        // Raw-text elements: copy verbatim (script) or rewrite (style) up to the closing tag.
        if (name == "script" || name == "style") && !self_closing {
            let close = format!("</{name}");
            let end = lower[i..].find(&close).map_or(b.len(), |p| i + p);
            if name == "style" {
                out.push_str(&ctx.rewrite_css(&html[i..end]));
            } else {
                out.push_str(&html[i..end]);
            }
            i = end;
        }
    }

    let real = format!(
        "{}{}",
        req_url.path(),
        req_url.query().map(|q| format!("?{q}")).unwrap_or_default()
    );
    let shim = SHIM
        .replace("__P__", &js_str(ctx.prefix))
        .replace("__B__", &js_str(ctx.base))
        .replace("__R__", &js_str(&real))
        .replace("__I__", &js_str(ctx.ing));
    // Rewritten documents are UTF-8; a front proxy may drop the charset from Content-Type.
    let mut head = String::from("<meta charset=\"utf-8\">");
    if !has_base {
        // Relative URLs must resolve against the proxied page, while location shows the real path.
        head.push_str(&format!(
            "<base href=\"{}\">",
            esc_attr(&format!("{}{real}", ctx.prefix))
        ));
    }
    head.push_str(&format!("<script>{shim}</script>"));
    out.insert_str(inject_at.unwrap_or(0), &head);
    out
}
