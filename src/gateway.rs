//! Pingora gateway service implementation.
//!
//! Usage example:
//! - Build with `Gateway::from_config(...)`.
//! - Attach to `http_proxy_service(...)`.
//! - Enforce opaque API keys via `X-Herald-Key` in `request_filter`.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use bytes::Bytes;
use http::{Method, Uri};
use pingora::http::ResponseHeader;
use pingora::prelude::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::config::{GatewayConfig, RouteConfig};
use crate::cqrs::api_keys_read::ApiKeysReadHandler;
use crate::cqrs::api_keys_write::ApiKeysWriteHandler;
use crate::cqrs::users_read::UsersReadHandler;
use crate::cqrs::users_write::UsersWriteHandler;
use crate::dashboard::{
    dashboard_content_type, dashboard_dir, dashboard_relative_file, is_dashboard_request_path,
    map_route_for_dashboard, respond_bytes, DashboardPayload, DashboardStats,
    DASHBOARD_API_KEYS_ENDPOINT, DASHBOARD_API_KEYS_GENERATE_ENDPOINT, DASHBOARD_EVENTS_ENDPOINT,
    DASHBOARD_LOGIN_ENDPOINT, DASHBOARD_ROUTES_ENDPOINT, DASHBOARD_USERS_ENDPOINT,
    HEALTH_LIVE_ENDPOINT, HEALTH_READY_ENDPOINT,
};
use crate::db::{ApiKeyRecord, Database, GeneratedApiKey, UserRecord};
use crate::routing::{fetch_dynamic_routes, resolve_route, scout_refresh_interval};
use crate::secrets::{generate_token_hex, hash_secret};

const DASHBOARD_SESSION_COOKIE: &str = "herald_dashboard_session";
const DASHBOARD_SESSION_TTL_SECS: u64 = 8 * 60 * 60;
const ROUTE_REFRESH_STALE_MULTIPLIER: u64 = 3;
const ROUTE_REFRESH_MIN_STALE_SECS: u64 = 15;

pub(crate) struct Gateway {
    config: Arc<GatewayConfig>,
    db: Arc<Database>,
    dashboard_auth: DashboardAuth,
    dashboard_sessions: Arc<Mutex<HashMap<String, Instant>>>,
    dynamic_cache: Arc<Mutex<DynamicRouteCache>>,
    route_refresh_state: Arc<Mutex<RouteRefreshState>>,
    route_refresh_stop: Arc<AtomicBool>,
    shutdown_flag: Arc<AtomicBool>,
    active_requests: Arc<AtomicUsize>,
    total_requests: Arc<AtomicU64>,
    recent_requests: Arc<Mutex<VecDeque<Instant>>>,
    active_by_upstream: Arc<Mutex<HashMap<String, usize>>>,
    events_tx: broadcast::Sender<UpstreamActivityEvent>,
}

#[derive(Clone)]
struct DashboardAuth {
    username: String,
    password_hash: String,
}

/// Per-request context passed through Pingora lifecycle hooks.
#[derive(Default)]
pub(crate) struct Ctx {
    upstream: Option<(String, u16)>,
    tracked_request: bool,
    tracked_upstream: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct DynamicRouteCache {
    routes: Vec<RouteConfig>,
}

#[derive(Debug, Clone, Default)]
struct RouteRefreshState {
    last_attempt_unix: Option<u64>,
    last_success_unix: Option<u64>,
    consecutive_failures: u64,
    last_error: Option<String>,
}

#[derive(Debug, Clone)]
struct RouteRefreshSnapshot {
    scout_enabled: bool,
    last_attempt_unix: Option<u64>,
    last_success_unix: Option<u64>,
    consecutive_failures: u64,
    last_error: Option<String>,
    stale_after_secs: u64,
    stale: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct UpstreamActivityEvent {
    upstream: String,
    active_for_upstream: usize,
    active_requests: usize,
    total_requests: u64,
    requests_last_60s: usize,
}

#[derive(Debug, Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Debug, Deserialize)]
struct CreateUserRequest {
    username: String,
}

#[derive(Debug, Deserialize)]
struct GenerateApiKeyRequest {
    user_id: i64,
}

#[derive(Debug, Serialize)]
struct ErrorPayload {
    error: String,
}

#[derive(Debug, Serialize)]
struct HealthLivePayload {
    service: &'static str,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct HealthReadyPayload {
    service: &'static str,
    status: &'static str,
    ready: bool,
    scout_enabled: bool,
    route_refresh_stale: bool,
    route_refresh_stale_after_secs: u64,
    route_refresh_last_attempt_unix: Option<u64>,
    route_refresh_last_success_unix: Option<u64>,
    route_refresh_consecutive_failures: u64,
    route_refresh_last_error: Option<String>,
}

#[derive(Debug, Serialize)]
struct LoginResponse {
    ok: bool,
    username: String,
}

#[derive(Debug, Serialize)]
struct UsersPayload {
    users: Vec<UserRecord>,
}

#[derive(Debug, Serialize)]
struct ApiKeysPayload {
    api_keys: Vec<ApiKeyRecord>,
}

#[derive(Debug, Serialize)]
struct GenerateApiKeyResponse {
    generated: GeneratedApiKey,
}

impl Gateway {
    /// Construct a gateway from static config, event bus, and database handle.
    ///
    /// Usage example:
    /// - `Gateway::from_config(config, events_tx, db)`
    pub(crate) fn from_config(
        config: Arc<GatewayConfig>,
        events_tx: broadcast::Sender<UpstreamActivityEvent>,
        db: Arc<Database>,
        shutdown_flag: Arc<AtomicBool>,
    ) -> Self {
        let username =
            std::env::var("HERALD_DASHBOARD_USER").unwrap_or_else(|_| "admin".to_string());
        let password = std::env::var("HERALD_DASHBOARD_PASSWORD")
            .unwrap_or_else(|_| "change-me-now".to_string());
        let route_refresh_state = Arc::new(Mutex::new(RouteRefreshState::default()));
        let route_refresh_stop = Arc::new(AtomicBool::new(false));

        let gateway = Self {
            config,
            db,
            dashboard_auth: DashboardAuth {
                username,
                password_hash: hash_secret(&password),
            },
            dashboard_sessions: Arc::new(Mutex::new(HashMap::new())),
            dynamic_cache: Arc::new(Mutex::new(DynamicRouteCache::default())),
            route_refresh_state,
            route_refresh_stop,
            shutdown_flag,
            active_requests: Arc::new(AtomicUsize::new(0)),
            total_requests: Arc::new(AtomicU64::new(0)),
            recent_requests: Arc::new(Mutex::new(VecDeque::new())),
            active_by_upstream: Arc::new(Mutex::new(HashMap::new())),
            events_tx,
        };

        gateway.spawn_route_refresh_loop();
        gateway
    }

    /// Parse API key from inbound request header.
    ///
    /// Usage example:
    /// - `X-Herald-Key: <opaque-key>`
    fn request_api_key(&self, session: &Session) -> Option<String> {
        session
            .req_header()
            .headers
            .get("x-herald-key")
            .or_else(|| session.req_header().headers.get("x-herald-api-key"))
            .and_then(|v: &http::HeaderValue| v.to_str().ok())
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(ToString::to_string)
    }

    async fn is_valid_api_key(&self, session: &Session) -> bool {
        let Some(provided) = self.request_api_key(session) else {
            return false;
        };
        matches!(
            ApiKeysReadHandler::validate(&self.db, &provided).await,
            Ok(true)
        )
    }

    fn strip_api_key_header(&self, session: &mut Session) {
        let _ = session.req_header_mut().remove_header("x-herald-key");
        let _ = session.req_header_mut().remove_header("x-herald-api-key");
    }

    fn dashboard_cookie_token(&self, session: &Session) -> Option<String> {
        let cookies = session
            .req_header()
            .headers
            .get(http::header::COOKIE)
            .and_then(|v: &http::HeaderValue| v.to_str().ok())?;
        for pair in cookies.split(';') {
            let mut parts = pair.trim().splitn(2, '=');
            let name = parts.next()?.trim();
            let value = parts.next()?.trim();
            if name == DASHBOARD_SESSION_COOKIE && !value.is_empty() {
                return Some(value.to_string());
            }
        }
        None
    }

    fn is_dashboard_authenticated(&self, session: &Session) -> bool {
        let Some(token) = self.dashboard_cookie_token(session) else {
            return false;
        };

        let mut sessions = self
            .dashboard_sessions
            .lock()
            .expect("dashboard sessions poisoned");
        let now = Instant::now();
        sessions.retain(|_, expires_at| *expires_at > now);
        sessions.get(&token).is_some()
    }

    fn create_dashboard_session(&self) -> Result<String, String> {
        let token = generate_token_hex(24)?;
        let mut sessions = self
            .dashboard_sessions
            .lock()
            .expect("dashboard sessions poisoned");
        sessions.insert(
            token.clone(),
            Instant::now() + Duration::from_secs(DASHBOARD_SESSION_TTL_SECS),
        );
        Ok(token)
    }

    async fn read_json<T: DeserializeOwned>(
        &self,
        session: &mut Session,
    ) -> std::result::Result<T, String> {
        let mut body = Vec::new();
        while let Some(chunk) = session
            .read_request_body()
            .await
            .map_err(|e| format!("failed to read request body: {e}"))?
        {
            body.extend_from_slice(&chunk);
        }

        serde_json::from_slice::<T>(&body).map_err(|e| format!("invalid JSON request body: {e}"))
    }

    async fn respond_json<T: Serialize>(
        &self,
        session: &mut Session,
        status: u16,
        payload: &T,
    ) -> Result<bool> {
        self.respond_json_with_headers(session, status, payload, &[])
            .await
    }

    async fn respond_json_with_headers<T: Serialize>(
        &self,
        session: &mut Session,
        status: u16,
        payload: &T,
        headers: &[(String, String)],
    ) -> Result<bool> {
        let body =
            serde_json::to_vec(payload).unwrap_or_else(|_: serde_json::Error| b"{}".to_vec());
        let mut header = ResponseHeader::build(status, None)?;
        header.insert_header("Content-Type", "application/json")?;
        header.insert_header("Cache-Control", "no-store")?;
        header.insert_header("Content-Length", body.len().to_string())?;
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("set-cookie") {
                header.append_header("Set-Cookie", value.as_str())?;
            }
        }

        session
            .write_response_header(Box::new(header), false)
            .await?;
        session
            .write_response_body(Some(Bytes::from(body)), true)
            .await?;
        Ok(true)
    }

    async fn respond_json_error(
        &self,
        session: &mut Session,
        status: u16,
        message: &str,
    ) -> Result<bool> {
        self.respond_json(
            session,
            status,
            &ErrorPayload {
                error: message.to_string(),
            },
        )
        .await
    }

    fn record_request_and_count_last_60s(&self) -> usize {
        let now = Instant::now();
        let mut recent = self
            .recent_requests
            .lock()
            .expect("recent request stats poisoned");
        recent.push_back(now);
        while let Some(front) = recent.front() {
            if now.duration_since(*front) > Duration::from_secs(60) {
                recent.pop_front();
            } else {
                break;
            }
        }
        recent.len()
    }

    fn count_last_60s(&self) -> usize {
        let now = Instant::now();
        let mut recent = self
            .recent_requests
            .lock()
            .expect("recent request stats poisoned");
        while let Some(front) = recent.front() {
            if now.duration_since(*front) > Duration::from_secs(60) {
                recent.pop_front();
            } else {
                break;
            }
        }
        recent.len()
    }

    fn spawn_route_refresh_loop(&self) {
        let Some(scout_url) = self.config.scout_url.clone() else {
            return;
        };

        let refresh_interval = scout_refresh_interval(&self.config);
        let cache = self.dynamic_cache.clone();
        let state = self.route_refresh_state.clone();
        let stop = self.route_refresh_stop.clone();
        let shutdown = self.shutdown_flag.clone();

        std::thread::spawn(move || loop {
            if stop.load(Ordering::Relaxed) || shutdown.load(Ordering::Relaxed) {
                return;
            }

            let attempt_unix = unix_ts_now();
            {
                let mut refresh_state = state.lock().expect("route refresh state poisoned");
                refresh_state.last_attempt_unix = Some(attempt_unix);
            }

            match fetch_dynamic_routes(&scout_url) {
                Ok(routes) => {
                    {
                        let mut route_cache = cache.lock().expect("dynamic cache poisoned");
                        route_cache.routes = routes;
                    }

                    let mut refresh_state = state.lock().expect("route refresh state poisoned");
                    refresh_state.last_success_unix = Some(unix_ts_now());
                    refresh_state.consecutive_failures = 0;
                    refresh_state.last_error = None;
                }
                Err(err) => {
                    let mut refresh_state = state.lock().expect("route refresh state poisoned");
                    refresh_state.consecutive_failures =
                        refresh_state.consecutive_failures.saturating_add(1);
                    refresh_state.last_error = Some(err);
                }
            }

            let cycle_start = Instant::now();
            while cycle_start.elapsed() < refresh_interval {
                if stop.load(Ordering::Relaxed) || shutdown.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }

    fn route_refresh_stale_after_secs(&self) -> u64 {
        let interval_secs = scout_refresh_interval(&self.config).as_secs().max(1);
        interval_secs
            .saturating_mul(ROUTE_REFRESH_STALE_MULTIPLIER)
            .max(ROUTE_REFRESH_MIN_STALE_SECS)
    }

    fn route_refresh_snapshot(&self) -> RouteRefreshSnapshot {
        let stale_after_secs = self.route_refresh_stale_after_secs();
        let now = unix_ts_now();
        let scout_enabled = self.config.scout_url.is_some();

        let refresh_state = self
            .route_refresh_state
            .lock()
            .expect("route refresh state poisoned")
            .clone();

        let stale = if !scout_enabled {
            false
        } else if let Some(last_success_unix) = refresh_state.last_success_unix {
            now.saturating_sub(last_success_unix) > stale_after_secs
        } else {
            true
        };

        RouteRefreshSnapshot {
            scout_enabled,
            last_attempt_unix: refresh_state.last_attempt_unix,
            last_success_unix: refresh_state.last_success_unix,
            consecutive_failures: refresh_state.consecutive_failures,
            last_error: refresh_state.last_error,
            stale_after_secs,
            stale,
        }
    }

    async fn handle_health_request(&self, session: &mut Session, path: &str) -> Result<bool> {
        if path == HEALTH_LIVE_ENDPOINT {
            return self
                .respond_json(
                    session,
                    200,
                    &HealthLivePayload {
                        service: "herald-gateway",
                        status: "live",
                    },
                )
                .await;
        }

        let refresh = self.route_refresh_snapshot();
        let ready = !self.shutdown_flag.load(Ordering::Relaxed)
            && (!refresh.scout_enabled || !refresh.stale);
        let status_code = if ready { 200 } else { 503 };
        let status = if ready { "ready" } else { "not_ready" };

        self.respond_json(
            session,
            status_code,
            &HealthReadyPayload {
                service: "herald-gateway",
                status,
                ready,
                scout_enabled: refresh.scout_enabled,
                route_refresh_stale: refresh.stale,
                route_refresh_stale_after_secs: refresh.stale_after_secs,
                route_refresh_last_attempt_unix: refresh.last_attempt_unix,
                route_refresh_last_success_unix: refresh.last_success_unix,
                route_refresh_consecutive_failures: refresh.consecutive_failures,
                route_refresh_last_error: refresh.last_error,
            },
        )
        .await
    }

    fn current_routes(&self) -> Vec<RouteConfig> {
        let mut routes = self
            .dynamic_cache
            .lock()
            .expect("dynamic cache poisoned")
            .routes
            .clone();
        routes.extend(self.config.routes.clone());
        routes
    }

    fn current_dynamic_routes(&self) -> Vec<RouteConfig> {
        self.dynamic_cache
            .lock()
            .expect("dynamic cache poisoned")
            .routes
            .clone()
    }

    async fn serve_dashboard_routes(&self, session: &mut Session) -> Result<bool> {
        let routes = self.current_dynamic_routes();
        let refresh = self.route_refresh_snapshot();
        let payload = DashboardPayload {
            routes: routes.iter().map(map_route_for_dashboard).collect(),
            stats: DashboardStats {
                active_requests: self.active_requests.load(Ordering::Relaxed),
                total_requests: self.total_requests.load(Ordering::Relaxed),
                requests_last_60s: self.count_last_60s(),
                dynamic_routes_count: routes.len(),
                active_by_upstream: self
                    .active_by_upstream
                    .lock()
                    .expect("upstream stats poisoned")
                    .clone(),
                route_refresh_last_attempt_unix: refresh.last_attempt_unix,
                route_refresh_last_success_unix: refresh.last_success_unix,
                route_refresh_consecutive_failures: refresh.consecutive_failures,
                route_refresh_last_error: refresh.last_error,
                route_refresh_stale_after_secs: refresh.stale_after_secs,
                route_refresh_stale: refresh.stale,
            },
        };
        self.respond_json(session, 200, &payload).await
    }

    async fn serve_dashboard_users(&self, session: &mut Session) -> Result<bool> {
        match UsersReadHandler::list(&self.db).await {
            Ok(users) => {
                self.respond_json(session, 200, &UsersPayload { users })
                    .await
            }
            Err(err) => self.respond_json_error(session, 500, &err).await,
        }
    }

    async fn create_dashboard_user(&self, session: &mut Session) -> Result<bool> {
        let payload: CreateUserRequest = match self.read_json(session).await {
            Ok(payload) => payload,
            Err(err) => return self.respond_json_error(session, 400, &err).await,
        };

        match UsersWriteHandler::create(&self.db, &payload.username).await {
            Ok(user) => self.respond_json(session, 201, &user).await,
            Err(err) => self.respond_json_error(session, 400, &err).await,
        }
    }

    async fn serve_dashboard_api_keys(&self, session: &mut Session) -> Result<bool> {
        match ApiKeysReadHandler::list(&self.db).await {
            Ok(api_keys) => {
                self.respond_json(session, 200, &ApiKeysPayload { api_keys })
                    .await
            }
            Err(err) => self.respond_json_error(session, 500, &err).await,
        }
    }

    async fn generate_dashboard_api_key(&self, session: &mut Session) -> Result<bool> {
        let payload: GenerateApiKeyRequest = match self.read_json(session).await {
            Ok(payload) => payload,
            Err(err) => return self.respond_json_error(session, 400, &err).await,
        };

        match ApiKeysWriteHandler::generate_for_user(&self.db, payload.user_id).await {
            Ok(generated) => {
                self.respond_json(session, 201, &GenerateApiKeyResponse { generated })
                    .await
            }
            Err(err) if err.contains("already has an API key") => {
                self.respond_json_error(session, 409, &err).await
            }
            Err(err) if err.contains("not found") => {
                self.respond_json_error(session, 404, &err).await
            }
            Err(err) => self.respond_json_error(session, 400, &err).await,
        }
    }

    async fn login_dashboard(&self, session: &mut Session) -> Result<bool> {
        let payload: LoginRequest = match self.read_json(session).await {
            Ok(payload) => payload,
            Err(err) => return self.respond_json_error(session, 400, &err).await,
        };

        let username_ok = payload.username.trim() == self.dashboard_auth.username;
        let password_hash = hash_secret(payload.password.trim());
        let password_ok = constant_time_eq(
            password_hash.as_bytes(),
            self.dashboard_auth.password_hash.as_bytes(),
        );

        if !username_ok || !password_ok {
            return self
                .respond_json_error(session, 401, "invalid dashboard credentials")
                .await;
        }

        let token = match self.create_dashboard_session() {
            Ok(token) => token,
            Err(err) => return self.respond_json_error(session, 500, &err).await,
        };

        let cookie = format!(
            "{DASHBOARD_SESSION_COOKIE}={token}; Path=/internals/dashboard; HttpOnly; SameSite=Lax; Max-Age={DASHBOARD_SESSION_TTL_SECS}"
        );
        self.respond_json_with_headers(
            session,
            200,
            &LoginResponse {
                ok: true,
                username: self.dashboard_auth.username.clone(),
            },
            &[("Set-Cookie".to_string(), cookie)],
        )
        .await
    }

    async fn serve_dashboard_asset(&self, session: &mut Session, path: &str) -> Result<bool> {
        let Some(rel) = dashboard_relative_file(path) else {
            session.respond_error(400).await?;
            return Ok(true);
        };

        let disk_path = PathBuf::from(dashboard_dir()).join(&rel);
        let final_path = if disk_path.exists() {
            disk_path
        } else {
            PathBuf::from(dashboard_dir()).join("index.html")
        };

        let body = match fs::read(&final_path) {
            Ok(bytes) => bytes,
            Err(_) => {
                session.respond_error(404).await?;
                return Ok(true);
            }
        };

        let content_type = dashboard_content_type(final_path.to_string_lossy().as_ref());
        respond_bytes(session, 200, content_type, body).await?;
        Ok(true)
    }

    async fn serve_dashboard_events(&self, session: &mut Session) -> Result<bool> {
        let mut header = ResponseHeader::build(200, None)?;
        header.insert_header("Content-Type", "text/event-stream")?;
        header.insert_header("Cache-Control", "no-cache")?;
        header.insert_header("Connection", "keep-alive")?;
        session
            .write_response_header(Box::new(header), false)
            .await?;

        let mut rx = self.events_tx.subscribe();
        let mut ticker = tokio::time::interval(Duration::from_secs(20));

        loop {
            if self.shutdown_flag.load(Ordering::Relaxed) {
                let _ = session
                    .write_response_body(
                        Some(Bytes::from("event: shutdown\ndata: server stopping\n\n")),
                        false,
                    )
                    .await;
                break;
            }

            tokio::select! {
                evt = rx.recv() => {
                    match evt {
                        Ok(payload) => {
                            let json = serde_json::to_string(&payload)
                                .unwrap_or_else(|_: serde_json::Error| "{}".to_string());
                            let frame = format!("event: upstream\ndata: {json}\n\n");
                            if session.write_response_body(Some(Bytes::from(frame)), false).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = ticker.tick() => {
                    if self.shutdown_flag.load(Ordering::Relaxed) {
                        let _ = session
                            .write_response_body(
                                Some(Bytes::from("event: shutdown\ndata: server stopping\n\n")),
                                false,
                            )
                            .await;
                        break;
                    }
                    if session
                        .write_response_body(Some(Bytes::from(": ping\n\n")), false)
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }

        Ok(true)
    }

    async fn handle_dashboard_request(&self, session: &mut Session, path: &str) -> Result<bool> {
        let method = session.req_header().method.clone();

        if path == DASHBOARD_LOGIN_ENDPOINT {
            return if method == Method::POST {
                self.login_dashboard(session).await
            } else {
                self.respond_json_error(session, 405, "method not allowed")
                    .await
            };
        }

        let protected = matches!(
            path,
            DASHBOARD_ROUTES_ENDPOINT
                | DASHBOARD_EVENTS_ENDPOINT
                | DASHBOARD_USERS_ENDPOINT
                | DASHBOARD_API_KEYS_ENDPOINT
                | DASHBOARD_API_KEYS_GENERATE_ENDPOINT
        );

        if protected && !self.is_dashboard_authenticated(session) {
            return self
                .respond_json_error(session, 401, "dashboard login required")
                .await;
        }

        match path {
            DASHBOARD_ROUTES_ENDPOINT if method == Method::GET => {
                self.serve_dashboard_routes(session).await
            }
            DASHBOARD_EVENTS_ENDPOINT if method == Method::GET => {
                self.serve_dashboard_events(session).await
            }
            DASHBOARD_USERS_ENDPOINT if method == Method::GET => {
                self.serve_dashboard_users(session).await
            }
            DASHBOARD_USERS_ENDPOINT if method == Method::POST => {
                self.create_dashboard_user(session).await
            }
            DASHBOARD_API_KEYS_ENDPOINT if method == Method::GET => {
                self.serve_dashboard_api_keys(session).await
            }
            DASHBOARD_API_KEYS_GENERATE_ENDPOINT if method == Method::POST => {
                self.generate_dashboard_api_key(session).await
            }
            _ => self.serve_dashboard_asset(session, path).await,
        }
    }
}

#[async_trait]
impl ProxyHttp for Gateway {
    type CTX = Ctx;

    fn new_ctx(&self) -> Self::CTX {
        Ctx::default()
    }

    async fn request_filter(&self, session: &mut Session, ctx: &mut Self::CTX) -> Result<bool> {
        let original_uri = session.req_header().uri.clone();
        let path = original_uri.path();

        if path == HEALTH_LIVE_ENDPOINT || path == HEALTH_READY_ENDPOINT {
            return self.handle_health_request(session, path).await;
        }

        if is_dashboard_request_path(path) {
            return self.handle_dashboard_request(session, path).await;
        }

        if !self.is_valid_api_key(session).await {
            session.respond_error(401).await?;
            return Ok(true);
        }

        self.strip_api_key_header(session);

        let host_header = session
            .req_header()
            .headers
            .get(http::header::HOST)
            .and_then(|v: &http::HeaderValue| v.to_str().ok());
        let route_table = self.current_routes();
        let route = resolve_route(
            &self.config.default_upstream_host,
            self.config.default_upstream_port,
            &route_table,
            host_header,
            path,
        );

        ctx.upstream = Some((route.upstream_host.clone(), route.upstream_port));

        if !ctx.tracked_request {
            let active_now = self.active_requests.fetch_add(1, Ordering::Relaxed) + 1;
            let total_now = self.total_requests.fetch_add(1, Ordering::Relaxed) + 1;
            let requests_last_60s = self.record_request_and_count_last_60s();
            ctx.tracked_request = true;
            ctx.tracked_upstream = Some(route.upstream_host.clone());
            let mut per_upstream = self
                .active_by_upstream
                .lock()
                .expect("upstream stats poisoned");
            let upstream_now = {
                let value = per_upstream.entry(route.upstream_host.clone()).or_insert(0);
                *value += 1;
                *value
            };
            let _ = self.events_tx.send(UpstreamActivityEvent {
                upstream: route.upstream_host.clone(),
                active_for_upstream: upstream_now,
                active_requests: active_now,
                total_requests: total_now,
                requests_last_60s,
            });
        }

        let rewritten = if let Some(q) = original_uri.query() {
            format!("{}?{q}", route.new_path)
        } else {
            route.new_path
        };

        let mut parts = original_uri.into_parts();
        let Ok(path_and_query) = rewritten.parse() else {
            session.respond_error(400).await?;
            return Ok(true);
        };
        parts.path_and_query = Some(path_and_query);

        let Ok(new_uri) = Uri::from_parts(parts) else {
            session.respond_error(400).await?;
            return Ok(true);
        };
        session.req_header_mut().set_uri(new_uri);

        Ok(false)
    }

    async fn logging(&self, _session: &mut Session, _e: Option<&Error>, ctx: &mut Self::CTX)
    where
        Self::CTX: Send + Sync,
    {
        if ctx.tracked_request {
            let active_now = self
                .active_requests
                .fetch_sub(1, Ordering::Relaxed)
                .saturating_sub(1);
            let total_now = self.total_requests.load(Ordering::Relaxed);
            let requests_last_60s = self.count_last_60s();
            if let Some(upstream) = ctx.tracked_upstream.take() {
                let mut per_upstream = self
                    .active_by_upstream
                    .lock()
                    .expect("upstream stats poisoned");
                let mut upstream_now = 0usize;
                if let Some(current) = per_upstream.get_mut(&upstream) {
                    if *current > 1 {
                        *current -= 1;
                        upstream_now = *current;
                    } else {
                        per_upstream.remove(&upstream);
                    }
                }
                let _ = self.events_tx.send(UpstreamActivityEvent {
                    upstream,
                    active_for_upstream: upstream_now,
                    active_requests: active_now,
                    total_requests: total_now,
                    requests_last_60s,
                });
            }
            ctx.tracked_request = false;
        }
    }

    async fn upstream_peer(
        &self,
        _session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> Result<Box<HttpPeer>> {
        let (host, port) = ctx.upstream.clone().unwrap_or_else(|| {
            (
                self.config.default_upstream_host.clone(),
                self.config.default_upstream_port,
            )
        });

        Ok(Box::new(HttpPeer::new(
            (host.as_str(), port),
            false,
            "".to_string(),
        )))
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.shutdown_flag.store(true, Ordering::Relaxed);
        self.route_refresh_stop.store(true, Ordering::Relaxed);
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }

    let mut diff = 0u8;
    for (lhs, rhs) in left.iter().zip(right.iter()) {
        diff |= lhs ^ rhs;
    }
    diff == 0
}

fn unix_ts_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|_| Duration::from_secs(0))
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GatewayConfig;
    #[tokio::test]
    async fn from_config_keeps_database_handle() {
        let config = Arc::new(GatewayConfig {
            listen_addr: "127.0.0.1:8080".to_string(),
            default_upstream_host: "default".to_string(),
            default_upstream_port: 9000,
            scout_url: None,
            scout_refresh_secs: None,
            routes: vec![],
        });
        let db = Arc::new(Database::new("sqlite::memory:").await.expect("db"));
        let (events_tx, _) = broadcast::channel::<UpstreamActivityEvent>(16);
        let shutdown_flag = Arc::new(AtomicBool::new(false));

        let gateway = Gateway::from_config(config, events_tx, db.clone(), shutdown_flag);

        assert!(Arc::ptr_eq(&gateway.db, &db));
    }

    #[test]
    fn constant_time_eq_requires_exact_match() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
