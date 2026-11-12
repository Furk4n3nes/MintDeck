//! WebSocket endpoint (`/api/v1/ws`) with strict Origin validation, initial
//! `auth` frame verification, immediate revocation termination, JSON ping/pong
//! heartbeat, message size limit, idle timeout, and clean shutdown Close frame.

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
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::devices::AuthenticatedDevice;
use crate::server::http::HttpServerState;

/// Maximum allowed WebSocket message and frame payload size (64 KiB).
pub const MAX_WS_MESSAGE_BYTES: usize = 65_536;

/// Default server-side WebSocket idle timeout (45 seconds).
pub const DEFAULT_WS_IDLE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Deserialize)]
struct IncomingWsEnvelope {
    #[serde(rename = "type")]
    msg_type: String,
    token: Option<String>,
    device_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct PongMessage {
    #[serde(rename = "type")]
    msg_type: &'static str,
}

#[derive(Debug, Serialize)]
struct AuthOkMessage<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    device_id: &'a str,
    role: &'static str,
}

#[derive(Debug, Serialize)]
struct WsErrorMessage {
    #[serde(rename = "type")]
    msg_type: &'static str,
    code: &'static str,
    message: &'static str,
}

/// Validates the WebSocket `Origin` header strictly against
/// `http://<BOUND_IP>:<PORT>` before upgrading the connection.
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

    let session_revoke_token = CancellationToken::new();
    let mut authed: Option<AuthenticatedDevice> = None;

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
            _ = session_revoke_token.cancelled() => {
                info!("Closing WebSocket connection immediately due to device revocation");
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 4001,
                        reason: "device revoked".into(),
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
                        if !handle_incoming_message(
                            &mut socket,
                            msg,
                            &state,
                            &mut authed,
                            &session_revoke_token,
                        )
                        .await
                        {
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

    if let (Some(dev), Some(pairing)) = (authed.as_ref(), state.pairing.as_ref()) {
        pairing.unregister_ws_session(&dev.device_id, &session_revoke_token);
        state.notify_pairing_changed();
    }

    info!("WebSocket session terminated");
}

async fn handle_incoming_message(
    socket: &mut WebSocket,
    msg: Message,
    state: &HttpServerState,
    authed: &mut Option<AuthenticatedDevice>,
    session_revoke_token: &CancellationToken,
) -> bool {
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

            let env = match serde_json::from_str::<IncomingWsEnvelope>(&text) {
                Ok(e) => e,
                Err(_) => {
                    return send_ws_error(
                        socket,
                        "BAD_REQUEST",
                        "Expected JSON object with string 'type' field",
                    )
                    .await;
                }
            };

            match env.msg_type.as_str() {
                "ping" => {
                    if let Ok(payload) = serde_json::to_string(&PongMessage { msg_type: "pong" }) {
                        return socket.send(Message::Text(payload.into())).await.is_ok();
                    }
                    true
                }
                "auth" => {
                    let Some(pairing) = &state.pairing else {
                        return send_ws_error(
                            socket,
                            "SERVICE_UNAVAILABLE",
                            "Authentication service unavailable",
                        )
                        .await;
                    };
                    let Some(token) = env.token.as_deref() else {
                        return send_ws_error(socket, "UNAUTHORIZED", "Missing auth token").await;
                    };
                    match pairing.authenticate_token(token, env.device_id.as_deref()) {
                        Ok(dev) => {
                            if let Some(prev) = authed.as_ref() {
                                pairing
                                    .unregister_ws_session(&prev.device_id, session_revoke_token);
                            }
                            pairing
                                .register_ws_session(&dev.device_id, session_revoke_token.clone());
                            let resp = AuthOkMessage {
                                msg_type: "auth.ok",
                                device_id: &dev.device_id,
                                role: dev.role.as_str(),
                            };
                            let ok = if let Ok(payload) = serde_json::to_string(&resp) {
                                socket.send(Message::Text(payload.into())).await.is_ok()
                            } else {
                                false
                            };
                            *authed = Some(dev);
                            state.notify_pairing_changed();
                            ok
                        }
                        Err(_) => {
                            let _ = send_ws_error(
                                socket,
                                "UNAUTHORIZED",
                                "Invalid, mismatched, or revoked device token",
                            )
                            .await;
                            let _ = socket
                                .send(Message::Close(Some(CloseFrame {
                                    code: 4001,
                                    reason: "unauthorized".into(),
                                })))
                                .await;
                            false
                        }
                    }
                }
                _ => {
                    if authed.is_none() {
                        return send_ws_error(
                            socket,
                            "UNAUTHORIZED",
                            "WebSocket authentication required before protected operations",
                        )
                        .await;
                    }
                    send_ws_error(
                        socket,
                        "SERVICE_UNAVAILABLE",
                        "Protected telemetry and remote action operations are scheduled for later phases",
                    )
                    .await
                }
            }
        }
        Message::Binary(_) => {
            send_ws_error(
                socket,
                "SERVICE_UNAVAILABLE",
                "Binary WebSocket frames are not supported",
            )
            .await
        }
        Message::Ping(payload) => socket.send(Message::Pong(payload)).await.is_ok(),
        Message::Pong(_) => true,
        Message::Close(_) => false,
    }
}

async fn send_ws_error(socket: &mut WebSocket, code: &'static str, message: &'static str) -> bool {
    if let Ok(payload) = serde_json::to_string(&WsErrorMessage {
        msg_type: "server.error",
        code,
        message,
    }) {
        return socket.send(Message::Text(payload.into())).await.is_ok();
    }
    false
}
