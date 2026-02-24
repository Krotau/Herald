use std::fs;
use std::sync::Arc;

use async_trait::async_trait;
use http::Uri;
use pingora::prelude::*;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
struct RouteConfig {
    match_prefix: String,
    upstream_host: String,
    upstream_port: u16,
    strip_prefix: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GatewayConfig {
    listen_addr: String,
    default_upstream_host: String,
    default_upstream_port: u16,
    routes: Vec<RouteConfig>,
}

pub struct Gateway {
    config: Arc<GatewayConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RouteDecision {
    upstream_host: String,
    upstream_port: u16,
    new_path: String,
}

#[derive(Default)]
pub struct Ctx {
    upstream: Option<(String, u16)>,
}

// Removes `prefix` from `path` for upstream forwarding.
// Returns "/" when the remaining path is empty or the prefix does not match.
// Examples:
//   strip_prefix("/app1/health", "/app1") == "/health"
//   strip_prefix("/app1", "/app1") == "/"
fn strip_prefix(path: &str, prefix: &str) -> String {
    match path.strip_prefix(prefix) {
        Some("") | None => "/".to_string(),
        Some(stripped) => stripped.to_string(),
    }
}

// Loads and parses gateway YAML configuration from disk.
// Example:
//   let cfg = load_config("config.yml");
//   assert_eq!(cfg.default_upstream_port, 8080);
fn load_config(path: &str) -> GatewayConfig {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    serde_yaml::from_str::<GatewayConfig>(&raw)
        .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"))
}

// Chooses the upstream target and rewritten path for an incoming request path.
// Matching rule: exact `match_prefix` or `match_prefix/...`.
// Example:
//   // with route /app1 -> app1:8080 and strip /app1
//   let d = resolve_route(&cfg, "/app1/users");
//   // d.upstream_host == "app1", d.new_path == "/users"
fn resolve_route(config: &GatewayConfig, path: &str) -> RouteDecision {
    let matched = config
        .routes
        .iter()
        .find(|r| path == r.match_prefix || path.starts_with(&format!("{}/", r.match_prefix)));

    if let Some(route) = matched {
        let rewritten = if let Some(prefix) = &route.strip_prefix {
            strip_prefix(path, prefix)
        } else {
            path.to_string()
        };
        RouteDecision {
            upstream_host: route.upstream_host.clone(),
            upstream_port: route.upstream_port,
            new_path: rewritten,
        }
    } else {
        RouteDecision {
            upstream_host: config.default_upstream_host.clone(),
            upstream_port: config.default_upstream_port,
            new_path: path.to_string(),
        }
    }
}

#[async_trait]
impl ProxyHttp for Gateway {
    type CTX = Ctx;

    fn new_ctx(&self) -> Self::CTX {
        Ctx::default()
    }

    async fn request_filter(&self, session: &mut Session, ctx: &mut Self::CTX) -> Result<bool> {
        let original_uri = session.req_header().uri.clone();
        let path = original_uri.path();
        let route = resolve_route(&self.config, path);

        ctx.upstream = Some((route.upstream_host.clone(), route.upstream_port));

        let rewritten = if let Some(q) = original_uri.query() {
            format!("{}?{q}", route.new_path)
        } else {
            route.new_path
        };

        let mut parts = original_uri.into_parts();
        let Ok(path_and_query) = rewritten.parse() else {
            session.respond_error(400).await?;
            return Ok(true);
        };
        parts.path_and_query = Some(path_and_query);

        let Ok(new_uri) = Uri::from_parts(parts) else {
            session.respond_error(400).await?;
            return Ok(true);
        };
        session.req_header_mut().set_uri(new_uri);

        Ok(false)
    }

    async fn upstream_peer(
        &self,
        _session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> Result<Box<HttpPeer>> {
        let (host, port) = ctx.upstream.clone().unwrap_or_else(|| {
            (
                self.config.default_upstream_host.clone(),
                self.config.default_upstream_port,
            )
        });

        Ok(Box::new(HttpPeer::new(
            (host.as_str(), port),
            false,
            "".to_string(),
        )))
    }
}

fn main() {
    let config = Arc::new(load_config("config.yml"));

    let mut server = Server::new(None).unwrap();
    server.bootstrap();

    let gateway = Gateway {
        config: config.clone(),
    };

    let mut svc = http_proxy_service(&server.configuration, gateway);
    svc.add_tcp(&config.listen_addr);

    server.add_service(svc);
    server.run_forever();
}

#[cfg(test)]
mod tests;
