//! Axum 0.8 HTTPS router and strict HTTP security middleware for Phase 3.
//!
//! Enforces:
//! - Strict `Host` header validation (`<BOUND_IP>:<PORT>`)
//! - 64 KiB maximum HTTP request body size
//! - 15-second HTTP request timeout
//! - Zero CORS middleware (same-origin only)
//! - Endpoints: `GET /api/v1/health`, `GET /dashboard`, `GET /api/v1/ws`

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use tower_http::limit::RequestBodyLimitLayer;
use tracing::warn;

use crate::server::ws;

/// Maximum allowed HTTP request body size (64 KiB).
pub const MAX_HTTP_BODY_BYTES: usize = 65_536;

/// Maximum duration for handling a single HTTP request (15 seconds).
pub const HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Bundled ES5-compatible LAN test page (no external CDN dependencies).
const DASHBOARD_TEST_HTML: &str = include_str!("../../../frontend/dashboard/index.html");

/// Shared immutable runtime state passed to Axum handlers and middleware.
pub struct HttpServerState {
    pub bind_ip: Ipv4Addr,
    pub port: u16,
    pub expected_host: String,
    pub expected_origin: String,
    pub shutdown_token: CancellationToken,
    pub ws_idle_timeout: Duration,
}

impl HttpServerState {
    pub fn new(
        bind_ip: Ipv4Addr,
        port: u16,
        shutdown_token: CancellationToken,
        ws_idle_timeout: Duration,
    ) -> Self {
        let expected_host = format!("{bind_ip}:{port}");
        let expected_origin = format!("https://{expected_host}");
        Self {
            bind_ip,
            port,
            expected_host,
            expected_origin,
            shutdown_token,
            ws_idle_timeout,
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

/// Builds the Phase 3 Axum [`Router`] with strict Host validation, body limit,
/// request timeout, and zero CORS headers.
pub fn build_router(state: Arc<HttpServerState>) -> Router {
    Router::new()
        .route("/api/v1/health", get(health_handler))
        .route("/dashboard", get(dashboard_handler))
        .route("/api/v1/ws", get(ws::ws_handler))
        .fallback(not_found_handler)
        .layer(RequestBodyLimitLayer::new(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn(request_timeout_middleware))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            validate_host_header,
        ))
        .with_state(state)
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
            (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": {
                        "code": "FORBIDDEN",
                        "message": "Invalid Host header"
                    }
                })),
            )
                .into_response()
        }
        None => {
            warn!(
                expected = %state.expected_host,
                "Rejected HTTP request with missing Host header"
            );
            (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": "Missing Host header"
                    }
                })),
            )
                .into_response()
        }
    }
}

async fn request_timeout_middleware(request: Request, next: Next) -> Response {
    match tokio::time::timeout(HTTP_REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => (
            StatusCode::REQUEST_TIMEOUT,
            Json(json!({
                "error": {
                    "code": "REQUEST_TIMEOUT",
                    "message": "HTTP request timed out"
                }
            })),
        )
            .into_response(),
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
            phase: 3,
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
        Html(DASHBOARD_TEST_HTML),
    )
}

async fn not_found_handler() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "error": {
                "code": "NOT_FOUND",
                "message": "Endpoint not found"
            }
        })),
    )
}
