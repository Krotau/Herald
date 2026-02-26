use super::*;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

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
fn load_config_reads_yaml_file() {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("herald-config-{ts}.yml"));
    let content = r#"
listen_addr: "0.0.0.0:8090"
default_upstream_host: "fallback"
default_upstream_port: 7000
routes:
  - match_prefix: "/app"
    upstream_host: "app"
    upstream_port: 8080
    strip_prefix: "/app"
"#;

    fs::write(&path, content).expect("failed to write temp config");
    let cfg = load_config(path.to_str().expect("non-utf8 temp path"));
    fs::remove_file(&path).expect("failed to remove temp config");

    assert_eq!(cfg.listen_addr, "0.0.0.0:8090");
    assert_eq!(cfg.default_upstream_host, "fallback");
    assert_eq!(cfg.default_upstream_port, 7000);
    assert_eq!(cfg.routes.len(), 1);
    assert_eq!(cfg.routes[0].match_prefix, "/app");
    assert_eq!(cfg.routes[0].strip_prefix.as_deref(), Some("/app"));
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
    assert_eq!(dashboard_relative_file("/internals/dashboard/../secrets"), None);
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
