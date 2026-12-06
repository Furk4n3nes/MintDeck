//! MintDeck Rust application core library.
//!
//! Modular monolith layout aligned with `docs/ARCHITECTURE.md` and
//! `docs/DEVELOPMENT_ROADMAP.md` Phase 3.

pub mod actions;
pub mod app;
pub mod backup;
pub mod dashboard;
pub mod database;
pub mod devices;
pub mod error;
pub mod logging;
pub mod monitoring;
pub mod security;
pub mod server;
pub mod settings;
pub mod tray;

use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tracing::{error, info, warn};

use crate::app::lifecycle::WindowCloseDecision;
use crate::app::AppState;
use crate::error::{AppError, AppResult};
use crate::server::{network, ServerStatus};

/// Interval for lightweight IPv4 interface change / loss detection.
const INTERFACE_WATCH_INTERVAL: Duration = Duration::from_secs(5);

/// Initializes logging, SQLite, settings, embedded HTTP/WS server, system tray,
/// Unix signal handlers, and runs the Tauri v2 desktop event loop.
pub fn run() -> AppResult<()> {
    logging::init_logging()?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        "Starting MintDeck (Phase 3 – Embedded HTTP/WS LAN Server and Network Foundation)"
    );

    let app_state = AppState::initialize()?;

    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            tray::init_tray(app).map_err(|err| {
                error!(error = %err, "System tray initialization failed");
                Box::new(err) as Box<dyn std::error::Error>
            })?;

            let handle = app.handle().clone();
            let state = app.state::<AppState>();

            // Notify desktop UI whenever remote pairing or WS session state changes.
            let emit_handle = handle.clone();
            state
                .server()
                .set_pairing_change_callback(std::sync::Arc::new(move || {
                    let _ = emit_handle.emit("pairing://updated", ());
                }));

            // Notify desktop UI whenever a remote dangerous action awaits local confirmation.
            let confirm_handle = handle.clone();
            state
                .server()
                .set_confirmation_required_callback(std::sync::Arc::new(move || {
                    let _ = confirm_handle.emit("action://confirmation-required", ());
                }));

            spawn_server_startup(handle.clone());
            spawn_monitoring_startup(handle.clone());
            spawn_unix_signal_watcher(handle.clone());
            spawn_interface_watcher(handle);

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                match state.window_close_decision() {
                    WindowCloseDecision::HideToTray => {
                        api.prevent_close();
                        if let Err(err) = window.hide() {
                            error!(error = %err, "Failed to hide main window to tray");
                        } else {
                            info!("Main window closed by user; hidden to system tray");
                        }
                    }
                    WindowCloseDecision::AllowClose => {
                        info!("Allowing main window close during controlled shutdown");
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app::commands::notify_frontend_ready,
            app::commands::get_app_info,
            app::commands::get_settings,
            app::commands::get_foundation_health,
            app::commands::get_server_status,
            app::commands::get_connection_qr,
            app::commands::list_network_interfaces,
            app::commands::select_network_interface,
            app::commands::list_pending_pairings,
            app::commands::approve_pairing,
            app::commands::reject_pairing,
            app::commands::list_paired_devices,
            app::commands::revoke_device,
            app::commands::delete_device,
            app::commands::get_monitoring_snapshot,
            app::commands::get_monitoring_history,
            app::commands::list_monitoring_history_sources,
            app::commands::list_dashboards,
            app::commands::list_installed_apps,
            app::commands::list_recent_audit_logs,
            app::commands::set_onboarding_window_mode,
            app::commands::save_onboarding_step1,
            app::commands::complete_onboarding,
            app::commands::close_app_window,
            app::commands::minimize_app_window,
            app::commands::create_dashboard,
            app::commands::rename_dashboard,
            app::commands::clone_dashboard,
            app::commands::delete_dashboard,
            app::commands::get_dashboard_layout,
            app::commands::save_dashboard_button,
            app::commands::delete_dashboard_button,
            app::commands::reset_device_dashboard_profile,
            app::commands::list_pending_confirmations,
            app::commands::approve_pending_action,
            app::commands::reject_pending_action,
        ])
        .build(tauri::generate_context!())
        .map_err(|err| AppError::Runtime(format!("failed to build Tauri application: {err}")))?;

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            let state = app_handle.state::<AppState>();
            if !state.lifecycle().is_terminated() {
                api.prevent_exit();
                if !state.lifecycle().is_shutting_down() {
                    info!("Prevented background process exit while hidden in system tray");
                }
            }
        }
        RunEvent::Exit => {
            let state = app_handle.state::<AppState>();
            if !state.lifecycle().is_terminated() {
                let _ = state.shutdown();
            }
            info!("MintDeck process exiting cleanly");
        }
        _ => {}
    });

    Ok(())
}

fn spawn_monitoring_startup(app_handle: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let state = app_handle.state::<AppState>();
        let cfg = match state.settings() {
            Ok(c) => c,
            Err(err) => {
                error!(
                    error = %err,
                    "Cannot start central monitoring collector: failed to load settings"
                );
                return;
            }
        };

        let monitoring = state.monitoring();
        let monitoring_history = state.monitoring_history();
        let shutdown_token = state.background_shutdown();
        monitoring_history
            .start_if_enabled(cfg.monitoring_enabled, &monitoring, shutdown_token.clone())
            .await;
        monitoring
            .start_if_enabled(
                cfg.monitoring_enabled,
                crate::monitoring::DEFAULT_SAMPLE_INTERVAL,
                shutdown_token,
            )
            .await;
    });
}

fn spawn_server_startup(app_handle: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let state = app_handle.state::<AppState>();
        let cfg = match state.settings() {
            Ok(c) => c,
            Err(err) => {
                error!(error = %err, "Cannot start embedded server: failed to load settings");
                return;
            }
        };

        let server = state.server();
        let snapshot = server
            .start_with_discovery(cfg.server_port, &cfg.network_interface)
            .await;

        let _ = app_handle.emit("server://status-changed", &snapshot);
    });
}

#[cfg(unix)]
fn spawn_unix_signal_watcher(app_handle: AppHandle) {
    let shutdown_token = app_handle.state::<AppState>().background_shutdown();

    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};

        let mut sigterm = match signal(SignalKind::terminate()) {
            Ok(s) => s,
            Err(err) => {
                warn!(error = %err, "Failed to register SIGTERM handler");
                return;
            }
        };
        let mut sigint = match signal(SignalKind::interrupt()) {
            Ok(s) => s,
            Err(err) => {
                warn!(error = %err, "Failed to register SIGINT handler");
                return;
            }
        };

        tokio::select! {
            _ = shutdown_token.cancelled() => {}
            _ = sigterm.recv() => {
                info!("Received SIGTERM; initiating controlled shutdown");
                app::request_async_shutdown(app_handle, "sigterm");
            }
            _ = sigint.recv() => {
                info!("Received SIGINT; initiating controlled shutdown");
                app::request_async_shutdown(app_handle, "sigint");
            }
        }
    });
}

#[cfg(not(unix))]
fn spawn_unix_signal_watcher(_app_handle: AppHandle) {}

fn spawn_interface_watcher(app_handle: AppHandle) {
    let shutdown_token = app_handle.state::<AppState>().background_shutdown();

    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(INTERFACE_WATCH_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // First tick fires immediately; skip so initial startup handles binding.
        interval.tick().await;

        loop {
            tokio::select! {
                _ = shutdown_token.cancelled() => {
                    break;
                }
                _ = interval.tick() => {
                    let state = app_handle.state::<AppState>();
                    if state.lifecycle().is_shutting_down() {
                        break;
                    }

                    let cfg = match state.settings() {
                        Ok(c) => c,
                        Err(_) => continue,
                    };
                    let server = state.server();
                    let current_status = server.status_snapshot().status;
                    let active = server.active_binding().await;

                    let discovered = match network::discover_ipv4_interfaces() {
                        Ok(list) => list,
                        Err(_) => continue,
                    };

                    let needs_rebind = match active {
                        Some((ref iface_name, bound_ip, _)) => {
                            !discovered
                                .iter()
                                .any(|d| d.name == *iface_name && d.ipv4 == bound_ip)
                        }
                        None => matches!(
                            current_status,
                            ServerStatus::InterfaceUnavailable | ServerStatus::SelectionRequired
                        ) && !discovered.is_empty(),
                    };

                    if needs_rebind {
                        info!("Detected IPv4 interface change; refreshing embedded server binding");
                        let snapshot = server
                            .start_from_candidates(&discovered, cfg.server_port, &cfg.network_interface)
                            .await;
                        let _ = app_handle.emit("server://status-changed", &snapshot);
                    }
                }
            }
        }
    });
}
