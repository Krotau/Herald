use anyhow::Result;
use bollard::Docker;
use serde::Serialize;

use crate::container::{list_running_containers, DiscoveredContainer};

#[derive(Debug, Serialize)]
pub(crate) struct RouteInfo {
    pub(crate) prefix: String,
    pub(crate) subdomain: Option<String>,
    pub(crate) upstream_host: String,
    pub(crate) upstream_port: u16,
    pub(crate) strip_prefix: String,
    pub(crate) container_name: String,
}

pub(crate) async fn discover_routes(docker: &Docker, network: &str) -> Result<Vec<RouteInfo>> {
    let containers = list_running_containers(docker).await?;
    Ok(routes_from_summaries(containers, network))
}

pub(crate) fn routes_from_summaries(
    containers: Vec<bollard::models::ContainerSummary>,
    network: &str,
) -> Vec<RouteInfo> {
    let mut out: Vec<RouteInfo> = containers
        .iter()
        .map(|c| DiscoveredContainer::from_summary(c, network))
        .filter_map(route_from_container)
        .collect();

    out.sort_by(|a, b| a.prefix.cmp(&b.prefix));
    out
}

pub(crate) fn route_from_container(c: DiscoveredContainer) -> Option<RouteInfo> {
    if c.labels.get("scout.enable").map(String::as_str) != Some("true") {
        return None;
    }

    let prefix = match c.labels.get("scout.prefix") {
        Some(v) if v.starts_with('/') => v.clone(),
        _ => return None,
    };

    if !c.attached_to_network {
        return None;
    }

    let strip_prefix = c
        .labels
        .get("scout.strip")
        .cloned()
        .unwrap_or_else(|| prefix.clone());

    let subdomain = match c.labels.get("scout.subdomain") {
        Some(raw) => {
            let normalized = raw.trim().to_ascii_lowercase();
            if normalized.is_empty() || !is_valid_subdomain_label(&normalized) {
                return None;
            }
            Some(normalized)
        }
        None => derive_subdomain_from_prefix(&prefix),
    };

    let upstream_port: u16 = c
        .labels
        .get("scout.port")
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(8080);

    let container_name = c
        .names
        .first()
        .map(|n| n.trim_start_matches('/').to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| c.id.unwrap_or_else(|| "unknown".to_string()));

    Some(RouteInfo {
        prefix,
        subdomain,
        upstream_host: container_name.clone(),
        upstream_port,
        strip_prefix,
        container_name,
    })
}

fn derive_subdomain_from_prefix(prefix: &str) -> Option<String> {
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
