use std::{collections::HashMap, env, net::SocketAddr};

use anyhow::Result;
use axum::{extract::State, routing::get, Json, Router};
use bollard::{container::ListContainersOptions, Docker};
use serde::Serialize;
use tracing::{info, warn};

#[derive(Clone)]
struct AppState {
    docker: Docker,
    network: String,
}

#[derive(Debug, Serialize)]
struct RouteInfo {
    prefix: String,
    upstream_host: String,
    upstream_port: u16,
    strip_prefix: String,
    container_name: String,
}

#[derive(Debug, Clone)]
struct DiscoveredContainer {
    labels: HashMap<String, String>,
    names: Vec<String>,
    id: Option<String>,
    attached_to_network: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let listen_addr = env::var("SCOUT_LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8081".to_string());
    let network = env::var("SCOUT_NETWORK").unwrap_or_else(|_| "herald-net".to_string());

    let docker =
        Docker::connect_with_unix("/var/run/docker.sock", 120, bollard::API_DEFAULT_VERSION)
            .or_else(|_| Docker::connect_with_local_defaults())?;

    let state = AppState { docker, network };

    let app = Router::new()
        .route("/routes", get(get_routes))
        .with_state(state);

    let addr: SocketAddr = listen_addr.parse()?;
    info!("Scout listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn get_routes(State(state): State<AppState>) -> Json<Vec<RouteInfo>> {
    match discover_routes(&state).await {
        Ok(routes) => Json(routes),
        Err(err) => {
            warn!("route discovery failed: {err}");
            Json(vec![])
        }
    }
}

// Queries Docker for running containers, then converts them into proxy route candidates.
// Example use from handlers:
//   let routes = discover_routes(&state).await?;
async fn discover_routes(state: &AppState) -> Result<Vec<RouteInfo>> {
    let opts = Some(ListContainersOptions::<String> {
        all: false,
        filters: HashMap::new(),
        ..Default::default()
    });

    let containers = state.docker.list_containers(opts).await?;
    Ok(routes_from_summaries(containers, &state.network))
}

// Pure helper: map Docker summaries into sorted RouteInfo values for one network.
// This is ideal for unit tests because it does not call Docker directly.
// Example:
//   let routes = routes_from_summaries(containers, "herald-net");
fn routes_from_summaries(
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

// Converts a normalized container view into one RouteInfo entry.
// Returns None when discovery constraints are not met:
// - scout.enable != "true"
// - missing/invalid scout.prefix
// - container is not attached to the target network
// Example labels:
//   scout.enable=true
//   scout.prefix=/app1
//   scout.strip=/app1   (optional; defaults to prefix)
//   scout.port=8080     (optional; defaults to 8080)
fn route_from_container(c: DiscoveredContainer) -> Option<RouteInfo> {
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
        upstream_host: container_name.clone(),
        upstream_port,
        strip_prefix,
        container_name,
    })
}

impl DiscoveredContainer {
    // Extracts just the fields route discovery needs from Docker's full summary model.
    // Example:
    //   let d = DiscoveredContainer::from_summary(&summary, "herald-net");
    //   let maybe_route = route_from_container(d);
    fn from_summary(summary: &bollard::models::ContainerSummary, network: &str) -> Self {
        let attached_to_network = summary
            .network_settings
            .as_ref()
            .and_then(|ns| ns.networks.as_ref())
            .map(|nets| nets.contains_key(network))
            .unwrap_or(false);

        Self {
            labels: summary.labels.clone().unwrap_or_default(),
            names: summary.names.clone().unwrap_or_default(),
            id: summary.id.clone(),
            attached_to_network,
        }
    }
}

#[cfg(test)]
mod tests;
