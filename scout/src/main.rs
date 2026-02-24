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

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let listen_addr = env::var("SCOUT_LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8081".to_string());
    let network = env::var("SCOUT_NETWORK").unwrap_or_else(|_| "herald-net".to_string());

    let docker = Docker::connect_with_unix("/var/run/docker.sock", 120, bollard::API_DEFAULT_VERSION)
        .or_else(|_| Docker::connect_with_local_defaults())?;

    let state = AppState { docker, network };

    let app = Router::new().route("/routes", get(get_routes)).with_state(state);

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

async fn discover_routes(state: &AppState) -> Result<Vec<RouteInfo>> {
    let opts = Some(ListContainersOptions::<String> {
        all: false,
        filters: HashMap::new(),
        ..Default::default()
    });

    let containers = state.docker.list_containers(opts).await?;
    let mut out = Vec::new();

    for c in containers {
        let labels = c.labels.unwrap_or_default();

        if labels.get("scout.enable").map(String::as_str) != Some("true") {
            continue;
        }

        let prefix = match labels.get("scout.prefix") {
            Some(v) if v.starts_with('/') => v.clone(),
            _ => continue,
        };

        let strip_prefix = labels
            .get("scout.strip")
            .cloned()
            .unwrap_or_else(|| prefix.clone());

        let upstream_port: u16 = labels
            .get("scout.port")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);

        let names = c.names.unwrap_or_default();
        let container_name = names
            .first()
            .map(|n| n.trim_start_matches('/').to_string())
            .unwrap_or_else(|| c.id.clone().unwrap_or_else(|| "unknown".to_string()));

        let attached = c
            .network_settings
            .as_ref()
            .and_then(|ns| ns.networks.as_ref())
            .map(|nets| nets.contains_key(&state.network))
            .unwrap_or(false);

        if !attached {
            continue;
        }

        out.push(RouteInfo {
            prefix,
            upstream_host: container_name.clone(),
            upstream_port,
            strip_prefix,
            container_name,
        });
    }

    out.sort_by(|a, b| a.prefix.cmp(&b.prefix));
    Ok(out)
}
