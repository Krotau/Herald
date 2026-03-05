use axum::{extract::State, http::StatusCode, Json};
use bollard::Docker;
use serde::Serialize;
use tracing::warn;

use crate::search::{discover_routes, RouteInfo};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) docker: Docker,
    pub(crate) network: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct HealthPayload {
    pub(crate) service: &'static str,
    pub(crate) status: &'static str,
    pub(crate) ready: bool,
    pub(crate) details: Option<String>,
}

pub(crate) async fn get_health_live() -> (StatusCode, Json<HealthPayload>) {
    (
        StatusCode::OK,
        Json(HealthPayload {
            service: "scout",
            status: "live",
            ready: true,
            details: None,
        }),
    )
}

pub(crate) async fn get_health_ready(
    State(state): State<AppState>,
) -> (StatusCode, Json<HealthPayload>) {
    match discover_routes(&state.docker, &state.network).await {
        Ok(routes) => (
            StatusCode::OK,
            Json(HealthPayload {
                service: "scout",
                status: "ready",
                ready: true,
                details: Some(format!("discovered_routes={}", routes.len())),
            }),
        ),
        Err(err) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(HealthPayload {
                service: "scout",
                status: "not_ready",
                ready: false,
                details: Some(err.to_string()),
            }),
        ),
    }
}

pub(crate) async fn get_routes(State(state): State<AppState>) -> Json<Vec<RouteInfo>> {
    match discover_routes(&state.docker, &state.network).await {
        Ok(routes) => Json(routes),
        Err(err) => {
            warn!("route discovery failed: {err}");
            Json(vec![])
        }
    }
}
