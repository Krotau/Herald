//! Dashboard helpers: routing, content mapping, and response utilities.
//!
//! Usage example:
//! - Serve dashboard files under `/internals/dashboard`.
//! - Expose JSON and SSE endpoints for runtime telemetry.

use std::path::{Component, Path};

use bytes::Bytes;
use pingora::http::ResponseHeader;
use pingora::prelude::*;
use serde::Serialize;

use crate::config::RouteConfig;

pub(crate) const DASHBOARD_PREFIX: &str = "/internals/dashboard";
pub(crate) const DASHBOARD_ROUTES_ENDPOINT: &str = "/internals/dashboard/routes";
pub(crate) const DASHBOARD_EVENTS_ENDPOINT: &str = "/internals/dashboard/events";
pub(crate) const DASHBOARD_LOGIN_ENDPOINT: &str = "/internals/dashboard/api/login";
pub(crate) const DASHBOARD_USERS_ENDPOINT: &str = "/internals/dashboard/api/users";
pub(crate) const DASHBOARD_API_KEYS_ENDPOINT: &str = "/internals/dashboard/api/api-keys";
pub(crate) const DASHBOARD_API_KEYS_GENERATE_ENDPOINT: &str =
    "/internals/dashboard/api/api-keys/generate";
pub(crate) const HEALTH_LIVE_ENDPOINT: &str = "/internals/health/live";
pub(crate) const HEALTH_READY_ENDPOINT: &str = "/internals/health/ready";

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DashboardRoute {
    pub(crate) prefix: String,
    pub(crate) subdomain: Option<String>,
    pub(crate) upstream_host: String,
    pub(crate) upstream_port: u16,
    pub(crate) strip_prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DashboardStats {
    pub(crate) active_requests: usize,
    pub(crate) total_requests: u64,
    pub(crate) requests_last_60s: usize,
    pub(crate) dynamic_routes_count: usize,
    pub(crate) active_by_upstream: std::collections::HashMap<String, usize>,
    pub(crate) route_refresh_last_attempt_unix: Option<u64>,
    pub(crate) route_refresh_last_success_unix: Option<u64>,
    pub(crate) route_refresh_consecutive_failures: u64,
    pub(crate) route_refresh_last_error: Option<String>,
    pub(crate) route_refresh_stale_after_secs: u64,
    pub(crate) route_refresh_stale: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DashboardPayload {
    pub(crate) routes: Vec<DashboardRoute>,
    pub(crate) stats: DashboardStats,
}

/// Resolve dashboard asset directory from env or default.
///
/// Usage example:
/// - `HERALD_DASHBOARD_DIR=/app/dashboard`
pub(crate) fn dashboard_dir() -> String {
    // Override in containers/tests when needed.
    std::env::var("HERALD_DASHBOARD_DIR").unwrap_or_else(|_| "/app/dashboard".to_string())
}

/// Check whether a request path belongs to the dashboard surface.
///
/// Usage example:
/// - `/internals/dashboard`
/// - `/internals/dashboard/events`
pub(crate) fn is_dashboard_request_path(path: &str) -> bool {
    path == DASHBOARD_PREFIX || path.starts_with("/internals/dashboard/")
}

/// Convert an internal route config into dashboard-friendly JSON shape.
///
/// Usage example:
/// - `map_route_for_dashboard(&route)` for API response payloads.
pub(crate) fn map_route_for_dashboard(route: &RouteConfig) -> DashboardRoute {
    DashboardRoute {
        prefix: route.match_prefix.clone(),
        subdomain: route.subdomain.clone(),
        upstream_host: route.upstream_host.clone(),
        upstream_port: route.upstream_port,
        strip_prefix: route.strip_prefix.clone(),
    }
}

/// Convert a dashboard request path to a safe relative file path.
///
/// Usage example:
/// - `/internals/dashboard` -> `index.html`
/// - `/internals/dashboard/assets/app.js` -> `assets/app.js`
pub(crate) fn dashboard_relative_file(path: &str) -> Option<String> {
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

/// Infer content type for dashboard static file responses.
///
/// Usage example:
/// - `dashboard_content_type("index.html")` -> `text/html; charset=utf-8`
pub(crate) fn dashboard_content_type(path: &str) -> &'static str {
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

/// Write raw bytes as an HTTP response.
///
/// Usage example:
/// - `respond_bytes(session, 200, "application/json", body).await?`
pub(crate) async fn respond_bytes(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_request_path_detection_works() {
        assert!(is_dashboard_request_path("/internals/dashboard"));
        assert!(is_dashboard_request_path("/internals/dashboard/"));
        assert!(is_dashboard_request_path("/internals/dashboard/index.html"));
        assert!(!is_dashboard_request_path("/app1/status"));
    }

    #[test]
    fn dashboard_relative_file_blocks_parent_segments() {
        assert_eq!(
            dashboard_relative_file("/internals/dashboard"),
            Some("index.html".to_string())
        );
        assert_eq!(
            dashboard_relative_file("/internals/dashboard/assets/app.js"),
            Some("assets/app.js".to_string())
        );
        assert_eq!(
            dashboard_relative_file("/internals/dashboard/../secrets"),
            None
        );
    }

    #[test]
    fn dashboard_content_type_maps_expected_extensions() {
        assert_eq!(
            dashboard_content_type("index.html"),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            dashboard_content_type("app.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            dashboard_content_type("styles.css"),
            "text/css; charset=utf-8"
        );
        assert_eq!(dashboard_content_type("app.wasm"), "application/wasm");
    }

    #[test]
    fn map_route_for_dashboard_preserves_route_fields() {
        let route = RouteConfig {
            match_prefix: "/flow".to_string(),
            subdomain: Some("flow".to_string()),
            upstream_host: "flow-svc".to_string(),
            upstream_port: 8080,
            strip_prefix: Some("/flow".to_string()),
        };

        let dto = map_route_for_dashboard(&route);
        assert_eq!(dto.prefix, "/flow");
        assert_eq!(dto.subdomain.as_deref(), Some("flow"));
        assert_eq!(dto.upstream_host, "flow-svc");
        assert_eq!(dto.upstream_port, 8080);
        assert_eq!(dto.strip_prefix.as_deref(), Some("/flow"));
    }
}
