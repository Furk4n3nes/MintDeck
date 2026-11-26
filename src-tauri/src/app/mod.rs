//! Application core coordination, state ownership, and startup/shutdown lifecycle.

pub mod commands;
pub mod lifecycle;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde::Serialize;
use tauri::{AppHandle, Manager};
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use crate::actions::{ActionEngine, PendingConfirmationRegistry, SystemActionExecutor};
use crate::app::lifecycle::{LifecycleCoordinator, ShutdownReport, WindowCloseDecision};
use crate::database::Database;
use crate::devices::DevicePairingService;
use crate::error::{AppError, AppResult};
use crate::monitoring::{MonitoringHistoryService, MonitoringService};
use crate::security::auth::{pepper_path_for_db, HostPepper};
use crate::security::qr;
use crate::server::{ServerLimits, ServerManager, ServerStatus, ServerStatusSnapshot};
use crate::settings::{self, AppSettings};

/// Static and runtime environment metadata exposed to the local desktop frontend.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub phase: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub desktop_environment: String,
    pub session_type: String,
}

/// Foundation health snapshot (database + configuration readiness).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FoundationHealth {
    pub database_ready: bool,
    pub database_journal_mode: String,
    pub database_foreign_keys: bool,
    pub database_synchronous: i64,
    pub database_busy_timeout_ms: i64,
    pub database_schema_version: u32,
    pub settings_loaded: bool,
}

/// Local QR code + dashboard URL payload for the desktop connection screen.
///
/// `qr_svg` and `dashboard_url` are `Some(...)` **only** when the server is
/// actively `Running`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ConnectionQrInfo {
    pub available: bool,
    pub status_code: &'static str,
    pub dashboard_url: Option<String>,
    pub qr_svg: Option<String>,
    pub message: Option<String>,
}

/// Event payload emitted on `app://ready` after the frontend registers its listeners.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppReadyEvent {
    pub version: &'static str,
    pub schema_version: u32,
}

/// Response returned by `notify_frontend_ready`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FrontendReadyAck {
    pub emitted: bool,
    pub already_ready: bool,
    pub version: &'static str,
    pub schema_version: u32,
}

/// Central shared application state managed by Tauri.
pub struct AppState {
    info: AppInfo,
    database: Arc<Database>,
    settings: RwLock<AppSettings>,
    frontend_ready_emitted: AtomicBool,
    lifecycle: Arc<LifecycleCoordinator>,
    pairing: Arc<DevicePairingService>,
    monitoring: Arc<MonitoringService>,
    monitoring_history: Arc<MonitoringHistoryService>,
    pending_confirmations: Arc<PendingConfirmationRegistry>,
    action_engine: Arc<ActionEngine>,
    server: Arc<ServerManager>,
    background_shutdown: CancellationToken,
}

impl AppState {
    /// Initializes SQLite at the XDG Base Directory path, loads validated
    /// settings, host pepper, pairing service, and embedded HTTP/WS server.
    pub fn initialize() -> AppResult<Self> {
        let database = Database::initialize_default()?;
        let pepper = HostPepper::load_or_create_default()?;
        Self::from_database(database, pepper)
    }

    /// Initializes SQLite at an explicit path with a sibling pepper file (for tests).
    pub fn initialize_at(db_path: PathBuf) -> AppResult<Self> {
        let pepper_path = pepper_path_for_db(&db_path);
        let database = Database::initialize_at(db_path)?;
        let pepper = HostPepper::load_or_create_at(&pepper_path)?;
        Self::from_database(database, pepper)
    }

    fn from_database(database: Database, pepper: HostPepper) -> AppResult<Self> {
        let loaded_settings = settings::load_or_initialize(&database)?;
        let database = Arc::new(database);
        let pairing = Arc::new(DevicePairingService::new(Arc::clone(&database), pepper)?);
        let monitoring = Arc::new(MonitoringService::new());
        let monitoring_history = Arc::new(MonitoringHistoryService::new(Arc::clone(&database)));
        let pending_confirmations =
            Arc::new(PendingConfirmationRegistry::new(Arc::clone(&database)));
        let action_engine = Arc::new(ActionEngine::new(
            Arc::clone(&database),
            Arc::clone(&pending_confirmations),
            Arc::new(SystemActionExecutor),
        ));

        let info = AppInfo {
            name: "MintDeck",
            version: env!("CARGO_PKG_VERSION"),
            phase: "Phase 5 – Live System Monitoring Engine",
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            desktop_environment: std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_else(|_| "unknown".to_string()),
            session_type: std::env::var("XDG_SESSION_TYPE")
                .unwrap_or_else(|_| "unknown".to_string()),
        };

        let server = Arc::new(ServerManager::with_action_engine(
            loaded_settings.server_port,
            loaded_settings.network_interface.clone(),
            ServerLimits::default(),
            Some(Arc::clone(&pairing)),
            Some(Arc::clone(&monitoring)),
            Some(Arc::clone(&database)),
            Some(Arc::clone(&action_engine)),
        ));

        Ok(Self {
            info,
            database,
            settings: RwLock::new(loaded_settings),
            frontend_ready_emitted: AtomicBool::new(false),
            lifecycle: Arc::new(LifecycleCoordinator::new()),
            pairing,
            monitoring,
            monitoring_history,
            pending_confirmations,
            action_engine,
            server,
            background_shutdown: CancellationToken::new(),
        })
    }

    pub fn lifecycle(&self) -> &LifecycleCoordinator {
        &self.lifecycle
    }

    pub fn lifecycle_arc(&self) -> Arc<LifecycleCoordinator> {
        Arc::clone(&self.lifecycle)
    }

    pub fn database_arc(&self) -> Arc<Database> {
        Arc::clone(&self.database)
    }

    pub fn pairing(&self) -> Arc<DevicePairingService> {
        Arc::clone(&self.pairing)
    }

    pub fn monitoring(&self) -> Arc<MonitoringService> {
        Arc::clone(&self.monitoring)
    }

    pub fn monitoring_history(&self) -> Arc<MonitoringHistoryService> {
        Arc::clone(&self.monitoring_history)
    }

    pub fn pending_confirmations(&self) -> Arc<PendingConfirmationRegistry> {
        Arc::clone(&self.pending_confirmations)
    }

    pub fn action_engine(&self) -> Arc<ActionEngine> {
        Arc::clone(&self.action_engine)
    }

    pub fn server(&self) -> Arc<ServerManager> {
        Arc::clone(&self.server)
    }

    pub fn background_shutdown(&self) -> CancellationToken {
        self.background_shutdown.clone()
    }

    pub fn window_close_decision(&self) -> WindowCloseDecision {
        self.lifecycle.window_close_decision()
    }

    /// Synchronous fallback shutdown sequence (used by tests and `RunEvent::Exit`
    /// if the non-blocking async shutdown did not already finish).
    pub fn shutdown(&self) -> ShutdownReport {
        self.background_shutdown.cancel();
        let _ = self.pairing.invalidate_pending_on_shutdown();
        self.lifecycle
            .execute_shutdown(|| self.database.checkpoint_wal().map(|_| ()))
    }

    pub fn info(&self) -> &AppInfo {
        &self.info
    }

    pub fn settings(&self) -> AppResult<AppSettings> {
        let guard = self
            .settings
            .read()
            .map_err(|_| AppError::Runtime("settings lock was poisoned".to_string()))?;
        Ok(guard.clone())
    }

    /// Persists a newly selected `network_interface` to SQLite and updates the
    /// in-memory settings snapshot.
    pub fn update_network_interface(&self, interface_name: &str) -> AppResult<AppSettings> {
        let validated = settings::persist_network_interface(&self.database, interface_name)?;
        let mut guard = self
            .settings
            .write()
            .map_err(|_| AppError::Runtime("settings lock was poisoned".to_string()))?;
        guard.network_interface = validated;
        Ok(guard.clone())
    }

    pub fn foundation_health(&self) -> FoundationHealth {
        let pragmas = self.database.pragma_status();
        FoundationHealth {
            database_ready: true,
            database_journal_mode: pragmas.journal_mode.clone(),
            database_foreign_keys: pragmas.foreign_keys,
            database_synchronous: pragmas.synchronous,
            database_busy_timeout_ms: pragmas.busy_timeout_ms,
            database_schema_version: self.database.schema_version(),
            settings_loaded: self.settings.read().is_ok(),
        }
    }

    /// Returns the real-time embedded HTTP/WS server status snapshot.
    pub fn server_status(&self) -> ServerStatusSnapshot {
        self.server.status_snapshot()
    }

    /// Generates a local SVG QR code for the active dashboard URL **only** when
    /// the embedded server is actively `Running`.
    pub fn connection_qr(&self) -> AppResult<ConnectionQrInfo> {
        let snap = self.server.status_snapshot();
        if snap.status != ServerStatus::Running {
            return Ok(ConnectionQrInfo {
                available: false,
                status_code: snap.status_code,
                dashboard_url: None,
                qr_svg: None,
                message: snap
                    .last_error
                    .or_else(|| Some("Server is not running; QR code unavailable.".to_string())),
            });
        }

        let Some(url) = snap.dashboard_url else {
            return Ok(ConnectionQrInfo {
                available: false,
                status_code: snap.status_code,
                dashboard_url: None,
                qr_svg: None,
                message: Some("Dashboard URL is not available.".to_string()),
            });
        };

        let svg = qr::generate_dashboard_qr_svg(&url)?;
        Ok(ConnectionQrInfo {
            available: true,
            status_code: snap.status_code,
            dashboard_url: Some(url),
            qr_svg: Some(svg),
            message: None,
        })
    }

    /// Atomically marks the frontend as ready and returns `(should_emit, payload)`.
    pub fn mark_frontend_ready(&self) -> (bool, AppReadyEvent) {
        let was_already_ready = self.frontend_ready_emitted.swap(true, Ordering::AcqRel);
        let payload = AppReadyEvent {
            version: self.info.version,
            schema_version: self.database.schema_version(),
        };
        (!was_already_ready, payload)
    }
}

/// Initiates the non-blocking, idempotent asynchronous shutdown sequence.
pub fn request_async_shutdown(app_handle: AppHandle, reason: &'static str) {
    let state = app_handle.state::<AppState>();
    if !state.lifecycle().try_begin_shutdown() {
        info!(
            reason,
            "Shutdown already in progress; ignoring duplicate trigger"
        );
        return;
    }

    info!(reason, "Beginning non-blocking async controlled shutdown");
    state.background_shutdown().cancel();

    let server = state.server();
    let pairing = state.pairing();
    let monitoring = state.monitoring();
    let monitoring_history = state.monitoring_history();
    let pending_confirmations = state.pending_confirmations();
    let lifecycle = state.lifecycle_arc();
    let database = state.database_arc();

    tauri::async_runtime::spawn(async move {
        // 0. Cancel all in-memory pending dangerous-action confirmations immediately
        //    and persist terminal `cancelled` + `audit_logs` records.
        let confirm_cancel = Arc::clone(&pending_confirmations);
        let _ = tokio::task::spawn_blocking(move || confirm_cancel.cancel_all_on_shutdown()).await;

        // 1. Stop central monitoring collector first so no new ticks are produced.
        monitoring.wait_stopped().await;

        // 2. Cancel MonitoringHistoryService, flush active 10s bucket, and await task exit.
        monitoring_history.shutdown_and_wait().await;

        // 3. Stop embedded HTTP/WS server, close WebSockets, and release port.
        server.stop().await;

        // 4. Invalidate any in-memory pending pairing requests and run SQLite WAL
        //    checkpoint off the async runtime.
        let ckpt_res = tokio::task::spawn_blocking(move || {
            let _ = pairing.invalidate_pending_on_shutdown();
            lifecycle.complete_shutdown(|| database.checkpoint_wal().map(|_| ()))
        })
        .await;

        if let Err(err) = ckpt_res {
            error!(error = %err, "Blocking shutdown finalization task panicked");
        }

        // 3. Lifecycle is now Terminated; allow Tauri event loop to exit cleanly.
        app_handle.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::{open_connection, DATABASE_FILE_NAME};
    use crate::database::migrations::CURRENT_SCHEMA_VERSION;
    use crate::error::IpcError;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-app-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn app_state_exposes_valid_info_health_settings_and_unavailable_qr_when_stopped() {
        let dir = unique_temp_dir("state");
        let state = AppState::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init state");

        let info = state.info();
        assert_eq!(info.name, "MintDeck");
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(info.os, std::env::consts::OS);

        let health = state.foundation_health();
        assert!(health.database_ready);
        assert_eq!(health.database_journal_mode, "wal");
        assert!(health.database_foreign_keys);
        assert_eq!(health.database_synchronous, 2);
        assert_eq!(health.database_busy_timeout_ms, 5000);
        assert_eq!(health.database_schema_version, CURRENT_SCHEMA_VERSION);
        assert!(health.settings_loaded);

        let cfg = state.settings().expect("settings");
        assert_eq!(cfg, AppSettings::default());

        let srv = state.server_status();
        assert_eq!(srv.status, ServerStatus::Stopped);
        assert_eq!(srv.configured_port, 8765);

        let qr = state.connection_qr().expect("qr info");
        assert!(!qr.available);
        assert!(qr.qr_svg.is_none());
        assert!(qr.dashboard_url.is_none());

        drop(state);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mark_frontend_ready_is_idempotent() {
        let dir = unique_temp_dir("ready");
        let state = AppState::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init state");

        let (first_emit, payload1) = state.mark_frontend_ready();
        assert!(first_emit);
        assert_eq!(payload1.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(payload1.schema_version, CURRENT_SCHEMA_VERSION);

        let (second_emit, payload2) = state.mark_frontend_ready();
        assert!(!second_emit);
        assert_eq!(payload2, payload1);

        drop(state);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn initialize_at_maps_unsupported_schema_error_safely() {
        let dir = unique_temp_dir("bad-schema");
        let db_path = dir.join(DATABASE_FILE_NAME);
        {
            let (conn, _) = open_connection(&db_path).expect("open");
            conn.pragma_update(None, "user_version", 999u32)
                .expect("set version");
        }

        let err = match AppState::initialize_at(db_path) {
            Ok(_) => panic!("expected migration error for unsupported schema version"),
            Err(err) => err,
        };
        let ipc: IpcError = err.into();
        assert_eq!(ipc.code, "MIGRATION_ERROR");

        let _ = fs::remove_dir_all(&dir);
    }
}
