//! MintDeck Rust application core library.
//!
//! Modular monolith layout aligned with `docs/ARCHITECTURE.md` and
//! `docs/DEVELOPMENT_ROADMAP.md` Phase 2.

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

use tauri::{Manager, RunEvent, WindowEvent};
use tracing::{error, info};

use crate::app::lifecycle::WindowCloseDecision;
use crate::app::AppState;
use crate::error::{AppError, AppResult};

/// Initializes logging, SQLite, settings, system tray, and runs the Tauri v2
/// desktop event loop with close-to-tray and idempotent controlled shutdown.
pub fn run() -> AppResult<()> {
    logging::init_logging()?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        "Starting MintDeck (Phase 2 – Application Lifecycle and System Tray)"
    );

    let app_state = AppState::initialize()?;

    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            tray::init_tray(app).map_err(|err| {
                error!(error = %err, "System tray initialization failed");
                Box::new(err) as Box<dyn std::error::Error>
            })?;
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
        ])
        .build(tauri::generate_context!())
        .map_err(|err| AppError::Runtime(format!("failed to build Tauri application: {err}")))?;

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            let state = app_handle.state::<AppState>();
            if !state.lifecycle().is_shutting_down() {
                api.prevent_exit();
                info!("Prevented background process exit while hidden in system tray");
            }
        }
        RunEvent::Exit => {
            let state = app_handle.state::<AppState>();
            let _ = state.shutdown();
            info!("MintDeck process exiting cleanly");
        }
        _ => {}
    });

    Ok(())
}
