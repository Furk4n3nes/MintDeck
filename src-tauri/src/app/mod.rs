//! Application core coordination, state ownership, and startup lifecycle.

pub mod commands;
pub mod lifecycle;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

use serde::Serialize;

use crate::app::lifecycle::{LifecycleCoordinator, ShutdownReport, WindowCloseDecision};
use crate::database::Database;
use crate::error::{AppError, AppResult};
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

/// Phase 1 foundation health snapshot (database + configuration readiness).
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

/// Honest Phase 2 server status snapshot (embedded HTTPS/WSS server is Phase 3).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ServerStatusInfo {
    pub status: &'static str,
    pub display_text: &'static str,
    pub configured_port: u16,
    pub configured_interface: String,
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
    database: Database,
    settings: RwLock<AppSettings>,
    frontend_ready_emitted: AtomicBool,
    lifecycle: LifecycleCoordinator,
}

impl AppState {
    /// Initializes SQLite at the XDG Base Directory path and loads validated settings.
    pub fn initialize() -> AppResult<Self> {
        let database = Database::initialize_default()?;
        Self::from_database(database)
    }

    /// Initializes SQLite at an explicit path (used by automated tests).
    pub fn initialize_at(db_path: PathBuf) -> AppResult<Self> {
        let database = Database::initialize_at(db_path)?;
        Self::from_database(database)
    }

    fn from_database(database: Database) -> AppResult<Self> {
        let loaded_settings = settings::load_or_initialize(&database)?;

        let info = AppInfo {
            name: "MintDeck",
            version: env!("CARGO_PKG_VERSION"),
            phase: "Phase 2 – Application Lifecycle and System Tray",
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            desktop_environment: std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_else(|_| "unknown".to_string()),
            session_type: std::env::var("XDG_SESSION_TYPE")
                .unwrap_or_else(|_| "unknown".to_string()),
        };

        Ok(Self {
            info,
            database,
            settings: RwLock::new(loaded_settings),
            frontend_ready_emitted: AtomicBool::new(false),
            lifecycle: LifecycleCoordinator::new(),
        })
    }

    pub fn lifecycle(&self) -> &LifecycleCoordinator {
        &self.lifecycle
    }

    pub fn window_close_decision(&self) -> WindowCloseDecision {
        self.lifecycle.window_close_decision()
    }

    /// Executes the idempotent controlled shutdown sequence, running all
    /// registered service hooks first and finishing with a synchronized SQLite
    /// `PRAGMA wal_checkpoint(TRUNCATE)`.
    pub fn shutdown(&self) -> ShutdownReport {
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

    /// Returns honest embedded server status for Phase 2 (no fake running state).
    pub fn server_status(&self) -> AppResult<ServerStatusInfo> {
        let cfg = self.settings()?;
        Ok(ServerStatusInfo {
            status: "not_started",
            display_text: "Sunucu: Henüz başlatılmadı (Phase 3)",
            configured_port: cfg.server_port,
            configured_interface: cfg.network_interface,
        })
    }

    /// Atomically marks the frontend as ready and returns `(should_emit, payload)`.
    ///
    /// Guarantees idempotent behavior: only the first notification triggers an
    /// `app://ready` emission; subsequent notifications return `should_emit = false`.
    pub fn mark_frontend_ready(&self) -> (bool, AppReadyEvent) {
        let was_already_ready = self.frontend_ready_emitted.swap(true, Ordering::AcqRel);
        let payload = AppReadyEvent {
            version: self.info.version,
            schema_version: self.database.schema_version(),
        };
        (!was_already_ready, payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::{open_connection, DATABASE_FILE_NAME};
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
    fn app_state_exposes_valid_info_health_and_settings() {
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
        assert_eq!(health.database_schema_version, 1);
        assert!(health.settings_loaded);

        let cfg = state.settings().expect("settings");
        assert_eq!(cfg, AppSettings::default());

        let srv = state.server_status().expect("server status");
        assert_eq!(srv.status, "not_started");
        assert_eq!(srv.display_text, "Sunucu: Henüz başlatılmadı (Phase 3)");
        assert_eq!(srv.configured_port, 8765);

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
        assert_eq!(payload1.schema_version, 1);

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
