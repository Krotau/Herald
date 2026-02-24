use super::*;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn sample_config() -> GatewayConfig {
    GatewayConfig {
        listen_addr: "127.0.0.1:8080".to_string(),
        default_upstream_host: "default".to_string(),
        default_upstream_port: 9000,
        routes: vec![
            RouteConfig {
                match_prefix: "/app1".to_string(),
                upstream_host: "app1".to_string(),
                upstream_port: 8080,
                strip_prefix: Some("/app1".to_string()),
            },
            RouteConfig {
                match_prefix: "/raw".to_string(),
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
    let decision = resolve_route(&sample_config(), "/app1/status");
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
    let decision = resolve_route(&sample_config(), "/raw/health");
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
    let decision = resolve_route(&sample_config(), "/unknown");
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
