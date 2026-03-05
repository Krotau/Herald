//! Configuration models and loader for Herald.
//!
//! Usage example:
//! - Keep runtime routing settings in `config.yml`.
//! - Parse at startup with `load_config("config.yml")`.

use std::fs;

use serde::Deserialize;

/// Static route definition from `config.yml`.
///
/// Usage example:
/// - `match_prefix: "/app1"`
/// - `upstream_host: "app1"`
/// - `strip_prefix: "/app1"`
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RouteConfig {
    pub(crate) match_prefix: String,
    pub(crate) subdomain: Option<String>,
    pub(crate) upstream_host: String,
    pub(crate) upstream_port: u16,
    pub(crate) strip_prefix: Option<String>,
}

/// Top-level gateway runtime config parsed from YAML.
///
/// Usage example:
/// - `listen_addr: "0.0.0.0:8080"`
/// - `default_upstream_host: "127.0.0.1"`
/// - `routes: [...]`
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GatewayConfig {
    pub(crate) listen_addr: String,
    pub(crate) default_upstream_host: String,
    pub(crate) default_upstream_port: u16,
    pub(crate) scout_url: Option<String>,
    pub(crate) scout_refresh_secs: Option<u64>,
    pub(crate) routes: Vec<RouteConfig>,
}

/// Load and parse gateway YAML configuration from disk.
///
/// Usage example:
/// `let cfg = load_config("config.yml");`
pub(crate) fn load_config(path: &str) -> GatewayConfig {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    serde_yaml::from_str::<GatewayConfig>(&raw)
        .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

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
}
