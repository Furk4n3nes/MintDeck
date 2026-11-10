//! Phase 3 WebSocket endpoint (`/api/v1/ws`) with strict Origin validation,
//! JSON ping/pong heartbeat, message size limit, idle timeout, and clean
//! shutdown Close frame delivery.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::Instant;
use tracing::{debug, info, warn};

use crate::server::http::HttpServerState;

/// Maximum allowed WebSocket message and frame payload size (64 KiB).
pub const MAX_WS_MESSAGE_BYTES: usize = 65_536;

/// Default server-side WebSocket idle timeout (45 seconds).
pub const DEFAULT_WS_IDLE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Deserialize)]
struct IncomingWsEnvelope {
    #[serde(rename = "type")]
    msg_type: String,
}

#[derive(Debug, Serialize)]
struct PongMessage {
    #[serde(rename = "type")]
    msg_type: &'static str,
}

#[derive(Debug, Serialize)]
struct WsErrorMessage {
    #[serde(rename = "type")]
    msg_type: &'static str,
    code: &'static str,
    message: &'static str,
}

/// Validates the WebSocket `Origin` header strictly against
/// `https://<BOUND_IP>:<PORT>` before upgrading the connection.
pub async fn ws_handler(
    State(state): State<Arc<HttpServerState>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|val| val.to_str().ok());

    match origin {
        Some(actual) if actual == state.expected_origin => {
            debug!(origin = actual, "Accepted WebSocket Origin");
        }
        Some(actual) => {
            warn!(
                origin = actual,
                expected = %state.expected_origin,
                "Rejected WebSocket upgrade with mismatched Origin header"
            );
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": {
                        "code": "FORBIDDEN",
                        "message": "WebSocket Origin header does not match bound server origin"
                    }
                })),
            )
                .into_response();
        }
        None => {
            warn!(
                expected = %state.expected_origin,
                "Rejected WebSocket upgrade with missing Origin header"
            );
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": {
                        "code": "FORBIDDEN",
                        "message": "Missing WebSocket Origin header"
                    }
                })),
            )
                .into_response();
        }
    }

    ws.max_message_size(MAX_WS_MESSAGE_BYTES)
        .max_frame_size(MAX_WS_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_ws_connection(socket, state))
}

async fn handle_ws_connection(mut socket: WebSocket, state: Arc<HttpServerState>) {
    info!("WebSocket client connected");
    let idle_duration = state.ws_idle_timeout;
    let idle_sleep = tokio::time::sleep(idle_duration);
    tokio::pin!(idle_sleep);

    loop {
        tokio::select! {
            _ = state.shutdown_token.cancelled() => {
                info!("Closing WebSocket connection due to server shutdown");
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 1001,
                        reason: "server shutting down".into(),
                    })))
                    .await;
                break;
            }
            _ = &mut idle_sleep => {
                info!(
                    idle_timeout_secs = idle_duration.as_secs(),
                    "Closing idle WebSocket connection"
                );
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 1000,
                        reason: "idle timeout".into(),
                    })))
                    .await;
                break;
            }
            maybe_msg = socket.recv() => {
                match maybe_msg {
                    Some(Ok(msg)) => {
                        idle_sleep.as_mut().reset(Instant::now() + idle_duration);
                        if !handle_incoming_message(&mut socket, msg).await {
                            break;
                        }
                    }
                    Some(Err(err)) => {
                        debug!(error = %err, "WebSocket receive error; closing session");
                        break;
                    }
                    None => {
                        debug!("WebSocket client disconnected");
                        break;
                    }
                }
            }
        }
    }

    info!("WebSocket session terminated");
}

async fn handle_incoming_message(socket: &mut WebSocket, msg: Message) -> bool {
    match msg {
        Message::Text(text) => {
            if text.len() > MAX_WS_MESSAGE_BYTES {
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 1009,
                        reason: "message too large".into(),
                    })))
                    .await;
                return false;
            }

            let response_json = match serde_json::from_str::<IncomingWsEnvelope>(&text) {
                Ok(env) if env.msg_type == "ping" => {
                    serde_json::to_string(&PongMessage { msg_type: "pong" }).ok()
                }
                Ok(_) => serde_json::to_string(&WsErrorMessage {
                    msg_type: "server.error",
                    code: "SERVICE_UNAVAILABLE",
                    message: "Only JSON ping/pong heartbeat is available in Phase 3",
                })
                .ok(),
                Err(_) => serde_json::to_string(&WsErrorMessage {
                    msg_type: "server.error",
                    code: "BAD_REQUEST",
                    message: "Expected JSON object with string 'type' field",
                })
                .ok(),
            };

            if let Some(payload) = response_json {
                if socket.send(Message::Text(payload.into())).await.is_err() {
                    return false;
                }
            }
            true
        }
        Message::Binary(_) => {
            if let Ok(payload) = serde_json::to_string(&WsErrorMessage {
                msg_type: "server.error",
                code: "SERVICE_UNAVAILABLE",
                message: "Binary WebSocket frames are not supported",
            }) {
                let _ = socket.send(Message::Text(payload.into())).await;
            }
            true
        }
        Message::Ping(payload) => socket.send(Message::Pong(payload)).await.is_ok(),
        Message::Pong(_) => true,
        Message::Close(_) => false,
    }
}
