//! WebSocket endpoint (`/api/v1/ws`) with strict Origin validation, initial
//! `auth` frame verification, category-filtered live monitoring broadcast
//! (`monitoring.subscribe`, `monitoring.unsubscribe`, `monitoring.snapshot`,
//! `monitoring.update`), immediate revocation termination, JSON ping/pong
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
use tokio::sync::broadcast;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::devices::AuthenticatedDevice;
use crate::monitoring::{FilteredMonitoringPayload, MonitoringCategory, MonitoringSnapshot};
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
    categories: Option<Vec<String>>,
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
struct MonitoringSubscriptionAck {
    #[serde(rename = "type")]
    msg_type: &'static str,
    categories: Vec<MonitoringCategory>,
}

#[derive(Debug, Serialize)]
struct MonitoringDataFrame {
    #[serde(rename = "type")]
    msg_type: &'static str,
    data: FilteredMonitoringPayload,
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

struct WsSessionState {
    revoke_token: CancellationToken,
    authed: Option<AuthenticatedDevice>,
    subscribed_categories: Vec<MonitoringCategory>,
    monitoring_rx: Option<broadcast::Receiver<Arc<MonitoringSnapshot>>>,
    last_sent_monitoring: Option<FilteredMonitoringPayload>,
}

impl WsSessionState {
    fn new() -> Self {
        Self {
            revoke_token: CancellationToken::new(),
            authed: None,
            subscribed_categories: Vec::new(),
            monitoring_rx: None,
            last_sent_monitoring: None,
        }
    }
}

async fn handle_ws_connection(mut socket: WebSocket, state: Arc<HttpServerState>) {
    info!("WebSocket client connected");
    let idle_duration = state.ws_idle_timeout;
    let idle_sleep = tokio::time::sleep(idle_duration);
    tokio::pin!(idle_sleep);

    let mut session = WsSessionState::new();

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
            _ = session.revoke_token.cancelled() => {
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
            broadcast_res = recv_monitoring(&mut session.monitoring_rx), if session.monitoring_rx.is_some() && !session.subscribed_categories.is_empty() && session.authed.is_some() => {
                match broadcast_res {
                    Ok(snapshot) => {
                        let current = snapshot.filter_categories(&session.subscribed_categories);
                        let delta = match &session.last_sent_monitoring {
                            Some(prev) => current.diff_from(prev),
                            None => Some(current.clone()),
                        };
                        if let Some(changed) = delta {
                            if let Ok(payload) = serde_json::to_string(&MonitoringDataFrame {
                                msg_type: "monitoring.update",
                                data: changed,
                            }) {
                                if socket.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                                session.last_sent_monitoring = Some(current);
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        debug!(skipped, "Slow WS client lagged behind monitoring broadcast; continuing");
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        session.monitoring_rx = None;
                    }
                }
            }
            maybe_msg = socket.recv() => {
                match maybe_msg {
                    Some(Ok(msg)) => {
                        idle_sleep.as_mut().reset(Instant::now() + idle_duration);
                        if !handle_incoming_message(&mut socket, msg, &state, &mut session).await {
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

    if let (Some(dev), Some(pairing)) = (session.authed.as_ref(), state.pairing.as_ref()) {
        pairing.unregister_ws_session(&dev.device_id, &session.revoke_token);
        state.notify_pairing_changed();
    }

    info!("WebSocket session terminated");
}

async fn recv_monitoring(
    rx: &mut Option<broadcast::Receiver<Arc<MonitoringSnapshot>>>,
) -> Result<Arc<MonitoringSnapshot>, broadcast::error::RecvError> {
    match rx.as_mut() {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

async fn handle_incoming_message(
    socket: &mut WebSocket,
    msg: Message,
    state: &HttpServerState,
    session: &mut WsSessionState,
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
                            if let Some(prev) = session.authed.as_ref() {
                                pairing
                                    .unregister_ws_session(&prev.device_id, &session.revoke_token);
                            }
                            pairing
                                .register_ws_session(&dev.device_id, session.revoke_token.clone());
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
                            session.authed = Some(dev);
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
                "monitoring.subscribe" => {
                    if session.authed.is_none() {
                        return send_ws_error(
                            socket,
                            "UNAUTHORIZED",
                            "WebSocket authentication required before subscribing to monitoring",
                        )
                        .await;
                    }
                    let Some(monitoring) = &state.monitoring else {
                        return send_ws_error(
                            socket,
                            "SERVICE_UNAVAILABLE",
                            "Monitoring service unavailable",
                        )
                        .await;
                    };

                    let parsed_cats = match env.categories {
                        Some(raw_list) => {
                            if raw_list.len() > MonitoringCategory::ALL.len() {
                                return send_ws_error(
                                    socket,
                                    "BAD_REQUEST",
                                    "Too many monitoring categories requested",
                                )
                                .await;
                            }
                            let mut cats = Vec::new();
                            for item in raw_list {
                                match MonitoringCategory::parse_strict(&item) {
                                    Some(c) if !cats.contains(&c) => cats.push(c),
                                    Some(_) => {}
                                    None => {
                                        return send_ws_error(
                                            socket,
                                            "BAD_REQUEST",
                                            "Unknown monitoring category",
                                        )
                                        .await;
                                    }
                                }
                            }
                            cats
                        }
                        None => MonitoringCategory::ALL.to_vec(),
                    };

                    session.subscribed_categories = parsed_cats.clone();
                    if session.monitoring_rx.is_none() {
                        session.monitoring_rx = Some(monitoring.subscribe());
                    }

                    if let Ok(ack) = serde_json::to_string(&MonitoringSubscriptionAck {
                        msg_type: "monitoring.subscription",
                        categories: parsed_cats.clone(),
                    }) {
                        if socket.send(Message::Text(ack.into())).await.is_err() {
                            return false;
                        }
                    }

                    if !parsed_cats.is_empty() {
                        let snap = monitoring.latest_snapshot();
                        let filtered = snap.filter_categories(&parsed_cats);
                        if let Ok(frame) = serde_json::to_string(&MonitoringDataFrame {
                            msg_type: "monitoring.snapshot",
                            data: filtered.clone(),
                        }) {
                            if socket.send(Message::Text(frame.into())).await.is_err() {
                                return false;
                            }
                            session.last_sent_monitoring = Some(filtered);
                        }
                    } else {
                        session.last_sent_monitoring = None;
                    }
                    true
                }
                "monitoring.unsubscribe" => {
                    session.subscribed_categories.clear();
                    session.monitoring_rx = None;
                    session.last_sent_monitoring = None;
                    if let Ok(ack) = serde_json::to_string(&MonitoringSubscriptionAck {
                        msg_type: "monitoring.subscription",
                        categories: Vec::new(),
                    }) {
                        return socket.send(Message::Text(ack.into())).await.is_ok();
                    }
                    true
                }
                _ => {
                    if session.authed.is_none() {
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
                        "Requested operation is scheduled for a later phase",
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
