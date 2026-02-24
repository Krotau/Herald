use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use http::Uri;
use once_cell::sync::Lazy;
use pingora::prelude::*;

const MAX_CONTENT_LENGTH: u64 = 1_048_576; // 1 MiB
const RATE_LIMIT_WINDOW_SECS: u64 = 10;
const RATE_LIMIT_MAX_REQUESTS: u32 = 50;

static RATE_LIMITER: Lazy<Mutex<HashMap<IpAddr, (u32, Instant)>>> = Lazy::new(|| Mutex::new(HashMap::new()));

#[derive(Clone)]
struct Gateway;

#[derive(Default)]
struct Ctx {
    upstream: Option<String>,
}

impl Gateway {
    fn select_upstream(path: &str) -> Option<(&'static str, &'static str)> {
        if path == "/app1" || path.starts_with("/app1/") {
            Some(("app1:8080", "/app1"))
        } else if path == "/app2" || path.starts_with("/app2/") {
            Some(("app2:8080", "/app2"))
        } else {
            None
        }
    }

    fn strip_prefix(path: &str, prefix: &str) -> String {
        let stripped = path.strip_prefix(prefix).unwrap_or(path);
        if stripped.is_empty() {
            "/".to_string()
        } else {
            stripped.to_string()
        }
    }

    fn rate_limited(ip: IpAddr) -> bool {
        let mut rl = RATE_LIMITER.lock().expect("rate limiter lock poisoned");
        let now = Instant::now();
        let entry = rl.entry(ip).or_insert((0, now));

        if now.duration_since(entry.1) > Duration::from_secs(RATE_LIMIT_WINDOW_SECS) {
            *entry = (1, now);
            return false;
        }

        entry.0 += 1;
        entry.0 > RATE_LIMIT_MAX_REQUESTS
    }
}

#[async_trait]
impl ProxyHttp for Gateway {
    type CTX = Ctx;

    fn new_ctx(&self) -> Self::CTX {
        Ctx::default()
    }

    async fn request_filter(&self, session: &mut Session, ctx: &mut Self::CTX) -> Result<bool> {
        if let Some(client) = session.client_addr() {
            if let Some(ip) = client.ip() {
                if Self::rate_limited(ip) {
                    session.respond_error(429).await?;
                    return Ok(true);
                }
            }
        }

        if let Some(len) = session
            .req_header()
            .headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
        {
            if len > MAX_CONTENT_LENGTH {
                session.respond_error(413).await?;
                return Ok(true);
            }
        }

        let path = session.req_header().uri.path().to_string();
        let Some((upstream, prefix)) = Self::select_upstream(&path) else {
            session.respond_error(404).await?;
            return Ok(true);
        };

        let original = session.req_header().uri.clone();
        let rewritten_path = Self::strip_prefix(original.path(), prefix);
        let rewritten = if let Some(q) = original.query() {
            format!("{rewritten_path}?{q}")
        } else {
            rewritten_path
        };

        let mut parts = original.into_parts();
        parts.path_and_query = Some(rewritten.parse()?);
        session.req_header_mut().set_uri(Uri::from_parts(parts)?);

        ctx.upstream = Some(upstream.to_string());
        Ok(false)
    }

    async fn upstream_peer(&self, _session: &mut Session, ctx: &mut Self::CTX) -> Result<Box<HttpPeer>> {
        let upstream = ctx
            .upstream
            .clone()
            .unwrap_or_else(|| "app1:8080".to_string());

        Ok(Box::new(HttpPeer::new(upstream, false, "app.internal".to_string())))
    }
}

fn main() {
    let mut server = Server::new(None).unwrap();
    server.bootstrap();

    let mut proxy = http_proxy_service(&server.configuration, Gateway);
    proxy.add_tcp("0.0.0.0:8080");

    server.add_service(proxy);
    server.run_forever();
}
