//! Local desktop Tauri IPC commands (Phases 1–4).
//!
//! All commands here are local-only desktop Admin interfaces; remote LAN APIs
//! are never routed through Tauri IPC.

use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tracing::{debug, error, info};

use crate::actions::command::{list_installed_desktop_apps, InstalledAppInfo};
use crate::actions::{ActionExecuteOutcome, PendingConfirmationEntry};
use crate::app::{AppInfo, AppState, ConnectionQrInfo, FoundationHealth, FrontendReadyAck};
use crate::database::repositories::dashboards_repository::{
    clone_dashboard as repo_clone_dashboard, create_dashboard as repo_create_dashboard,
    delete_button as repo_delete_button, delete_dashboard as repo_delete_dashboard,
    delete_device_profile as repo_delete_device_profile, ensure_default_dashboard,
    ensure_device_profile_with_clone_map, find_action_by_id,
    list_dashboards as repo_list_dashboards, rename_dashboard as repo_rename_dashboard,
    resolve_dashboard_by_id_for_device, upsert_button_with_action, DashboardButtonView,
    DashboardSummary, ResolvedDashboard, SaveButtonInput,
};
use crate::devices::{PairedDeviceView, PendingPairingInfo};
use crate::error::{AppError, IpcError};
use crate::monitoring::{
    list_monitoring_history_sources as query_history_sources,
    query_monitoring_history as query_history, HistoryQueryResponse, HistorySeriesRequest,
    HistorySourcesResponse, MonitoringSnapshot,
};
use crate::security::auth::RemoteRole;
use crate::server::network::{self, NetworkInterfaceInfo};
use crate::server::{ActionResultBroadcast, ServerStatusSnapshot};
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

/// Returns the real-time embedded HTTP/WS server status snapshot.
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

/// Returns the local SVG QR code and dashboard URL when the server is `Running`.
#[tauri::command]
pub fn get_connection_qr(state: State<'_, AppState>) -> Result<ConnectionQrInfo, IpcError> {
    let qr_info = state.connection_qr().map_err(|err| {
        error!(error = %err, "Failed to generate connection QR code");
        IpcError::from(err)
    })?;
    info!(
        available = qr_info.available,
        status = qr_info.status_code,
        "IPC get_connection_qr succeeded"
    );
    Ok(qr_info)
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
/// and restarts the embedded HTTP/WS server cleanly on the new binding.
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

/// Lists currently pending RAM-only pairing requests for local desktop approval.
#[tauri::command]
pub fn list_pending_pairings(
    state: State<'_, AppState>,
) -> Result<Vec<PendingPairingInfo>, IpcError> {
    state.pairing().list_pending_pairings().map_err(|err| {
        error!(error = %err, "Failed to list pending pairing requests");
        IpcError::from(err)
    })
}

/// Approves a pending pairing request locally with an explicit `viewer` or `controller` role.
#[tauri::command]
pub fn approve_pairing(
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    role: String,
) -> Result<(), IpcError> {
    let parsed_role = RemoteRole::parse_strict(&role).map_err(IpcError::from)?;
    state
        .pairing()
        .approve_pairing(&request_id, parsed_role)
        .map_err(|err| {
            error!(error = %err, "Failed to approve pairing request");
            IpcError::from(err)
        })?;
    let _ = app.emit("pairing://updated", ());
    Ok(())
}

/// Rejects a pending pairing request locally.
#[tauri::command]
pub fn reject_pairing(
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
) -> Result<(), IpcError> {
    state.pairing().reject_pairing(&request_id).map_err(|err| {
        error!(error = %err, "Failed to reject pairing request");
        IpcError::from(err)
    })?;
    let _ = app.emit("pairing://updated", ());
    Ok(())
}

/// Lists all paired devices from SQLite along with their live connection status.
#[tauri::command]
pub fn list_paired_devices(state: State<'_, AppState>) -> Result<Vec<PairedDeviceView>, IpcError> {
    state.pairing().list_paired_devices().map_err(|err| {
        error!(error = %err, "Failed to list paired devices");
        IpcError::from(err)
    })
}

/// Returns the latest cached live system monitoring snapshot from the central collector.
#[tauri::command]
pub fn get_monitoring_snapshot(state: State<'_, AppState>) -> Result<MonitoringSnapshot, IpcError> {
    let snap = state.monitoring().latest_snapshot();
    Ok((*snap).clone())
}

/// Queries monitoring history for 1..=8 `(metric_key, source)` series across `[from_ms, to_ms]`.
#[tauri::command]
pub async fn get_monitoring_history(
    state: State<'_, AppState>,
    from_ms: i64,
    to_ms: i64,
    series: Vec<HistorySeriesRequest>,
) -> Result<HistoryQueryResponse, IpcError> {
    let db = state.database_arc();
    query_history(&db, from_ms, to_ms, series)
        .await
        .map_err(|err| {
            error!(error = %err, "IPC get_monitoring_history failed");
            IpcError::from(err)
        })
}

/// Lists distinct `(metric_key, source, unit)` series available within `[from_ms, to_ms]`.
#[tauri::command]
pub async fn list_monitoring_history_sources(
    state: State<'_, AppState>,
    from_ms: i64,
    to_ms: i64,
) -> Result<HistorySourcesResponse, IpcError> {
    let db = state.database_arc();
    query_history_sources(&db, from_ms, to_ms)
        .await
        .map_err(|err| {
            error!(error = %err, "IPC list_monitoring_history_sources failed");
            IpcError::from(err)
        })
}

/// Revokes a paired device and immediately terminates its active WebSocket sessions.
#[tauri::command]
pub fn revoke_device(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
) -> Result<bool, IpcError> {
    let revoked = state.pairing().revoke_device(&device_id).map_err(|err| {
        error!(error = %err, "Failed to revoke device");
        IpcError::from(err)
    })?;
    let _ = app.emit("pairing://updated", ());
    Ok(revoked)
}

/// Permanently deletes a paired device from the local database.
#[tauri::command]
pub fn delete_device(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
) -> Result<bool, IpcError> {
    let deleted = state.pairing().delete_device(&device_id).map_err(|err| {
        error!(error = %err, "Failed to delete device");
        IpcError::from(err)
    })?;
    let _ = app.emit("pairing://updated", ());
    Ok(deleted)
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Combined audit & action activity entry for local desktop inspection.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ActivityLogEntry {
    pub source: String,
    pub timestamp_ms: i64,
    pub device_name: String,
    pub event_or_action: String,
    pub status: String,
    pub details: String,
}

/// Switches the main window between square frameless onboarding mode (460x460, non-resizable)
/// and full desktop application mode (1160x760, resizable).
#[tauri::command]
pub fn set_onboarding_window_mode(window: WebviewWindow, onboarding: bool) -> Result<(), IpcError> {
    if onboarding {
        let _ = window.set_resizable(false);
        let _ = window.set_size(tauri::LogicalSize::new(460.0_f64, 460.0_f64));
        let _ = window.center();
    } else {
        let _ = window.set_resizable(true);
        let _ = window.set_size(tauri::LogicalSize::new(1160.0_f64, 760.0_f64));
        let _ = window.center();
    }
    Ok(())
}

/// Persists onboarding step 1 (`user_name`, `autostart`) and updates Linux XDG autostart entry.
#[tauri::command]
pub fn save_onboarding_step1(
    state: State<'_, AppState>,
    user_name: String,
    autostart: bool,
) -> Result<(), IpcError> {
    let db = state.database_arc();
    crate::settings::persist_onboarding_step1(&db, &user_name, autostart)
        .map_err(|e| IpcError::from(&e))?;

    if let Ok(home) = std::env::var("HOME") {
        let trimmed_home = home.trim();
        if !trimmed_home.is_empty() {
            let autostart_dir = std::path::PathBuf::from(trimmed_home).join(".config/autostart");
            let desktop_file = autostart_dir.join("mintdeck.desktop");
            if autostart {
                let exe = std::env::current_exe()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "mintdeck".to_string());
                let _ = std::fs::create_dir_all(&autostart_dir);
                let content = format!(
                    "[Desktop Entry]\nType=Application\nName=MintDeck\nExec=\"{exe}\"\nX-GNOME-Autostart-enabled=true\n"
                );
                let _ = std::fs::write(&desktop_file, content);
            } else if desktop_file.exists() {
                let _ = std::fs::remove_file(&desktop_file);
            }
        }
    }
    Ok(())
}

/// Marks onboarding as completed in SQLite settings.
#[tauri::command]
pub fn complete_onboarding(state: State<'_, AppState>) -> Result<(), IpcError> {
    let db = state.database_arc();
    crate::settings::persist_onboarding_completed(&db).map_err(|e| IpcError::from(&e))
}

/// Closes the application window cleanly.
#[tauri::command]
pub fn close_app_window(window: WebviewWindow) -> Result<(), IpcError> {
    window
        .close()
        .map_err(|e| IpcError::from(&AppError::Runtime(format!("failed to close window: {e}"))))
}

/// Minimizes the application window.
#[tauri::command]
pub fn minimize_app_window(window: WebviewWindow) -> Result<(), IpcError> {
    window.minimize().map_err(|e| {
        IpcError::from(&AppError::Runtime(format!(
            "failed to minimize window: {e}"
        )))
    })
}

/// Lists the most recent audit and action execution logs (local Admin only).
#[tauri::command]
pub fn list_recent_audit_logs(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<ActivityLogEntry>, IpcError> {
    let max_rows = limit.unwrap_or(50).clamp(1, 200) as i64;
    let db = state.database_arc();
    db.with_connection(|c| {
        let mut stmt = c
            .prepare(
                "SELECT source, ts, dev_name, ev, st, det FROM (
                    SELECT 'action' AS source,
                           al.executed_at AS ts,
                           COALESCE(d.device_name, al.device_id) AS dev_name,
                           al.action_type AS ev,
                           al.execution_status AS st,
                           COALESCE(al.failure_reason, '') AS det
                    FROM action_logs al
                    LEFT JOIN devices d ON d.id = al.device_id
                    UNION ALL
                    SELECT 'audit' AS source,
                           au.created_at AS ts,
                           COALESCE(d.device_name, au.actor_id, au.actor_type) AS dev_name,
                           au.event_type AS ev,
                           CASE
                               WHEN au.event_type LIKE '%forbidden%' OR au.event_type LIKE '%rejected%' OR au.event_type LIKE '%failed%' THEN 'denied'
                               WHEN au.event_type LIKE '%cancelled%' THEN 'cancelled'
                               WHEN au.event_type LIKE '%timeout%' THEN 'timeout'
                               ELSE 'info'
                           END AS st,
                           au.details AS det
                    FROM audit_logs au
                    LEFT JOIN devices d ON d.id = au.actor_id
                )
                ORDER BY ts DESC
                LIMIT ?1",
            )
            .map_err(|e| AppError::Database(format!("failed to prepare activity log query: {e}")))?;
        let rows = stmt
            .query_map(rusqlite::params![max_rows], |r| {
                Ok(ActivityLogEntry {
                    source: r.get(0)?,
                    timestamp_ms: r.get(1)?,
                    device_name: r.get(2)?,
                    event_or_action: r.get(3)?,
                    status: r.get(4)?,
                    details: r.get(5)?,
                })
            })
            .map_err(|e| AppError::Database(format!("failed to query activity logs: {e}")))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| AppError::Database(format!("bad activity log row: {e}")))?);
        }
        Ok(out)
    })
    .map_err(|e| IpcError::from(&e))
}

/// Lists installed Linux desktop applications from `.desktop` entries (local Admin only).
#[tauri::command]
pub fn list_installed_apps() -> Result<Vec<InstalledAppInfo>, IpcError> {
    Ok(list_installed_desktop_apps())
}

/// Lists all non-deleted dashboards (local Admin only).
#[tauri::command]
pub fn list_dashboards(state: State<'_, AppState>) -> Result<Vec<DashboardSummary>, IpcError> {
    let db = state.database_arc();
    db.with_connection(|c| {
        ensure_default_dashboard(c, now_unix_ms())?;
        repo_list_dashboards(c)
    })
    .map_err(|e| IpcError::from(&e))
}

/// Creates a new dashboard with a `shared` profile (local Admin only).
#[tauri::command]
pub fn create_dashboard(
    state: State<'_, AppState>,
    name: String,
    description: Option<String>,
    is_default: bool,
) -> Result<DashboardSummary, IpcError> {
    let db = state.database_arc();
    let res = db
        .with_connection(|c| {
            repo_create_dashboard(c, &name, description.as_deref(), is_default, now_unix_ms())
        })
        .map_err(|e| IpcError::from(&e))?;
    state.server().broadcast_dashboard_updated(None);
    Ok(res)
}

/// Renames an existing dashboard (local Admin only).
#[tauri::command]
pub fn rename_dashboard(
    state: State<'_, AppState>,
    dashboard_id: String,
    new_name: String,
) -> Result<bool, IpcError> {
    let db = state.database_arc();
    let res = db
        .with_connection(|c| repo_rename_dashboard(c, &dashboard_id, &new_name, now_unix_ms()))
        .map_err(|e| IpcError::from(&e))?;
    state
        .server()
        .broadcast_dashboard_updated(Some(dashboard_id));
    Ok(res)
}

/// Clones a dashboard and all its profiles, buttons, and action configs (local Admin only).
#[tauri::command]
pub fn clone_dashboard(
    state: State<'_, AppState>,
    source_dashboard_id: String,
    new_name: String,
) -> Result<DashboardSummary, IpcError> {
    let db = state.database_arc();
    let res = db
        .with_connection(|c| {
            repo_clone_dashboard(c, &source_dashboard_id, &new_name, now_unix_ms())
        })
        .map_err(|e| IpcError::from(&e))?;
    state.server().broadcast_dashboard_updated(None);
    Ok(res)
}

/// Soft-deletes a dashboard (local Admin only).
#[tauri::command]
pub fn delete_dashboard(
    state: State<'_, AppState>,
    dashboard_id: String,
) -> Result<bool, IpcError> {
    let db = state.database_arc();
    let res = db
        .with_connection(|c| repo_delete_dashboard(c, &dashboard_id, now_unix_ms()))
        .map_err(|e| IpcError::from(&e))?;
    state.server().broadcast_dashboard_updated(None);
    Ok(res)
}

/// Resolves a dashboard layout for editing (shared or device-specific override).
#[tauri::command]
pub fn get_dashboard_layout(
    state: State<'_, AppState>,
    dashboard_id: String,
    device_id: Option<String>,
) -> Result<ResolvedDashboard, IpcError> {
    let db = state.database_arc();
    db.with_connection(|c| {
        resolve_dashboard_by_id_for_device(c, &dashboard_id, device_id.as_deref())?
            .ok_or_else(|| AppError::Validation("dashboard not found".to_string()))
    })
    .map_err(|e| IpcError::from(&e))
}

/// Creates or updates a button + action config on a dashboard (shared or device profile).
#[tauri::command]
pub fn save_dashboard_button(
    state: State<'_, AppState>,
    dashboard_id: String,
    device_id: Option<String>,
    mut button: SaveButtonInput,
) -> Result<DashboardButtonView, IpcError> {
    let db = state.database_arc();
    let now_ms = now_unix_ms();
    let res = db
        .with_connection(|c| {
            let profile_id = if let Some(dev) = device_id.as_deref() {
                let (pid, id_map) =
                    ensure_device_profile_with_clone_map(c, &dashboard_id, dev, now_ms)?;
                if let Some(ref old_id) = button.id {
                    if let Some(mapped_id) = id_map.get(old_id) {
                        button.id = Some(mapped_id.clone());
                    }
                }
                pid
            } else {
                resolve_dashboard_by_id_for_device(c, &dashboard_id, None)?
                    .ok_or_else(|| AppError::Validation("dashboard not found".to_string()))?
                    .profile_id
            };
            upsert_button_with_action(c, &profile_id, &button, now_ms)
        })
        .map_err(|e| IpcError::from(&e))?;
    state
        .server()
        .broadcast_dashboard_updated(Some(dashboard_id));
    Ok(res)
}

/// Deletes a dashboard button and its cascaded action config (local Admin only).
#[tauri::command]
pub fn delete_dashboard_button(
    state: State<'_, AppState>,
    button_id: String,
    dashboard_id: Option<String>,
    device_id: Option<String>,
) -> Result<bool, IpcError> {
    let db = state.database_arc();
    let now_ms = now_unix_ms();
    let dash_for_broadcast = dashboard_id.clone();
    let res = db
        .with_connection(|c| {
            let target_btn_id =
                if let (Some(did), Some(dev)) = (dashboard_id.as_deref(), device_id.as_deref()) {
                    let (_, id_map) = ensure_device_profile_with_clone_map(c, did, dev, now_ms)?;
                    id_map
                        .get(&button_id)
                        .cloned()
                        .unwrap_or_else(|| button_id.clone())
                } else {
                    button_id.clone()
                };
            repo_delete_button(c, &target_btn_id)
        })
        .map_err(|e| IpcError::from(&e))?;
    state
        .server()
        .broadcast_dashboard_updated(dash_for_broadcast);
    Ok(res)
}

/// Deletes a device-specific profile override so the device falls back to `shared`.
#[tauri::command]
pub fn reset_device_dashboard_profile(
    state: State<'_, AppState>,
    dashboard_id: String,
    device_id: String,
) -> Result<bool, IpcError> {
    let db = state.database_arc();
    let res = db
        .with_connection(|c| repo_delete_device_profile(c, &dashboard_id, &device_id))
        .map_err(|e| IpcError::from(&e))?;
    state
        .server()
        .broadcast_dashboard_updated(Some(dashboard_id));
    Ok(res)
}

/// Lists all in-memory pending dangerous-action confirmations for local desktop approval.
#[tauri::command]
pub fn list_pending_confirmations(
    state: State<'_, AppState>,
) -> Result<Vec<PendingConfirmationEntry>, IpcError> {
    Ok(state.pending_confirmations().list_pending())
}

/// Approves a pending dangerous action locally, executes it via `ActionEngine`,
/// and notifies the originating device's active WS session.
#[tauri::command]
pub async fn approve_pending_action(
    app: AppHandle,
    state: State<'_, AppState>,
    execution_id: String,
) -> Result<ActionExecuteOutcome, IpcError> {
    let pending = state
        .pending_confirmations()
        .list_pending()
        .into_iter()
        .find(|p| p.execution_id == execution_id)
        .ok_or_else(|| IpcError {
            code: "NOT_FOUND",
            message: "Pending confirmation not found".to_string(),
        })?;

    let action_id = pending.action_id.clone().ok_or_else(|| IpcError {
        code: "VALIDATION_ERROR",
        message: "Pending confirmation missing action_id".to_string(),
    })?;

    let db = state.database_arc();
    let engine = state.action_engine();
    let server = state.server();
    let eid = execution_id.clone();
    let origin_dev = pending.origin_device_id.clone();

    let res = tokio::task::spawn_blocking(move || {
        let action = db
            .with_connection(|c| find_action_by_id(c, &action_id))?
            .ok_or_else(|| AppError::Validation("action_id not found".to_string()))?;
        engine.approve_and_execute(&eid, &action, now_unix_ms())
    })
    .await
    .map_err(|_| IpcError {
        code: "RUNTIME_ERROR",
        message: "Action approval task panicked".to_string(),
    })?;

    match res {
        Ok(outcome) => {
            if let ActionExecuteOutcome::Executed {
                ref execution_id,
                ref result_json,
                ..
            } = outcome
            {
                server.notify_action_result(ActionResultBroadcast {
                    target_device_id: origin_dev,
                    execution_id: execution_id.clone(),
                    status: "success".to_string(),
                    result_json: Some(result_json.clone()),
                    failure_reason: None,
                });
            }
            let _ = app.emit("action://confirmation-required", ());
            Ok(outcome)
        }
        Err(err) => {
            server.notify_action_result(ActionResultBroadcast {
                target_device_id: origin_dev,
                execution_id,
                status: "failed".to_string(),
                result_json: None,
                failure_reason: Some(err.to_string()),
            });
            let _ = app.emit("action://confirmation-required", ());
            Err(IpcError::from(&err))
        }
    }
}

/// Rejects a pending dangerous action locally and notifies the originating WS session.
#[tauri::command]
pub fn reject_pending_action(
    app: AppHandle,
    state: State<'_, AppState>,
    execution_id: String,
) -> Result<(), IpcError> {
    let origin_dev = state
        .pending_confirmations()
        .list_pending()
        .into_iter()
        .find(|p| p.execution_id == execution_id)
        .map(|p| p.origin_device_id);

    state
        .pending_confirmations()
        .local_reject(&execution_id, now_unix_ms())
        .map_err(|e| IpcError {
            code: "VALIDATION_ERROR",
            message: format!("Failed to reject pending action: {e:?}"),
        })?;

    if let Some(dev_id) = origin_dev {
        state.server().notify_action_result(ActionResultBroadcast {
            target_device_id: dev_id,
            execution_id,
            status: "rejected".to_string(),
            result_json: None,
            failure_reason: Some("rejected locally by desktop user".to_string()),
        });
    }
    let _ = app.emit("action://confirmation-required", ());
    Ok(())
}
