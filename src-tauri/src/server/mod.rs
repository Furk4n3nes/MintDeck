//! Embedded HTTP/WS LAN server manager for MintDeck (Phase 3).
//!
//! Architecture & security guarantees:
//! - Runs on the existing shared Tokio runtime (never spawns a second runtime)
//! - Private home LAN HTTP + WebSocket (no TLS/HTTPS/WSS or certificates)
//! - IPv4-only binding to a specific selected address (never `0.0.0.0`)
//! - `ServerStatus::Running` is reported **only** after `TcpListener::bind` succeeds
//! - Never silently changes port on `EADDRINUSE` (`ServerStatus::BindFailed`)
//! - Enforces a `Semaphore(64)` concurrent connection cap
//! - Uses `hyper::server::conn::http1::Builder` with WebSocket upgrade support
//!   and clean socket release on `stop().await`

pub mod http;
pub mod network;
pub mod ws;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use serde::Serialize;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, Mutex as AsyncMutex, Semaphore};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::actions::ActionEngine;
use crate::database::Database;
use crate::devices::DevicePairingService;
use crate::error::{AppError, AppResult};
use crate::monitoring::MonitoringService;
use crate::server::http::{build_router, HttpServerState, PairingChangeCallback};
use crate::server::network::{InterfaceSelection, NetworkInterfaceInfo};

/// Maximum concurrent TCP/HTTP/WS connections accepted by the embedded server.
pub const MAX_CONCURRENT_CONNECTIONS: usize = 64;

/// Maximum time to wait for in-flight HTTP/WS connections to drain on shutdown.
const SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

/// Honest lifecycle state of the embedded HTTP/WS LAN server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    Stopped,
    Starting,
    Running,
    BindFailed,
    InterfaceUnavailable,
    SelectionRequired,
    Stopping,
}

impl ServerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::BindFailed => "bind_failed",
            Self::InterfaceUnavailable => "interface_unavailable",
            Self::SelectionRequired => "selection_required",
            Self::Stopping => "stopping",
        }
    }

    pub fn display_text(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Starting => "Starting...",
            Self::Running => "Running (HTTP/WS – Local LAN)",
            Self::BindFailed => "Bind Failed",
            Self::InterfaceUnavailable => "Interface Unavailable",
            Self::SelectionRequired => "Interface Selection Required",
            Self::Stopping => "Stopping...",
        }
    }
}

/// Snapshot of the embedded server status exposed to local desktop IPC.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ServerStatusSnapshot {
    pub status: ServerStatus,
    pub status_code: &'static str,
    pub display_text: &'static str,
    pub bound_ip: Option<String>,
    pub bound_interface: Option<String>,
    pub configured_port: u16,
    pub configured_interface: String,
    pub dashboard_url: Option<String>,
    pub last_error: Option<String>,
}

/// Tunable runtime limits for [`ServerManager`] (defaults match Phase 3 spec;
/// tests may shorten timeouts or connection limits for deterministic testing).
#[derive(Debug, Clone, Copy)]
pub struct ServerLimits {
    pub max_concurrent_connections: usize,
    pub ws_idle_timeout: Duration,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self {
            max_concurrent_connections: MAX_CONCURRENT_CONNECTIONS,
            ws_idle_timeout: ws::DEFAULT_WS_IDLE_TIMEOUT,
        }
    }
}

struct RunningServerHandle {
    shutdown_token: CancellationToken,
    accept_task: JoinHandle<()>,
    bound_addr: SocketAddrV4,
    bound_interface: String,
}

/// Broadcast payload sent to active WS sessions when a pending dangerous action
/// is resolved locally (approved/executed or rejected).
#[derive(Debug, Clone)]
pub struct ActionResultBroadcast {
    pub target_device_id: String,
    pub execution_id: String,
    pub status: String,
    pub result_json: Option<String>,
    pub failure_reason: Option<String>,
}

/// Broadcast payload sent to active WS sessions when a dashboard or its buttons change.
#[derive(Debug, Clone)]
pub struct DashboardUpdatedBroadcast {
    pub dashboard_id: Option<String>,
}

/// Manages the lifecycle of the single embedded HTTP/WS LAN server.
pub struct ServerManager {
    limits: ServerLimits,
    status: RwLock<ServerStatusSnapshot>,
    running: AsyncMutex<Option<RunningServerHandle>>,
    pairing: Option<Arc<DevicePairingService>>,
    monitoring: Option<Arc<MonitoringService>>,
    database: Option<Arc<Database>>,
    action_engine: Option<Arc<ActionEngine>>,
    action_result_tx: broadcast::Sender<ActionResultBroadcast>,
    dashboard_updated_tx: broadcast::Sender<DashboardUpdatedBroadcast>,
    on_pairing_changed: RwLock<Option<PairingChangeCallback>>,
    on_confirmation_required: RwLock<Option<PairingChangeCallback>>,
}

impl ServerManager {
    /// Creates a new [`ServerManager`] with default Phase 3 limits.
    pub fn new(configured_port: u16, configured_interface: String) -> Self {
        Self::with_limits(
            configured_port,
            configured_interface,
            ServerLimits::default(),
        )
    }

    /// Creates a new [`ServerManager`] with custom limits (used by integration tests).
    pub fn with_limits(
        configured_port: u16,
        configured_interface: String,
        limits: ServerLimits,
    ) -> Self {
        Self::with_services(configured_port, configured_interface, limits, None, None)
    }

    /// Creates a new [`ServerManager`] wired with [`DevicePairingService`].
    pub fn with_limits_and_pairing(
        configured_port: u16,
        configured_interface: String,
        limits: ServerLimits,
        pairing: Option<Arc<DevicePairingService>>,
    ) -> Self {
        Self::with_services(configured_port, configured_interface, limits, pairing, None)
    }

    /// Creates a new [`ServerManager`] wired with pairing and monitoring services.
    pub fn with_services(
        configured_port: u16,
        configured_interface: String,
        limits: ServerLimits,
        pairing: Option<Arc<DevicePairingService>>,
        monitoring: Option<Arc<MonitoringService>>,
    ) -> Self {
        Self::with_all_services(
            configured_port,
            configured_interface,
            limits,
            pairing,
            monitoring,
            None,
        )
    }

    /// Creates a new [`ServerManager`] wired with pairing, monitoring, and SQLite database.
    pub fn with_all_services(
        configured_port: u16,
        configured_interface: String,
        limits: ServerLimits,
        pairing: Option<Arc<DevicePairingService>>,
        monitoring: Option<Arc<MonitoringService>>,
        database: Option<Arc<Database>>,
    ) -> Self {
        Self::with_action_engine(
            configured_port,
            configured_interface,
            limits,
            pairing,
            monitoring,
            database,
            None,
        )
    }

    /// Creates a new [`ServerManager`] wired with all services including [`ActionEngine`].
    pub fn with_action_engine(
        configured_port: u16,
        configured_interface: String,
        limits: ServerLimits,
        pairing: Option<Arc<DevicePairingService>>,
        monitoring: Option<Arc<MonitoringService>>,
        database: Option<Arc<Database>>,
        action_engine: Option<Arc<ActionEngine>>,
    ) -> Self {
        let initial = ServerStatusSnapshot {
            status: ServerStatus::Stopped,
            status_code: ServerStatus::Stopped.as_str(),
            display_text: ServerStatus::Stopped.display_text(),
            bound_ip: None,
            bound_interface: None,
            configured_port,
            configured_interface,
            dashboard_url: None,
            last_error: None,
        };
        let (action_result_tx, _) = broadcast::channel(64);
        let (dashboard_updated_tx, _) = broadcast::channel(32);

        Self {
            limits,
            status: RwLock::new(initial),
            running: AsyncMutex::new(None),
            pairing,
            monitoring,
            database,
            action_engine,
            action_result_tx,
            dashboard_updated_tx,
            on_pairing_changed: RwLock::new(None),
            on_confirmation_required: RwLock::new(None),
        }
    }

    /// Registers an optional callback invoked whenever remote pairing or WS
    /// session state changes (used by Tauri to emit `pairing://updated`).
    pub fn set_pairing_change_callback(&self, cb: PairingChangeCallback) {
        if let Ok(mut guard) = self.on_pairing_changed.write() {
            *guard = Some(cb);
        }
    }

    /// Registers an optional callback invoked when a remote action requires local
    /// desktop confirmation (used by Tauri to emit `action://confirmation-required`).
    pub fn set_confirmation_required_callback(&self, cb: PairingChangeCallback) {
        if let Ok(mut guard) = self.on_confirmation_required.write() {
            *guard = Some(cb);
        }
    }

    /// Notifies active WS sessions of a locally resolved action result.
    pub fn notify_action_result(&self, msg: ActionResultBroadcast) {
        let _ = self.action_result_tx.send(msg);
    }

    /// Broadcasts `dashboard.updated` to all authenticated WS sessions (best-effort).
    pub fn broadcast_dashboard_updated(&self, dashboard_id: Option<String>) {
        let _ = self
            .dashboard_updated_tx
            .send(DashboardUpdatedBroadcast { dashboard_id });
    }

    /// Returns the current honest server status snapshot.
    pub fn status_snapshot(&self) -> ServerStatusSnapshot {
        self.status
            .read()
            .map(|g| g.clone())
            .unwrap_or(ServerStatusSnapshot {
                status: ServerStatus::Stopped,
                status_code: ServerStatus::Stopped.as_str(),
                display_text: ServerStatus::Stopped.display_text(),
                bound_ip: None,
                bound_interface: None,
                configured_port: 0,
                configured_interface: String::new(),
                dashboard_url: None,
                last_error: Some("server status lock poisoned".to_string()),
            })
    }

    /// Returns the currently bound `(interface_name, ipv4, port)` if running.
    pub async fn active_binding(&self) -> Option<(String, Ipv4Addr, u16)> {
        let guard = self.running.lock().await;
        guard.as_ref().map(|h| {
            (
                h.bound_interface.clone(),
                *h.bound_addr.ip(),
                h.bound_addr.port(),
            )
        })
    }

    /// Resolves the LAN IPv4 interface using `configured_interface` and starts
    /// (or restarts) the embedded HTTP/WS server.
    pub async fn start_with_discovery(
        &self,
        configured_port: u16,
        configured_interface: &str,
    ) -> ServerStatusSnapshot {
        let interfaces = match network::discover_ipv4_interfaces() {
            Ok(list) => list,
            Err(err) => {
                self.stop().await;
                return self.update_status(ServerStatusSnapshot {
                    status: ServerStatus::InterfaceUnavailable,
                    status_code: ServerStatus::InterfaceUnavailable.as_str(),
                    display_text: ServerStatus::InterfaceUnavailable.display_text(),
                    bound_ip: None,
                    bound_interface: None,
                    configured_port,
                    configured_interface: configured_interface.to_string(),
                    dashboard_url: None,
                    last_error: Some(err.to_string()),
                });
            }
        };

        self.start_from_candidates(&interfaces, configured_port, configured_interface)
            .await
    }

    /// Applies interface selection rules to `candidates` and starts the server
    /// if a single valid IPv4 interface is selected.
    pub async fn start_from_candidates(
        &self,
        candidates: &[NetworkInterfaceInfo],
        configured_port: u16,
        configured_interface: &str,
    ) -> ServerStatusSnapshot {
        match network::select_interface(candidates, configured_interface) {
            InterfaceSelection::Selected(iface) => {
                match self
                    .start_on_address(
                        iface.ipv4,
                        configured_port,
                        &iface.name,
                        configured_interface,
                    )
                    .await
                {
                    Ok(snapshot) => snapshot,
                    Err(err) => {
                        error!(
                            interface = %iface.name,
                            ip = %iface.ipv4,
                            port = configured_port,
                            error = %err,
                            "Embedded HTTP/WS server failed to start"
                        );
                        self.status_snapshot()
                    }
                }
            }
            InterfaceSelection::SelectionRequired {
                candidates: eligible,
                reason,
            } => {
                self.stop().await;
                let names: Vec<&str> = eligible.iter().map(|i| i.name.as_str()).collect();
                warn!(
                    interfaces = ?names,
                    "Multiple eligible IPv4 interfaces detected; manual selection required"
                );
                self.update_status(ServerStatusSnapshot {
                    status: ServerStatus::SelectionRequired,
                    status_code: ServerStatus::SelectionRequired.as_str(),
                    display_text: ServerStatus::SelectionRequired.display_text(),
                    bound_ip: None,
                    bound_interface: None,
                    configured_port,
                    configured_interface: configured_interface.to_string(),
                    dashboard_url: None,
                    last_error: Some(reason),
                })
            }
            InterfaceSelection::Unavailable { reason } => {
                self.stop().await;
                warn!(reason = %reason, "No usable IPv4 interface available for LAN server");
                self.update_status(ServerStatusSnapshot {
                    status: ServerStatus::InterfaceUnavailable,
                    status_code: ServerStatus::InterfaceUnavailable.as_str(),
                    display_text: ServerStatus::InterfaceUnavailable.display_text(),
                    bound_ip: None,
                    bound_interface: None,
                    configured_port,
                    configured_interface: configured_interface.to_string(),
                    dashboard_url: None,
                    last_error: Some(reason),
                })
            }
        }
    }

    /// Starts (or restarts) the embedded HTTP/WS server bound strictly to
    /// `bind_ip:port` (never `0.0.0.0`).
    ///
    /// Note: `127.0.0.1` is accepted by this low-level method for automated
    /// integration tests; production discovery (`network::discover_ipv4_interfaces`)
    /// filters loopback out so LAN startup never binds loopback.
    pub async fn start_on_address(
        &self,
        bind_ip: Ipv4Addr,
        port: u16,
        interface_name: &str,
        configured_interface: &str,
    ) -> AppResult<ServerStatusSnapshot> {
        if bind_ip.is_unspecified() {
            return Err(AppError::Network(
                "Refusing to bind to 0.0.0.0; a specific IPv4 address is required".to_string(),
            ));
        }

        // Stop any previously running instance cleanly before rebinding.
        self.stop().await;

        self.update_status(ServerStatusSnapshot {
            status: ServerStatus::Starting,
            status_code: ServerStatus::Starting.as_str(),
            display_text: ServerStatus::Starting.display_text(),
            bound_ip: None,
            bound_interface: Some(interface_name.to_string()),
            configured_port: port,
            configured_interface: configured_interface.to_string(),
            dashboard_url: None,
            last_error: None,
        });

        // Bind TcpListener strictly to `bind_ip:port` (never 0.0.0.0).
        let requested_addr = SocketAddrV4::new(bind_ip, port);
        let listener = match TcpListener::bind(SocketAddr::V4(requested_addr)).await {
            Ok(l) => l,
            Err(err) => {
                let msg = if err.kind() == std::io::ErrorKind::AddrInUse {
                    format!(
                        "Port {port} on {bind_ip} is already in use; MintDeck will not switch ports automatically"
                    )
                } else {
                    format!("Failed to bind {bind_ip}:{port}: {err}")
                };
                self.update_status(ServerStatusSnapshot {
                    status: ServerStatus::BindFailed,
                    status_code: ServerStatus::BindFailed.as_str(),
                    display_text: ServerStatus::BindFailed.display_text(),
                    bound_ip: None,
                    bound_interface: Some(interface_name.to_string()),
                    configured_port: port,
                    configured_interface: configured_interface.to_string(),
                    dashboard_url: None,
                    last_error: Some(msg.clone()),
                });
                return Err(AppError::Network(msg));
            }
        };

        let actual_addr = match listener.local_addr() {
            Ok(SocketAddr::V4(v4)) => v4,
            Ok(SocketAddr::V6(_)) => {
                return Err(AppError::Network(
                    "Unexpected IPv6 socket address for IPv4-only server".to_string(),
                ));
            }
            Err(err) => {
                return Err(AppError::Network(format!(
                    "Failed to inspect bound socket address: {err}"
                )));
            }
        };

        let actual_port = actual_addr.port();
        let shutdown_token = CancellationToken::new();
        let pairing_cb = self.on_pairing_changed.read().ok().and_then(|g| g.clone());
        let confirm_cb = self
            .on_confirmation_required
            .read()
            .ok()
            .and_then(|g| g.clone());
        let http_state = Arc::new(HttpServerState::new(
            bind_ip,
            actual_port,
            shutdown_token.clone(),
            self.limits.ws_idle_timeout,
            self.pairing.clone(),
            self.monitoring.clone(),
            self.database.clone(),
            self.action_engine.clone(),
            self.action_result_tx.clone(),
            self.dashboard_updated_tx.clone(),
            pairing_cb,
            confirm_cb,
        ));
        let router = build_router(http_state);

        let limits = self.limits;
        let accept_shutdown = shutdown_token.clone();
        let accept_task = tokio::spawn(async move {
            run_accept_loop(listener, router, limits, accept_shutdown).await;
        });

        let mut running_guard = self.running.lock().await;
        *running_guard = Some(RunningServerHandle {
            shutdown_token,
            accept_task,
            bound_addr: actual_addr,
            bound_interface: interface_name.to_string(),
        });
        drop(running_guard);

        let dashboard_url = format!("http://{bind_ip}:{actual_port}/dashboard");
        let snapshot = self.update_status(ServerStatusSnapshot {
            status: ServerStatus::Running,
            status_code: ServerStatus::Running.as_str(),
            display_text: ServerStatus::Running.display_text(),
            bound_ip: Some(bind_ip.to_string()),
            bound_interface: Some(interface_name.to_string()),
            configured_port: actual_port,
            configured_interface: configured_interface.to_string(),
            dashboard_url: Some(dashboard_url.clone()),
            last_error: None,
        });

        info!(
            interface = interface_name,
            bind_ip = %bind_ip,
            port = actual_port,
            dashboard_url = %dashboard_url,
            "Embedded HTTP/WS server started"
        );

        Ok(snapshot)
    }

    /// Gracefully stops the embedded HTTP/WS server, sends WebSocket Close
    /// frames, drains active connections, awaits the accept loop task, and
    /// releases the bound TCP socket before returning.
    ///
    /// Safe and idempotent to call when already stopped.
    pub async fn stop(&self) {
        let handle = {
            let mut guard = self.running.lock().await;
            guard.take()
        };

        let Some(handle) = handle else {
            return;
        };

        let current = self.status_snapshot();
        self.update_status(ServerStatusSnapshot {
            status: ServerStatus::Stopping,
            status_code: ServerStatus::Stopping.as_str(),
            display_text: ServerStatus::Stopping.display_text(),
            bound_ip: current.bound_ip.clone(),
            bound_interface: current.bound_interface.clone(),
            configured_port: current.configured_port,
            configured_interface: current.configured_interface.clone(),
            dashboard_url: None,
            last_error: None,
        });

        info!(
            bind_addr = %handle.bound_addr,
            "Stopping embedded HTTP/WS server"
        );
        handle.shutdown_token.cancel();

        if let Err(err) = handle.accept_task.await {
            warn!(error = %err, "Embedded server accept task ended with join error");
        }

        self.update_status(ServerStatusSnapshot {
            status: ServerStatus::Stopped,
            status_code: ServerStatus::Stopped.as_str(),
            display_text: ServerStatus::Stopped.display_text(),
            bound_ip: None,
            bound_interface: None,
            configured_port: current.configured_port,
            configured_interface: current.configured_interface,
            dashboard_url: None,
            last_error: None,
        });

        info!("Embedded HTTP/WS server stopped and socket released");
    }

    fn update_status(&self, snapshot: ServerStatusSnapshot) -> ServerStatusSnapshot {
        if let Ok(mut guard) = self.status.write() {
            *guard = snapshot.clone();
        }
        snapshot
    }
}

async fn run_accept_loop(
    listener: TcpListener,
    router: axum::Router,
    limits: ServerLimits,
    shutdown_token: CancellationToken,
) {
    let semaphore = Arc::new(Semaphore::new(limits.max_concurrent_connections));
    let (drain_tx, mut drain_rx) = tokio::sync::mpsc::channel::<()>(1);

    loop {
        let accept_res = tokio::select! {
            _ = shutdown_token.cancelled() => {
                debug!("Accept loop cancelled; dropping TcpListener");
                break;
            }
            res = listener.accept() => res,
        };

        let (tcp_stream, peer_addr) = match accept_res {
            Ok(pair) => pair,
            Err(err) => {
                warn!(error = %err, "TCP accept error");
                continue;
            }
        };

        // Acquire concurrent connection permit before spawning connection task.
        let Ok(permit) = Arc::clone(&semaphore).try_acquire_owned() else {
            warn!(
                peer = %peer_addr,
                limit = limits.max_concurrent_connections,
                "Connection limit reached; dropping incoming TCP connection"
            );
            drop(tcp_stream);
            continue;
        };

        let _ = tcp_stream.set_nodelay(true);

        let svc = TowerToHyperService::new(router.clone());
        let conn_shutdown = shutdown_token.clone();
        let _conn_drain_guard = drain_tx.clone();

        tokio::spawn(async move {
            let _permit = permit;
            let _drain_guard = _conn_drain_guard;

            let io = TokioIo::new(tcp_stream);
            let conn = http1::Builder::new()
                .serve_connection(io, svc)
                .with_upgrades();
            tokio::pin!(conn);

            tokio::select! {
                res = &mut conn => {
                    if let Err(err) = res {
                        debug!(peer = %peer_addr, error = %err, "HTTP/1.1 connection closed with error");
                    }
                }
                _ = conn_shutdown.cancelled() => {
                    conn.as_mut().graceful_shutdown();
                    if let Err(err) = conn.await {
                        debug!(peer = %peer_addr, error = %err, "HTTP/1.1 connection closed during shutdown");
                    }
                }
            }
        });
    }

    // Drop the TcpListener and our sender copy so drain_rx resolves as soon as
    // all active connection tasks finish.
    drop(listener);
    drop(drain_tx);

    if tokio::time::timeout(SHUTDOWN_DRAIN_TIMEOUT, drain_rx.recv())
        .await
        .is_err()
    {
        warn!(
            timeout_secs = SHUTDOWN_DRAIN_TIMEOUT.as_secs(),
            "Timed out waiting for active connections to drain during shutdown"
        );
    }
}
