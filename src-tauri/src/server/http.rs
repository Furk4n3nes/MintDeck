//! Axum 0.8 HTTP router and strict HTTP security middleware for Phases 3–4.
//!
//! Enforces:
//! - Strict `Host` header validation (`<BOUND_IP>:<PORT>`)
//! - 64 KiB maximum HTTP request body size
//! - 15-second HTTP request timeout
//! - Zero CORS middleware (same-origin only)
//! - Endpoints:
//!   - `GET /api/v1/health`
//!   - `GET /dashboard`
//!   - `GET /api/v1/ws`
//!   - `POST /api/v1/pairing/request`
//!   - `POST /api/v1/pairing/status`
//!   - `POST /api/v1/pairing/claim`
//!   - `GET /api/v1/auth/me` (Bearer token protected)

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use tower_http::limit::RequestBodyLimitLayer;
use tracing::warn;

use crate::actions::{ActionEngine, ActionExecuteOutcome, ActionExecuteRequest};
use crate::database::repositories::action_logs_repository::find_by_execution_id_for_device;
use crate::database::repositories::dashboards_repository::{
    find_action_by_id, find_action_for_button, list_dashboards,
    resolve_active_dashboard_for_device, resolve_dashboard_by_id_for_device,
};
use crate::database::repositories::devices_repository::insert_audit_log;
use crate::database::Database;
use crate::devices::{AuthenticatedDevice, DevicePairingService};
use crate::error::{AppError, AppResult};
use crate::monitoring::{
    list_monitoring_history_sources, query_monitoring_history, HistorySeriesRequest,
    MonitoringService,
};
use crate::security::auth::RemoteRole;
use crate::server::DashboardUpdatedBroadcast;
use crate::server::{ws, ActionResultBroadcast};

/// Maximum allowed HTTP request body size (64 KiB).
pub const MAX_HTTP_BODY_BYTES: usize = 65_536;

/// Maximum duration for handling a single HTTP request (15 seconds).
pub const HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Bundled ES5-compatible LAN dashboard page (no external CDN dependencies).
const DASHBOARD_HTML: &str = include_str!("../../../frontend/dashboard/index.html");

/// Shared pure-ES5 2D Canvas chart engine reused by the LAN dashboard.
const DASHBOARD_CHARTS_JS: &str = include_str!("../../../frontend/desktop/js/charts.js");

/// Callback invoked when pairing state changes (used by Tauri to notify desktop UI).
pub type PairingChangeCallback = Arc<dyn Fn() + Send + Sync>;

/// Shared immutable runtime state passed to Axum handlers and middleware.
pub struct HttpServerState {
    pub bind_ip: Ipv4Addr,
    pub port: u16,
    pub expected_host: String,
    pub expected_origin: String,
    pub shutdown_token: CancellationToken,
    pub ws_idle_timeout: Duration,
    pub pairing: Option<Arc<DevicePairingService>>,
    pub monitoring: Option<Arc<MonitoringService>>,
    pub database: Option<Arc<Database>>,
    pub action_engine: Option<Arc<ActionEngine>>,
    pub action_result_tx: broadcast::Sender<ActionResultBroadcast>,
    pub dashboard_updated_tx: broadcast::Sender<DashboardUpdatedBroadcast>,
    pub on_pairing_changed: Option<PairingChangeCallback>,
    pub on_confirmation_required: Option<PairingChangeCallback>,
}

impl HttpServerState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bind_ip: Ipv4Addr,
        port: u16,
        shutdown_token: CancellationToken,
        ws_idle_timeout: Duration,
        pairing: Option<Arc<DevicePairingService>>,
        monitoring: Option<Arc<MonitoringService>>,
        database: Option<Arc<Database>>,
        action_engine: Option<Arc<ActionEngine>>,
        action_result_tx: broadcast::Sender<ActionResultBroadcast>,
        dashboard_updated_tx: broadcast::Sender<DashboardUpdatedBroadcast>,
        on_pairing_changed: Option<PairingChangeCallback>,
        on_confirmation_required: Option<PairingChangeCallback>,
    ) -> Self {
        let expected_host = format!("{bind_ip}:{port}");
        let expected_origin = format!("http://{expected_host}");
        Self {
            bind_ip,
            port,
            expected_host,
            expected_origin,
            shutdown_token,
            ws_idle_timeout,
            pairing,
            monitoring,
            database,
            action_engine,
            action_result_tx,
            dashboard_updated_tx,
            on_pairing_changed,
            on_confirmation_required,
        }
    }

    pub fn notify_pairing_changed(&self) {
        if let Some(cb) = &self.on_pairing_changed {
            cb();
        }
    }

    pub fn notify_confirmation_required(&self) {
        if let Some(cb) = &self.on_confirmation_required {
            cb();
        }
    }
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
    version: &'static str,
    phase: u8,
}

#[derive(Debug, Deserialize)]
struct PairingRequestPayload {
    device_id: String,
    #[serde(default)]
    client_id: Option<String>,
    device_name: String,
    claim_secret: String,
}

#[derive(Debug, Deserialize)]
struct PairingCheckPayload {
    request_id: String,
    claim_secret: String,
}

/// Builds the Axum [`Router`] with strict Host validation, body limit,
/// request timeout, and zero CORS headers.
pub fn build_router(state: Arc<HttpServerState>) -> Router {
    Router::new()
        .route("/api/v1/health", get(health_handler))
        .route("/dashboard", get(dashboard_handler))
        .route("/dashboard/js/charts.js", get(dashboard_charts_js_handler))
        .route("/api/v1/ws", get(ws::ws_handler))
        .route("/api/v1/pairing/request", post(pairing_request_handler))
        .route("/api/v1/pairing/status", post(pairing_status_handler))
        .route("/api/v1/pairing/claim", post(pairing_claim_handler))
        .route("/api/v1/auth/me", get(auth_me_handler))
        .route(
            "/api/v1/monitoring/current",
            get(monitoring_current_handler),
        )
        .route(
            "/api/v1/monitoring/history",
            get(monitoring_history_handler),
        )
        .route(
            "/api/v1/monitoring/history/sources",
            get(monitoring_history_sources_handler),
        )
        .route("/api/v1/dashboards", get(dashboards_list_handler))
        .route("/api/v1/dashboards/active", get(dashboards_active_handler))
        .route(
            "/api/v1/dashboards/{dashboard_id}",
            get(dashboard_by_id_handler),
        )
        .route(
            "/api/v1/dashboards/{dashboard_id}/buttons/{button_id}/execute",
            post(button_execute_handler),
        )
        .route("/api/v1/actions/execute", post(action_execute_handler))
        .route("/api/v1/actions/{execution_id}", get(action_status_handler))
        .fallback(not_found_handler)
        .layer(RequestBodyLimitLayer::new(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn(request_timeout_middleware))
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            validate_host_header,
        ))
        .with_state(state)
}

async fn security_headers_middleware(request: Request, next: Next) -> Response {
    let is_api = request.uri().path().starts_with("/api/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    headers.insert(
        header::HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    if is_api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

async fn validate_host_header(
    State(state): State<Arc<HttpServerState>>,
    request: Request,
    next: Next,
) -> Response {
    let host_header = request
        .headers()
        .get(header::HOST)
        .and_then(|val| val.to_str().ok());

    match host_header {
        Some(actual) if actual == state.expected_host => next.run(request).await,
        Some(actual) => {
            warn!(
                host = actual,
                expected = %state.expected_host,
                "Rejected HTTP request with invalid Host header"
            );
            error_json(StatusCode::FORBIDDEN, "FORBIDDEN", "Invalid Host header")
        }
        None => {
            warn!(
                expected = %state.expected_host,
                "Rejected HTTP request with missing Host header"
            );
            error_json(
                StatusCode::BAD_REQUEST,
                "BAD_REQUEST",
                "Missing Host header",
            )
        }
    }
}

async fn request_timeout_middleware(request: Request, next: Next) -> Response {
    match tokio::time::timeout(HTTP_REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => error_json(
            StatusCode::REQUEST_TIMEOUT,
            "REQUEST_TIMEOUT",
            "HTTP request timed out",
        ),
    }
}

async fn health_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(HealthResponse {
            status: "ok",
            service: "mintdeck",
            version: env!("CARGO_PKG_VERSION"),
            phase: 5,
        }),
    )
}

async fn dashboard_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        Html(DASHBOARD_HTML),
    )
}

async fn dashboard_charts_js_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        DASHBOARD_CHARTS_JS,
    )
}

async fn pairing_request_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    Json(payload): Json<PairingRequestPayload>,
) -> Response {
    let Some(pairing) = &state.pairing else {
        return error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Pairing service unavailable",
        );
    };

    let remote_hint = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Unknown browser")
        .chars()
        .take(80)
        .collect::<String>();

    let effective_device_id = payload
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&payload.device_id);

    match pairing.create_pairing_request(
        effective_device_id,
        &payload.device_name,
        &payload.claim_secret,
        &remote_hint,
    ) {
        Ok(created) => {
            state.notify_pairing_changed();
            (
                StatusCode::CREATED,
                [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
                Json(created),
            )
                .into_response()
        }
        Err(err) => map_app_error(err),
    }
}

async fn pairing_status_handler(
    State(state): State<Arc<HttpServerState>>,
    Json(payload): Json<PairingCheckPayload>,
) -> Response {
    let Some(pairing) = &state.pairing else {
        return error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Pairing service unavailable",
        );
    };

    match pairing.check_pairing_status(&payload.request_id, &payload.claim_secret) {
        Ok(status) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(status),
        )
            .into_response(),
        Err(err) => map_app_error(err),
    }
}

async fn pairing_claim_handler(
    State(state): State<Arc<HttpServerState>>,
    Json(payload): Json<PairingCheckPayload>,
) -> Response {
    let Some(pairing) = &state.pairing else {
        return error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Pairing service unavailable",
        );
    };

    match pairing.claim_pairing(&payload.request_id, &payload.claim_secret) {
        Ok(claim) => {
            state.notify_pairing_changed();
            (
                StatusCode::OK,
                [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
                Json(claim),
            )
                .into_response()
        }
        Err(err) => map_app_error(err),
    }
}

async fn auth_me_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
) -> Response {
    let Some(pairing) = &state.pairing else {
        return error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Authentication service unavailable",
        );
    };

    let Some(auth_header) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return error_json(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Missing Authorization Bearer token",
        );
    };

    let Some(token) = auth_header.strip_prefix("Bearer ") else {
        return error_json(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Invalid Authorization scheme; expected Bearer token",
        );
    };

    match pairing.authenticate_token(token, None) {
        Ok(dev) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(json!({
                "device_id": dev.device_id,
                "role": dev.role.as_str()
            })),
        )
            .into_response(),
        Err(_) => error_json(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Invalid or revoked device token",
        ),
    }
}

async fn monitoring_current_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
) -> Response {
    let (Some(pairing), Some(monitoring)) = (&state.pairing, &state.monitoring) else {
        return error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Monitoring service unavailable",
        );
    };

    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return error_json(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Missing or invalid Authorization Bearer token",
        );
    };

    if pairing.authenticate_token(token, None).is_err() {
        return error_json(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Invalid or revoked device token",
        );
    }

    let snapshot = monitoring.latest_snapshot();
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json((*snapshot).clone()),
    )
        .into_response()
}

struct MonitoringHistoryQueryParams {
    series: Option<String>,
    metric: Option<String>,
    source: Option<String>,
}

fn parse_series_params(
    params: &MonitoringHistoryQueryParams,
) -> Result<Vec<HistorySeriesRequest>, String> {
    if let Some(raw_series) = &params.series {
        let mut out = Vec::new();
        for token in raw_series.split(',') {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((metric, src)) = trimmed.split_once('|') {
                out.push(HistorySeriesRequest {
                    metric_key: metric.trim().to_string(),
                    source: src.trim().to_string(),
                });
            } else {
                out.push(HistorySeriesRequest {
                    metric_key: trimmed.to_string(),
                    source: String::new(),
                });
            }
        }
        if out.is_empty() {
            return Err("series query parameter must contain at least one metric".to_string());
        }
        return Ok(out);
    }

    if let Some(metric) = &params.metric {
        return Ok(vec![HistorySeriesRequest {
            metric_key: metric.trim().to_string(),
            source: params.source.clone().unwrap_or_default().trim().to_string(),
        }]);
    }

    Err("missing required 'series' or 'metric' query parameter".to_string())
}

fn verify_bearer_auth(state: &HttpServerState, headers: &HeaderMap) -> Option<Response> {
    let Some(pairing) = &state.pairing else {
        return Some(history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Authentication service unavailable",
        ));
    };

    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return Some(history_envelope_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Missing or invalid Authorization Bearer token",
        ));
    };

    if pairing.authenticate_token(token, None).is_err() {
        return Some(history_envelope_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Invalid or revoked device token",
        ));
    }

    None
}

fn decode_query_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query_map(query: Option<&str>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(q) = query else {
        return map;
    };
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(decode_query_component(k), decode_query_component(v));
    }
    map
}

fn parse_history_query_params(
    query: Option<&str>,
) -> Result<(i64, i64, Vec<HistorySeriesRequest>), String> {
    let map = parse_query_map(query);
    let from_ms = map
        .get("from")
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| "Query parameters 'from' and 'to' (UTC Unix ms) are required".to_string())?;
    let to_ms = map
        .get("to")
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| "Query parameters 'from' and 'to' (UTC Unix ms) are required".to_string())?;

    let params = MonitoringHistoryQueryParams {
        series: map.get("series").cloned(),
        metric: map.get("metric").cloned(),
        source: map.get("source").cloned(),
    };
    let series = parse_series_params(&params)?;
    Ok((from_ms, to_ms, series))
}

fn parse_sources_query_params(query: Option<&str>) -> Result<(i64, i64), String> {
    let map = parse_query_map(query);
    let from_ms = map
        .get("from")
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| "Query parameters 'from' and 'to' (UTC Unix ms) are required".to_string())?;
    let to_ms = map
        .get("to")
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| "Query parameters 'from' and 'to' (UTC Unix ms) are required".to_string())?;
    Ok((from_ms, to_ms))
}

async fn monitoring_history_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(resp) = verify_bearer_auth(&state, &headers) {
        return resp;
    }

    let Some(database) = &state.database else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "History database unavailable",
        );
    };

    let (from_ms, to_ms, series) = match parse_history_query_params(uri.query()) {
        Ok(parsed) => parsed,
        Err(msg) => return history_envelope_error(StatusCode::BAD_REQUEST, "BAD_REQUEST", &msg),
    };

    match query_monitoring_history(database, from_ms, to_ms, series).await {
        Ok(data) => history_envelope_ok(data),
        Err(AppError::Validation(msg)) => {
            history_envelope_error(StatusCode::BAD_REQUEST, "BAD_REQUEST", &msg)
        }
        Err(_) => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to query monitoring history",
        ),
    }
}

async fn monitoring_history_sources_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(resp) = verify_bearer_auth(&state, &headers) {
        return resp;
    }

    let Some(database) = &state.database else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "History database unavailable",
        );
    };

    let (from_ms, to_ms) = match parse_sources_query_params(uri.query()) {
        Ok(parsed) => parsed,
        Err(msg) => return history_envelope_error(StatusCode::BAD_REQUEST, "BAD_REQUEST", &msg),
    };

    match list_monitoring_history_sources(database, from_ms, to_ms).await {
        Ok(data) => history_envelope_ok(data),
        Err(AppError::Validation(msg)) => {
            history_envelope_error(StatusCode::BAD_REQUEST, "BAD_REQUEST", &msg)
        }
        Err(_) => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to discover monitoring history sources",
        ),
    }
}

fn envelope_timestamp_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn history_envelope_ok<T: Serialize>(data: T) -> Response {
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(json!({
            "success": true,
            "data": data,
            "error": null,
            "timestamp": envelope_timestamp_ms()
        })),
    )
        .into_response()
}

fn history_envelope_error(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(json!({
            "success": false,
            "data": null,
            "error": {
                "code": code,
                "message": message
            },
            "timestamp": envelope_timestamp_ms()
        })),
    )
        .into_response()
}

async fn not_found_handler() -> impl IntoResponse {
    error_json(StatusCode::NOT_FOUND, "NOT_FOUND", "Endpoint not found")
}

fn map_app_error(err: AppError) -> Response {
    match err {
        AppError::Validation(msg) => error_json(StatusCode::BAD_REQUEST, "BAD_REQUEST", &msg),
        AppError::Security(msg) => error_json(StatusCode::FORBIDDEN, "FORBIDDEN", &msg),
        _ => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal server error",
        ),
    }
}

fn error_json(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(json!({
            "error": {
                "code": code,
                "message": message
            }
        })),
    )
        .into_response()
}

fn authenticate_device_bearer(
    state: &HttpServerState,
    headers: &HeaderMap,
) -> Result<AuthenticatedDevice, Box<Response>> {
    let Some(pairing) = &state.pairing else {
        return Err(Box::new(history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Authentication service unavailable",
        )));
    };
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return Err(Box::new(history_envelope_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Missing or invalid Authorization Bearer token",
        )));
    };
    pairing.authenticate_token(token, None).map_err(|_| {
        Box::new(history_envelope_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Invalid or revoked device token",
        ))
    })
}

async fn dashboards_list_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = authenticate_device_bearer(&state, &headers) {
        return *resp;
    }
    let Some(db) = &state.database else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Database unavailable",
        );
    };
    let db = Arc::clone(db);
    let res = tokio::task::spawn_blocking(move || db.with_connection(|c| list_dashboards(c))).await;
    match res {
        Ok(Ok(list)) => history_envelope_ok(json!({ "dashboards": list })),
        _ => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to list dashboards",
        ),
    }
}

async fn dashboards_active_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
) -> Response {
    let dev = match authenticate_device_bearer(&state, &headers) {
        Ok(d) => d,
        Err(resp) => return *resp,
    };
    let Some(db) = &state.database else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Database unavailable",
        );
    };
    let db = Arc::clone(db);
    let dev_id = dev.device_id;
    let res = tokio::task::spawn_blocking(move || {
        db.with_connection(|c| resolve_active_dashboard_for_device(c, &dev_id))
    })
    .await;
    match res {
        Ok(Ok(resolved)) => history_envelope_ok(resolved),
        _ => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to resolve active dashboard",
        ),
    }
}

async fn dashboard_by_id_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    AxumPath(dashboard_id): AxumPath<String>,
) -> Response {
    let dev = match authenticate_device_bearer(&state, &headers) {
        Ok(d) => d,
        Err(resp) => return *resp,
    };
    let Some(db) = &state.database else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Database unavailable",
        );
    };
    let db = Arc::clone(db);
    let dev_id = dev.device_id;
    let res = tokio::task::spawn_blocking(move || {
        db.with_connection(|c| resolve_dashboard_by_id_for_device(c, &dashboard_id, Some(&dev_id)))
    })
    .await;
    match res {
        Ok(Ok(Some(resolved))) => history_envelope_ok(resolved),
        Ok(Ok(None)) => {
            history_envelope_error(StatusCode::NOT_FOUND, "NOT_FOUND", "Dashboard not found")
        }
        _ => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to load dashboard",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct ExecuteButtonBody {
    request_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ExecuteActionBody {
    action_id: String,
    request_id: Option<String>,
}

async fn button_execute_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    AxumPath((dashboard_id, button_id)): AxumPath<(String, String)>,
    Json(body): Json<ExecuteButtonBody>,
) -> Response {
    let dev = match authenticate_device_bearer(&state, &headers) {
        Ok(d) => d,
        Err(resp) => return *resp,
    };
    let (Some(db), Some(engine)) = (&state.database, &state.action_engine) else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Action engine unavailable",
        );
    };
    if dev.role != RemoteRole::Controller {
        let db_audit = Arc::clone(db);
        let dev_id = dev.device_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let now_ms = envelope_timestamp_ms();
            let _ = db_audit.with_connection(|c| {
                insert_audit_log(
                    c,
                    "action_execute_forbidden",
                    "remote_device",
                    Some(&dev_id),
                    "viewer role attempted button execute over REST",
                    now_ms,
                )
            });
        })
        .await;
        return history_envelope_error(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Controller role required to execute actions",
        );
    }

    let db = Arc::clone(db);
    let engine = Arc::clone(engine);
    let dev_id = dev.device_id;
    let role = dev.role;
    let res = tokio::task::spawn_blocking(move || {
        let action = db
            .with_connection(|c| find_action_for_button(c, &dashboard_id, &button_id, &dev_id))?
            .ok_or_else(|| AppError::Validation("button or action not found".to_string()))?;
        engine.execute_request(ActionExecuteRequest {
            device_id: dev_id,
            role,
            request_id: body.request_id,
            action,
        })
    })
    .await;

    map_execute_outcome(&state, res)
}

async fn action_execute_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    Json(body): Json<ExecuteActionBody>,
) -> Response {
    let dev = match authenticate_device_bearer(&state, &headers) {
        Ok(d) => d,
        Err(resp) => return *resp,
    };
    let (Some(db), Some(engine)) = (&state.database, &state.action_engine) else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Action engine unavailable",
        );
    };
    if dev.role != RemoteRole::Controller {
        let db_audit = Arc::clone(db);
        let dev_id = dev.device_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let now_ms = envelope_timestamp_ms();
            let _ = db_audit.with_connection(|c| {
                insert_audit_log(
                    c,
                    "action_execute_forbidden",
                    "remote_device",
                    Some(&dev_id),
                    "viewer role attempted action execute over REST",
                    now_ms,
                )
            });
        })
        .await;
        return history_envelope_error(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Controller role required to execute actions",
        );
    }

    let db = Arc::clone(db);
    let engine = Arc::clone(engine);
    let dev_id = dev.device_id;
    let role = dev.role;
    let res = tokio::task::spawn_blocking(move || {
        let action = db
            .with_connection(|c| find_action_by_id(c, &body.action_id))?
            .ok_or_else(|| AppError::Validation("action_id not found".to_string()))?;
        engine.execute_request(ActionExecuteRequest {
            device_id: dev_id,
            role,
            request_id: body.request_id,
            action,
        })
    })
    .await;

    map_execute_outcome(&state, res)
}

fn map_execute_outcome(
    state: &HttpServerState,
    res: Result<AppResult<ActionExecuteOutcome>, tokio::task::JoinError>,
) -> Response {
    match res {
        Ok(Ok(outcome)) => {
            if matches!(outcome, ActionExecuteOutcome::PendingConfirmation { .. }) {
                state.notify_confirmation_required();
            }
            history_envelope_ok(outcome)
        }
        Ok(Err(AppError::Security(msg))) => {
            history_envelope_error(StatusCode::FORBIDDEN, "FORBIDDEN", &msg)
        }
        Ok(Err(AppError::Validation(msg))) => {
            history_envelope_error(StatusCode::BAD_REQUEST, "BAD_REQUEST", &msg)
        }
        Ok(Err(AppError::Unsupported(msg))) => {
            history_envelope_error(StatusCode::UNPROCESSABLE_ENTITY, "UNSUPPORTED", &msg)
        }
        _ => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to execute action",
        ),
    }
}

async fn action_status_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    AxumPath(execution_id): AxumPath<String>,
) -> Response {
    let dev = match authenticate_device_bearer(&state, &headers) {
        Ok(d) => d,
        Err(resp) => return *resp,
    };
    if dev.role != RemoteRole::Controller {
        return history_envelope_error(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Controller role required to query action status",
        );
    }
    let Some(db) = &state.database else {
        return history_envelope_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Database unavailable",
        );
    };
    let db = Arc::clone(db);
    let dev_id = dev.device_id;
    let res = tokio::task::spawn_blocking(move || {
        db.with_connection(|c| find_by_execution_id_for_device(c, &execution_id, &dev_id))
    })
    .await;

    match res {
        Ok(Ok(Some(rec))) => history_envelope_ok(json!({
            "execution_id": rec.execution_id,
            "action_id": rec.action_id,
            "action_type": rec.action_type,
            "status": rec.execution_status.as_str(),
            "result_json": rec.result_json,
            "failure_reason": rec.failure_reason,
            "executed_at": rec.executed_at,
            "duration_ms": rec.duration_ms,
        })),
        Ok(Ok(None)) => history_envelope_error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "Action execution not found for this device",
        ),
        _ => history_envelope_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Failed to query action status",
        ),
    }
}
