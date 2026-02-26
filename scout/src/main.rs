use std::{env, net::SocketAddr};

use anyhow::Result;
use axum::{routing::get, Router};
use bollard::Docker;
use tracing::info;

use crate::routes::{get_routes, AppState};

mod container;
mod routes;
mod search;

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

#[cfg(test)]
mod tests;
