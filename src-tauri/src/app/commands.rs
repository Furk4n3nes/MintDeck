//! Local desktop Tauri IPC commands (Phases 1–3).
//!
//! All commands here are local-only desktop interfaces; remote LAN APIs are
//! never routed through Tauri IPC.

use serde::Serialize;
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tokio::sync::oneshot;
use tracing::{debug, error, info};

use crate::app::{AppInfo, AppState, FoundationHealth, FrontendReadyAck};
use crate::error::{AppError, IpcError};
use crate::security::pki::{self, CaCertificateInfo};
use crate::server::network::{self, NetworkInterfaceInfo};
use crate::server::ServerStatusSnapshot;
use crate::settings::AppSettings;

/// Result returned by `export_ca_certificate`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CaExportResult {
    pub exported: bool,
    pub path: Option<String>,
}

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

/// Returns the real-time embedded HTTPS/WSS server status snapshot.
#[tauri::command]
pub fn get_server_status(state: State<'_, AppState>) -> Result<ServerStatusSnapshot, IpcError> {
    let status = state.server_status();
    info!(
        status = status.status_code,
        bound_ip = ?status.bound_ip,
        configured_port = status.configured_port,
        configured_interface = %status.configured_interface,
        "IPC get_server_status succeeded"
    );
    Ok(status)
}

/// Lists eligible IPv4 LAN network interfaces discovered on the local host.
#[tauri::command]
pub fn list_network_interfaces() -> Result<Vec<NetworkInterfaceInfo>, IpcError> {
    let interfaces = network::discover_ipv4_interfaces().map_err(|err| {
        error!(error = %err, "Failed to discover IPv4 network interfaces");
        IpcError::from(err)
    })?;

    info!(
        count = interfaces.len(),
        "IPC list_network_interfaces succeeded"
    );
    Ok(interfaces)
}

/// Persists the selected IPv4 interface (`"auto"` or an explicit interface name)
/// and restarts the embedded HTTPS/WSS server cleanly on the new binding.
#[tauri::command]
pub async fn select_network_interface(
    app: AppHandle,
    state: State<'_, AppState>,
    interface_name: String,
) -> Result<ServerStatusSnapshot, IpcError> {
    let updated_cfg = state
        .update_network_interface(&interface_name)
        .map_err(|err| {
            error!(error = %err, "Failed to persist selected network interface");
            IpcError::from(err)
        })?;

    let server = state.server();
    let snapshot = server
        .start_with_discovery(updated_cfg.server_port, &updated_cfg.network_interface)
        .await;

    let _ = app.emit("server://status-changed", &snapshot);

    info!(
        configured_interface = %updated_cfg.network_interface,
        status = snapshot.status_code,
        bound_ip = ?snapshot.bound_ip,
        "IPC select_network_interface completed"
    );
    Ok(snapshot)
}

/// Returns public metadata (SHA-256 fingerprint, validity dates) for the Local Root CA.
#[tauri::command]
pub fn get_ca_certificate_info(state: State<'_, AppState>) -> Result<CaCertificateInfo, IpcError> {
    let info = state.ca_certificate_info().map_err(|err| {
        error!(error = %err, "Failed to read Local Root CA info");
        IpcError::from(err)
    })?;

    info!(
        sha256_fingerprint = %info.sha256_fingerprint,
        "IPC get_ca_certificate_info succeeded"
    );
    Ok(info)
}

/// Opens a native desktop save dialog via `tauri-plugin-dialog` and exports
/// **only** the public Local Root CA certificate (`ca.crt`).
///
/// The CA private key (`ca.key`) is never exported.
#[tauri::command]
pub async fn export_ca_certificate(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CaExportResult, IpcError> {
    let (tx, rx) = oneshot::channel::<Option<FilePath>>();

    app.dialog()
        .file()
        .set_title("Export MintDeck Local Root CA Certificate")
        .set_file_name("mintdeck-ca.crt")
        .add_filter("X.509 Certificate", &["crt", "pem"])
        .save_file(move |picked| {
            let _ = tx.send(picked);
        });

    let picked = rx.await.map_err(|_| {
        IpcError::from(AppError::Runtime(
            "save dialog channel closed unexpectedly".to_string(),
        ))
    })?;

    let Some(file_path) = picked else {
        info!("User cancelled Local Root CA export dialog");
        return Ok(CaExportResult {
            exported: false,
            path: None,
        });
    };

    let dest_path = file_path.into_path().map_err(|err| {
        IpcError::from(AppError::Filesystem(format!(
            "selected export target is not a local filesystem path: {err}"
        )))
    })?;

    let certs_dir = state.server().certs_dir().clone();
    let dest_clone = dest_path.clone();

    tokio::task::spawn_blocking(move || pki::export_public_ca_cert(&certs_dir, &dest_clone))
        .await
        .map_err(|err| {
            IpcError::from(AppError::Runtime(format!(
                "CA export worker task failed: {err}"
            )))
        })?
        .map_err(|err| {
            error!(error = %err, "Failed to export public Local Root CA certificate");
            IpcError::from(err)
        })?;

    let dest_str = dest_path.display().to_string();
    info!(destination = %dest_str, "IPC export_ca_certificate succeeded");

    Ok(CaExportResult {
        exported: true,
        path: Some(dest_str),
    })
}
