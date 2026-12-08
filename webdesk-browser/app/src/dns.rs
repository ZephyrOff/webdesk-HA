//! DNS resolution with optional primary/secondary servers (add-on options).
//!
//! Home Assistant gives add-ons no per-add-on DNS setting: containers use the Supervisor
//! resolver, which can be unable to answer for internal names (for instance when the user's
//! DNS server is Home Assistant itself). When servers are configured they are queried first, in
//! order; the system resolver is only a fallback (for names such as `homeassistant.local.hass.io`).

use hickory_resolver::{
    TokioResolver,
    config::{NameServerConfig, ResolverConfig, ResolverOpts, ServerOrderingStrategy},
    net::runtime::TokioRuntimeProvider,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{net::IpAddr, sync::Arc, time::Duration};

struct Inner {
    custom: Option<TokioResolver>,
    servers: Vec<IpAddr>,
}

#[derive(Clone)]
pub struct Dns(Arc<Inner>);

/// Parse one option value: empty/missing -> None, invalid -> Err.
pub fn parse_server(value: Option<&str>) -> Result<Option<IpAddr>, String> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => v
            .parse::<IpAddr>()
            .map(Some)
            .map_err(|_| format!("invalid DNS server {v:?} (expected an IPv4 or IPv6 address)")),
    }
}

impl Dns {
    pub fn new(servers: Vec<IpAddr>) -> Result<Self, String> {
        let custom = if servers.is_empty() {
            None
        } else {
            let config = ResolverConfig::from_name_servers(
                servers
                    .iter()
                    .map(|ip| NameServerConfig::udp_and_tcp(*ip))
                    .collect(),
            );
            let mut opts = ResolverOpts::default();
            opts.timeout = Duration::from_secs(3);
            opts.attempts = 2;
            opts.server_ordering_strategy = ServerOrderingStrategy::UserProvidedOrder;
            Some(
                TokioResolver::builder_with_config(config, TokioRuntimeProvider::default())
                    .with_options(opts)
                    .build()
                    .map_err(|e| format!("cannot build DNS resolver: {e}"))?,
            )
        };
        Ok(Dns(Arc::new(Inner { custom, servers })))
    }

    pub fn servers(&self) -> &[IpAddr] {
        &self.0.servers
    }

    pub fn is_custom(&self) -> bool {
        self.0.custom.is_some()
    }

    async fn lookup_custom(&self, host: &str) -> Option<Result<Vec<IpAddr>, String>> {
        let r = self.0.custom.as_ref()?;
        Some(match r.lookup_ip(host).await {
            Ok(l) => Ok(l.iter().collect()),
            Err(e) => Err(e.to_string()),
        })
    }

    async fn lookup_system(host: &str) -> Result<Vec<IpAddr>, String> {
        tokio::net::lookup_host((host, 0))
            .await
            .map(|it| it.map(|a| a.ip()).collect())
            .map_err(|e| e.to_string())
    }

    /// Configured servers first, system resolver as a fallback.
    pub async fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        let mut errors = Vec::new();
        if let Some(res) = self.lookup_custom(host).await {
            match res {
                Ok(addrs) if !addrs.is_empty() => return Ok(addrs),
                Ok(_) => errors.push("configured DNS: no address".to_string()),
                Err(e) => errors.push(format!("configured DNS: {e}")),
            }
        }
        match Self::lookup_system(host).await {
            Ok(addrs) if !addrs.is_empty() => Ok(addrs),
            Ok(_) => {
                errors.push("system DNS: no address".to_string());
                Err(errors.join("; "))
            }
            Err(e) => {
                errors.push(format!("system DNS: {e}"));
                Err(errors.join("; "))
            }
        }
    }

    /// Both resolvers side by side, for the diagnostic report.
    pub async fn diagnose(&self, host: &str) -> serde_json::Value {
        let show = |r: Result<Vec<IpAddr>, String>| match r {
            Ok(a) => {
                serde_json::json!({"ok": true, "addresses": a.iter().map(|i| i.to_string()).collect::<Vec<_>>()})
            }
            Err(e) => serde_json::json!({"ok": false, "error": e}),
        };
        serde_json::json!({
            "host": host,
            "servers": self.0.servers.iter().map(|i| i.to_string()).collect::<Vec<_>>(),
            "configured": match self.lookup_custom(host).await { Some(r) => show(r), None => serde_json::Value::Null },
            "system": show(Self::lookup_system(host).await),
        })
    }
}

impl Resolve for Dns {
    fn resolve(&self, name: Name) -> Resolving {
        let dns = self.clone();
        Box::pin(async move {
            let ips = dns.lookup(name.as_str()).await?;
            let addrs: Addrs = Box::new(ips.into_iter().map(|ip| std::net::SocketAddr::new(ip, 0)));
            Ok(addrs)
        })
    }
}
