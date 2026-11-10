//! Local desktop Tauri IPC commands for Phase 1.
//!
//! All commands here are local-only desktop interfaces; remote LAN APIs are
//! never routed through Tauri IPC.

use tauri::{Emitter, State, WebviewWindow};
use tracing::{debug, error, info};

use crate::app::{AppInfo, AppState, FoundationHealth, FrontendReadyAck, ServerStatusInfo};
use crate::error::{AppError, IpcError};
use crate::settings::AppSettings;

/// Called by the desktop frontend after registering its event listeners.
///
/// Emits `app://ready` exactly once (idempotent on repeated calls).
#[tauri::command]
pub fn notify_frontend_ready(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<FrontendReadyAck, IpcError> {
    let (should_emit, payload) = state.mark_frontend_ready();

    if should_emit {
        window.emit("app://ready", &payload).map_err(|err| {
            error!(error = %err, "Failed to emit app://ready event");
            IpcError::from(AppError::Runtime(format!(
                "failed to emit app://ready event: {err}"
            )))
        })?;

        info!(
            version = payload.version,
            schema_version = payload.schema_version,
            "IPC notify_frontend_ready handled; emitted app://ready"
        );
    } else {
        debug!("IPC notify_frontend_ready called again; already ready (idempotent no-op)");
    }

    Ok(FrontendReadyAck {
        emitted: should_emit,
        already_ready: !should_emit,
        version: payload.version,
        schema_version: payload.schema_version,
    })
}

/// Returns application version and host environment metadata.
#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> Result<AppInfo, IpcError> {
    let info = state.info().clone();
    info!(
        name = info.name,
        version = info.version,
        os = info.os,
        arch = info.arch,
        desktop = %info.desktop_environment,
        session = %info.session_type,
        "IPC get_app_info succeeded"
    );
    Ok(info)
}

/// Returns the currently loaded non-secret application settings.
#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, IpcError> {
    let cfg = state.settings().map_err(|err| {
        error!(error = %err, "Failed to read application settings via IPC");
        IpcError::from(err)
    })?;

    info!(
        language = %cfg.application_language,
        theme = %cfg.application_theme,
        server_port = cfg.server_port,
        network_interface = %cfg.network_interface,
        monitoring_enabled = cfg.monitoring_enabled,
        "IPC get_settings succeeded"
    );
    Ok(cfg)
}

/// Returns verified SQLite PRAGMA, migration, and settings foundation status.
#[tauri::command]
pub fn get_foundation_health(state: State<'_, AppState>) -> Result<FoundationHealth, IpcError> {
    let health = state.foundation_health();
    info!(
        database_ready = health.database_ready,
        journal_mode = %health.database_journal_mode,
        foreign_keys = health.database_foreign_keys,
        synchronous = health.database_synchronous,
        busy_timeout_ms = health.database_busy_timeout_ms,
        schema_version = health.database_schema_version,
        settings_loaded = health.settings_loaded,
        "IPC get_foundation_health succeeded"
    );
    Ok(health)
}

/// Returns honest Phase 2 embedded server status (not started until Phase 3).
#[tauri::command]
pub fn get_server_status(state: State<'_, AppState>) -> Result<ServerStatusInfo, IpcError> {
    let status = state.server_status().map_err(|err| {
        error!(error = %err, "Failed to read server status via IPC");
        IpcError::from(err)
    })?;

    info!(
        status = status.status,
        configured_port = status.configured_port,
        configured_interface = %status.configured_interface,
        "IPC get_server_status succeeded"
    );
    Ok(status)
}
