use axum::{extract::State, Json};
use bollard::Docker;
use tracing::warn;

use crate::search::{discover_routes, RouteInfo};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) docker: Docker,
    pub(crate) network: String,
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
