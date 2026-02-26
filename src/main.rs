use std::collections::VecDeque;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::broadcast;

use async_trait::async_trait;
use bytes::Bytes;
use http::Uri;
use pingora::http::ResponseHeader;
use pingora::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
struct RouteConfig {
    match_prefix: String,
    subdomain: Option<String>,
    upstream_host: String,
    upstream_port: u16,
    strip_prefix: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GatewayConfig {
    listen_addr: String,
    default_upstream_host: String,
    default_upstream_port: u16,
    scout_url: Option<String>,
    scout_refresh_secs: Option<u64>,
    routes: Vec<RouteConfig>,
}

pub struct Gateway {
    config: Arc<GatewayConfig>,
    dynamic_cache: Arc<Mutex<DynamicRouteCache>>,
    active_requests: Arc<AtomicUsize>,
    total_requests: Arc<AtomicU64>,
    recent_requests: Arc<Mutex<VecDeque<Instant>>>,
    active_by_upstream: Arc<Mutex<std::collections::HashMap<String, usize>>>,
    events_tx: broadcast::Sender<UpstreamActivityEvent>,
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
    tracked_request: bool,
    tracked_upstream: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct DynamicRouteCache {
    routes: Vec<RouteConfig>,
    last_refresh: Option<Instant>,
}

#[derive(Debug, Clone, Deserialize)]
struct ScoutRoute {
    prefix: String,
    subdomain: Option<String>,
    upstream_host: String,
    upstream_port: u16,
    strip_prefix: String,
}

#[derive(Debug, Clone, Serialize)]
struct DashboardRoute {
    prefix: String,
    subdomain: Option<String>,
    upstream_host: String,
    upstream_port: u16,
    strip_prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct DashboardStats {
    active_requests: usize,
    total_requests: u64,
    requests_last_60s: usize,
    dynamic_routes_count: usize,
    active_by_upstream: std::collections::HashMap<String, usize>,
}

#[derive(Debug, Clone, Serialize)]
struct DashboardPayload {
    routes: Vec<DashboardRoute>,
    stats: DashboardStats,
}

#[derive(Debug, Clone, Serialize)]
struct UpstreamActivityEvent {
    upstream: String,
    active_for_upstream: usize,
    active_requests: usize,
    total_requests: u64,
    requests_last_60s: usize,
}

const DASHBOARD_PREFIX: &str = "/internals/dashboard";
const DASHBOARD_ROUTES_ENDPOINT: &str = "/internals/dashboard/routes";
const DASHBOARD_EVENTS_ENDPOINT: &str = "/internals/dashboard/events";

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

fn dashboard_dir() -> String {
    // Override in containers/tests when needed.
    std::env::var("HERALD_DASHBOARD_DIR").unwrap_or_else(|_| "/app/dashboard".to_string())
}

fn is_dashboard_request_path(path: &str) -> bool {
    path == DASHBOARD_PREFIX || path.starts_with("/internals/dashboard/")
}

fn map_route_for_dashboard(route: &RouteConfig) -> DashboardRoute {
    DashboardRoute {
        prefix: route.match_prefix.clone(),
        subdomain: route.subdomain.clone(),
        upstream_host: route.upstream_host.clone(),
        upstream_port: route.upstream_port,
        strip_prefix: route.strip_prefix.clone(),
    }
}

fn dashboard_relative_file(path: &str) -> Option<String> {
    let tail = path.strip_prefix(DASHBOARD_PREFIX).unwrap_or(path);
    let trimmed = tail.trim_start_matches('/');
    if trimmed.is_empty() {
        return Some("index.html".to_string());
    }

    // Reject traversal attempts early.
    let p = Path::new(trimmed);
    if p.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return None;
    }

    Some(trimmed.to_string())
}

fn dashboard_content_type(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".json") {
        "application/json"
    } else if path.ends_with(".wasm") {
        "application/wasm"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    }
}

async fn respond_bytes(
    session: &mut Session,
    status: u16,
    content_type: &str,
    body: Vec<u8>,
) -> Result<()> {
    let mut header = ResponseHeader::build(status, None)?;
    header.insert_header("Content-Type", content_type)?;
    header.insert_header("Cache-Control", "no-store")?;
    header.insert_header("Content-Length", body.len().to_string())?;

    session
        .write_response_header(Box::new(header), false)
        .await?;
    session
        .write_response_body(Some(Bytes::from(body)), true)
        .await?;
    Ok(())
}

// Chooses the upstream target and rewritten path for an incoming request path.
// Matching rule: exact `match_prefix` or `match_prefix/...`.
// Example:
//   // with route /app1 -> app1:8080 and strip /app1
//   let d = resolve_route(&cfg, "/app1/users");
//   // d.upstream_host == "app1", d.new_path == "/users"
fn resolve_route(
    default_upstream_host: &str,
    default_upstream_port: u16,
    routes: &[RouteConfig],
    host_header: Option<&str>,
    path: &str,
) -> RouteDecision {
    if let Some(subdomain) = host_header.and_then(extract_subdomain_from_host) {
        if let Some(route) = routes
            .iter()
            .find(|r| r.subdomain.as_deref() == Some(subdomain.as_str()))
        {
            return RouteDecision {
                upstream_host: route.upstream_host.clone(),
                upstream_port: route.upstream_port,
                new_path: path.to_string(),
            };
        }
    }

    let matched = routes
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
            upstream_host: default_upstream_host.to_string(),
            upstream_port: default_upstream_port,
            new_path: path.to_string(),
        }
    }
}

fn scout_refresh_interval(config: &GatewayConfig) -> Duration {
    Duration::from_secs(config.scout_refresh_secs.unwrap_or(5).max(1))
}

fn map_scout_routes(discovered: Vec<ScoutRoute>) -> Vec<RouteConfig> {
    let mut routes: Vec<RouteConfig> = discovered
        .into_iter()
        .map(|route| RouteConfig {
            match_prefix: route.prefix.clone(),
            subdomain: route
                .subdomain
                .or_else(|| derive_subdomain_from_prefix(&route.prefix)),
            upstream_host: route.upstream_host,
            upstream_port: route.upstream_port,
            strip_prefix: Some(route.strip_prefix),
        })
        .collect();

    // Prefer longest prefixes first so specific routes win.
    routes.sort_by(|a, b| b.match_prefix.len().cmp(&a.match_prefix.len()));
    routes
}

fn fetch_dynamic_routes(scout_url: &str) -> std::result::Result<Vec<RouteConfig>, String> {
    let mut client_builder = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_millis(500))
        .timeout(Duration::from_millis(1500));

    if scout_url.starts_with("https://") {
        let ca_path = std::env::var("HERALD_SCOUT_CA_CERT")
            .map_err(|_| "HERALD_SCOUT_CA_CERT not set for HTTPS scout_url".to_string())?;
        let pem_path = std::env::var("HERALD_SCOUT_CLIENT_PEM")
            .map_err(|_| "HERALD_SCOUT_CLIENT_PEM not set for HTTPS scout_url".to_string())?;

        let ca_bytes = std::fs::read(&ca_path)
            .map_err(|e| format!("failed reading CA cert at {ca_path}: {e}"))?;
        let client_pem = std::fs::read(&pem_path)
            .map_err(|e| format!("failed reading client PEM at {pem_path}: {e}"))?;

        let ca_cert = reqwest::Certificate::from_pem(&ca_bytes)
            .map_err(|e| format!("invalid CA PEM at {ca_path}: {e}"))?;
        let identity = reqwest::Identity::from_pem(&client_pem)
            .map_err(|e| format!("invalid client PEM at {pem_path}: {e}"))?;

        client_builder = client_builder
            .add_root_certificate(ca_cert)
            .identity(identity);
    }

    let client = client_builder
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let response = client
        .get(scout_url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("failed to reach scout at {scout_url}: {e}"))?;

    let body = response
        .text()
        .map_err(|e| format!("failed to read scout response body: {e}"))?;

    let discovered: Vec<ScoutRoute> =
        serde_json::from_str(&body).map_err(|e| format!("invalid scout JSON payload: {e}"))?;
    Ok(map_scout_routes(discovered))
}

fn derive_subdomain_from_prefix(prefix: &str) -> Option<String> {
    // Example:
    //   "/flow" -> Some("flow")
    //   "/app1/admin" -> Some("app1")
    let label = prefix.trim_start_matches('/').split('/').next()?;
    if label.is_empty() {
        return None;
    }
    let normalized = label.to_ascii_lowercase();
    if !is_valid_subdomain_label(&normalized) {
        return None;
    }
    Some(normalized)
}

fn is_valid_subdomain_label(label: &str) -> bool {
    label
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn extract_subdomain_from_host(host_header: &str) -> Option<String> {
    // Extracts first DNS label from Host, ignoring port.
    // Examples:
    //   "flow.example.com:25565" -> Some("flow")
    //   "flow.local" -> Some("flow")
    //   "10.0.0.10:25565" -> None
    let host_port_trimmed = host_header.trim();
    if host_port_trimmed.is_empty() {
        return None;
    }

    let host = if host_port_trimmed.starts_with('[') {
        // IPv6 host literal ([::1]:25565) has no meaningful subdomain.
        return None;
    } else {
        host_port_trimmed
            .split(':')
            .next()
            .unwrap_or(host_port_trimmed)
            .trim_end_matches('.')
            .to_ascii_lowercase()
    };

    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }

    let first_label = host.split('.').next().unwrap_or_default();
    if first_label.is_empty() || !is_valid_subdomain_label(first_label) {
        return None;
    }
    Some(first_label.to_string())
}

impl Gateway {
    fn record_request_and_count_last_60s(&self) -> usize {
        let now = Instant::now();
        let mut recent = self
            .recent_requests
            .lock()
            .expect("recent request stats poisoned");
        recent.push_back(now);
        while let Some(front) = recent.front() {
            if now.duration_since(*front) > Duration::from_secs(60) {
                recent.pop_front();
            } else {
                break;
            }
        }
        recent.len()
    }

    fn count_last_60s(&self) -> usize {
        let now = Instant::now();
        let mut recent = self
            .recent_requests
            .lock()
            .expect("recent request stats poisoned");
        while let Some(front) = recent.front() {
            if now.duration_since(*front) > Duration::from_secs(60) {
                recent.pop_front();
            } else {
                break;
            }
        }
        recent.len()
    }

    fn refresh_dynamic_routes_if_needed(&self) {
        let Some(scout_url) = self.config.scout_url.as_deref() else {
            return;
        };

        let mut cache = self.dynamic_cache.lock().expect("dynamic cache poisoned");
        let should_refresh = cache
            .last_refresh
            .map(|last| last.elapsed() >= scout_refresh_interval(&self.config))
            .unwrap_or(true);

        if !should_refresh {
            return;
        }

        cache.last_refresh = Some(Instant::now());
        match fetch_dynamic_routes(scout_url) {
            Ok(routes) => {
                cache.routes = routes;
            }
            Err(err) => {
                eprintln!("scout route refresh failed: {err}");
            }
        }
    }

    fn current_routes(&self) -> Vec<RouteConfig> {
        let mut routes = self
            .dynamic_cache
            .lock()
            .expect("dynamic cache poisoned")
            .routes
            .clone();
        routes.extend(self.config.routes.clone());
        routes
    }

    fn current_dynamic_routes(&self) -> Vec<RouteConfig> {
        self.dynamic_cache
            .lock()
            .expect("dynamic cache poisoned")
            .routes
            .clone()
    }

    async fn serve_dashboard_routes(&self, session: &mut Session) -> Result<bool> {
        self.refresh_dynamic_routes_if_needed();
        let routes = self.current_dynamic_routes();
        let payload = DashboardPayload {
            routes: routes.iter().map(map_route_for_dashboard).collect(),
            stats: DashboardStats {
                active_requests: self.active_requests.load(Ordering::Relaxed),
                total_requests: self.total_requests.load(Ordering::Relaxed),
                requests_last_60s: self.count_last_60s(),
                dynamic_routes_count: routes.len(),
                active_by_upstream: self
                    .active_by_upstream
                    .lock()
                    .expect("upstream stats poisoned")
                    .clone(),
            },
        };
        let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
        respond_bytes(session, 200, "application/json", body).await?;
        Ok(true)
    }

    async fn serve_dashboard_asset(&self, session: &mut Session, path: &str) -> Result<bool> {
        let Some(rel) = dashboard_relative_file(path) else {
            session.respond_error(400).await?;
            return Ok(true);
        };

        let disk_path = PathBuf::from(dashboard_dir()).join(&rel);
        let final_path = if disk_path.exists() {
            disk_path
        } else {
            // SPA fallback: unknown client routes should still return index.html.
            PathBuf::from(dashboard_dir()).join("index.html")
        };

        let body = match fs::read(&final_path) {
            Ok(bytes) => bytes,
            Err(_) => {
                session.respond_error(404).await?;
                return Ok(true);
            }
        };

        let content_type = dashboard_content_type(final_path.to_string_lossy().as_ref());
        respond_bytes(session, 200, content_type, body).await?;
        Ok(true)
    }

    async fn serve_dashboard_events(&self, session: &mut Session) -> Result<bool> {
        let mut header = ResponseHeader::build(200, None)?;
        header.insert_header("Content-Type", "text/event-stream")?;
        header.insert_header("Cache-Control", "no-cache")?;
        header.insert_header("Connection", "keep-alive")?;
        session.write_response_header(Box::new(header), false).await?;

        let mut rx = self.events_tx.subscribe();
        let mut ticker = tokio::time::interval(Duration::from_secs(20));

        loop {
            tokio::select! {
                evt = rx.recv() => {
                    match evt {
                        Ok(payload) => {
                            let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
                            let frame = format!("event: upstream\ndata: {json}\n\n");
                            if session.write_response_body(Some(Bytes::from(frame)), false).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            continue;
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = ticker.tick() => {
                    if session
                        .write_response_body(Some(Bytes::from(": ping\n\n")), false)
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }

        Ok(true)
    }

    async fn handle_dashboard_request(&self, session: &mut Session, path: &str) -> Result<bool> {
        if path == DASHBOARD_ROUTES_ENDPOINT {
            return self.serve_dashboard_routes(session).await;
        }
        if path == DASHBOARD_EVENTS_ENDPOINT {
            return self.serve_dashboard_events(session).await;
        }
        self.serve_dashboard_asset(session, path).await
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
        if is_dashboard_request_path(path) {
            return self.handle_dashboard_request(session, path).await;
        }

        let host_header = session
            .req_header()
            .headers
            .get(http::header::HOST)
            .and_then(|v| v.to_str().ok());
        self.refresh_dynamic_routes_if_needed();
        let route_table = self.current_routes();
        let route = resolve_route(
            &self.config.default_upstream_host,
            self.config.default_upstream_port,
            &route_table,
            host_header,
            path,
        );

        ctx.upstream = Some((route.upstream_host.clone(), route.upstream_port));

        if !ctx.tracked_request {
            let active_now = self.active_requests.fetch_add(1, Ordering::Relaxed) + 1;
            let total_now = self.total_requests.fetch_add(1, Ordering::Relaxed) + 1;
            let requests_last_60s = self.record_request_and_count_last_60s();
            ctx.tracked_request = true;
            ctx.tracked_upstream = Some(route.upstream_host.clone());
            let mut per_upstream = self
                .active_by_upstream
                .lock()
                .expect("upstream stats poisoned");
            let upstream_now = {
                let value = per_upstream.entry(route.upstream_host.clone()).or_insert(0);
                *value += 1;
                *value
            };
            let _ = self.events_tx.send(UpstreamActivityEvent {
                upstream: route.upstream_host.clone(),
                active_for_upstream: upstream_now,
                active_requests: active_now,
                total_requests: total_now,
                requests_last_60s,
            });
        }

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

    async fn logging(&self, _session: &mut Session, _e: Option<&Error>, ctx: &mut Self::CTX)
    where
        Self::CTX: Send + Sync,
    {
        if ctx.tracked_request {
            let active_now = self.active_requests.fetch_sub(1, Ordering::Relaxed).saturating_sub(1);
            let total_now = self.total_requests.load(Ordering::Relaxed);
            let requests_last_60s = self.count_last_60s();
            if let Some(upstream) = ctx.tracked_upstream.take() {
                let mut per_upstream = self
                    .active_by_upstream
                    .lock()
                    .expect("upstream stats poisoned");
                let mut upstream_now = 0usize;
                if let Some(current) = per_upstream.get_mut(&upstream) {
                    if *current > 1 {
                        *current -= 1;
                        upstream_now = *current;
                    } else {
                        per_upstream.remove(&upstream);
                    }
                }
                let _ = self.events_tx.send(UpstreamActivityEvent {
                    upstream,
                    active_for_upstream: upstream_now,
                    active_requests: active_now,
                    total_requests: total_now,
                    requests_last_60s,
                });
            }
            ctx.tracked_request = false;
        }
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
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = Arc::new(load_config("config.yml"));
    let (events_tx, _) = broadcast::channel::<UpstreamActivityEvent>(1024);

    let mut server = Server::new(None).unwrap();
    server.bootstrap();

    let gateway = Gateway {
        config: config.clone(),
        dynamic_cache: Arc::new(Mutex::new(DynamicRouteCache::default())),
        active_requests: Arc::new(AtomicUsize::new(0)),
        total_requests: Arc::new(AtomicU64::new(0)),
        recent_requests: Arc::new(Mutex::new(VecDeque::new())),
        active_by_upstream: Arc::new(Mutex::new(std::collections::HashMap::new())),
        events_tx,
    };

    let mut svc = http_proxy_service(&server.configuration, gateway);

    if let (Ok(cert), Ok(key), Ok(tls_addr)) = (
        std::env::var("HERALD_TLS_CERT_PATH"),
        std::env::var("HERALD_TLS_KEY_PATH"),
        std::env::var("HERALD_TLS_LISTEN_ADDR"),
    ) {
        let _ = svc.add_tls(&tls_addr, &cert, &key);
    } else {
        svc.add_tcp(&config.listen_addr);
    }

    server.add_service(svc);
    server.run_forever();
}

#[cfg(test)]
mod tests;
