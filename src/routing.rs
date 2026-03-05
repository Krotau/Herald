//! Route selection and upstream rewrite logic.
//!
//! Usage example:
//! - Build route tables from static config plus Scout discovery.
//! - Resolve each request path/host to an upstream and rewritten path.

use std::time::Duration;

use serde::Deserialize;

use crate::config::{GatewayConfig, RouteConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteDecision {
    pub(crate) upstream_host: String,
    pub(crate) upstream_port: u16,
    pub(crate) new_path: String,
}

/// Dynamic route entry returned by Scout.
///
/// Usage example:
/// - Deserialize JSON from Scout and pass to `map_scout_routes`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ScoutRoute {
    pub(crate) prefix: String,
    pub(crate) subdomain: Option<String>,
    pub(crate) upstream_host: String,
    pub(crate) upstream_port: u16,
    pub(crate) strip_prefix: String,
}

/// Remove a path prefix for upstream forwarding.
///
/// Usage example:
/// - `strip_prefix("/app1/health", "/app1") == "/health"`
pub(crate) fn strip_prefix(path: &str, prefix: &str) -> String {
    match path.strip_prefix(prefix) {
        Some("") | None => "/".to_string(),
        Some(stripped) => stripped.to_string(),
    }
}

/// Choose the upstream target and rewritten path for an incoming request.
///
/// Usage example:
/// - Route `/app1/users` to upstream `app1:8080` with path `/users`.
pub(crate) fn resolve_route(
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

/// Get the dynamic route refresh interval.
///
/// Usage example:
/// - If unset, defaults to 5 seconds.
pub(crate) fn scout_refresh_interval(config: &GatewayConfig) -> Duration {
    Duration::from_secs(config.scout_refresh_secs.unwrap_or(5).max(1))
}

/// Convert Scout routes into internal `RouteConfig` values.
///
/// Usage example:
/// - `map_scout_routes(discovered)` before combining with static routes.
pub(crate) fn map_scout_routes(discovered: Vec<ScoutRoute>) -> Vec<RouteConfig> {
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

/// Fetch dynamic routes from Scout, optionally using mTLS for HTTPS.
///
/// Usage example:
/// - `fetch_dynamic_routes("https://scout:8443/routes")`
pub(crate) fn fetch_dynamic_routes(
    scout_url: &str,
) -> std::result::Result<Vec<RouteConfig>, String> {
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

/// Derive a subdomain label from a route prefix.
///
/// Usage example:
/// - `"/flow"` -> `Some("flow")`
pub(crate) fn derive_subdomain_from_prefix(prefix: &str) -> Option<String> {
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

/// Validate a DNS label for safe subdomain use.
///
/// Usage example:
/// - Accepts `a-z`, `0-9`, and `-`.
pub(crate) fn is_valid_subdomain_label(label: &str) -> bool {
    label
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Extract first DNS label from host header (no IP literals).
///
/// Usage example:
/// - `"flow.example.com:25565"` -> `Some("flow")`
pub(crate) fn extract_subdomain_from_host(host_header: &str) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GatewayConfig;

    fn sample_config() -> GatewayConfig {
        GatewayConfig {
            listen_addr: "127.0.0.1:8080".to_string(),
            default_upstream_host: "default".to_string(),
            default_upstream_port: 9000,
            scout_url: None,
            scout_refresh_secs: None,
            routes: vec![
                RouteConfig {
                    match_prefix: "/app1".to_string(),
                    subdomain: Some("app1".to_string()),
                    upstream_host: "app1".to_string(),
                    upstream_port: 8080,
                    strip_prefix: Some("/app1".to_string()),
                },
                RouteConfig {
                    match_prefix: "/raw".to_string(),
                    subdomain: Some("raw".to_string()),
                    upstream_host: "raw".to_string(),
                    upstream_port: 8082,
                    strip_prefix: None,
                },
            ],
        }
    }

    #[test]
    fn strip_prefix_rewrites_or_returns_root() {
        assert_eq!(strip_prefix("/app1/health", "/app1"), "/health");
        assert_eq!(strip_prefix("/app1", "/app1"), "/");
        assert_eq!(strip_prefix("/other/path", "/app1"), "/");
    }

    #[test]
    fn resolve_route_matches_prefixed_path() {
        let cfg = sample_config();
        let decision = resolve_route(
            &cfg.default_upstream_host,
            cfg.default_upstream_port,
            &cfg.routes,
            None,
            "/app1/status",
        );
        assert_eq!(
            decision,
            RouteDecision {
                upstream_host: "app1".to_string(),
                upstream_port: 8080,
                new_path: "/status".to_string(),
            }
        );
    }

    #[test]
    fn resolve_route_keeps_path_when_no_strip_prefix() {
        let cfg = sample_config();
        let decision = resolve_route(
            &cfg.default_upstream_host,
            cfg.default_upstream_port,
            &cfg.routes,
            None,
            "/raw/health",
        );
        assert_eq!(
            decision,
            RouteDecision {
                upstream_host: "raw".to_string(),
                upstream_port: 8082,
                new_path: "/raw/health".to_string(),
            }
        );
    }

    #[test]
    fn resolve_route_falls_back_to_default() {
        let cfg = sample_config();
        let decision = resolve_route(
            &cfg.default_upstream_host,
            cfg.default_upstream_port,
            &cfg.routes,
            None,
            "/unknown",
        );
        assert_eq!(
            decision,
            RouteDecision {
                upstream_host: "default".to_string(),
                upstream_port: 9000,
                new_path: "/unknown".to_string(),
            }
        );
    }

    #[test]
    fn map_scout_routes_prefers_longest_prefix() {
        let routes = map_scout_routes(vec![
            ScoutRoute {
                prefix: "/app".to_string(),
                subdomain: Some("app".to_string()),
                upstream_host: "app".to_string(),
                upstream_port: 8080,
                strip_prefix: "/app".to_string(),
            },
            ScoutRoute {
                prefix: "/app/admin".to_string(),
                subdomain: Some("admin".to_string()),
                upstream_host: "admin".to_string(),
                upstream_port: 8081,
                strip_prefix: "/app/admin".to_string(),
            },
        ]);

        assert_eq!(routes[0].match_prefix, "/app/admin");
        assert_eq!(routes[1].match_prefix, "/app");
    }

    #[test]
    fn resolve_route_prefers_subdomain_match_without_prefix_rewrite() {
        let cfg = sample_config();
        let decision = resolve_route(
            &cfg.default_upstream_host,
            cfg.default_upstream_port,
            &cfg.routes,
            Some("app1.example.com:25565"),
            "/dashboard",
        );

        assert_eq!(
            decision,
            RouteDecision {
                upstream_host: "app1".to_string(),
                upstream_port: 8080,
                new_path: "/dashboard".to_string(),
            }
        );
    }

    #[test]
    fn extract_subdomain_from_host_handles_common_inputs() {
        assert_eq!(
            extract_subdomain_from_host("flow.example.com:25565").as_deref(),
            Some("flow")
        );
        assert_eq!(extract_subdomain_from_host("10.0.0.10"), None);
        assert_eq!(extract_subdomain_from_host("[::1]:25565"), None);
    }
}
