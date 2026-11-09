//! MintDeck Rust application core library.
//!
//! Modular monolith layout aligned with `docs/ARCHITECTURE.md` and
//! `docs/DEVELOPMENT_ROADMAP.md` Phase 1.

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

use tracing::info;

use crate::app::AppState;
use crate::error::{AppError, AppResult};

/// Initializes logging, SQLite, settings, and launches the Tauri v2 desktop runtime.
///
/// No readiness event is emitted during `.setup()`; the desktop frontend invokes
/// `notify_frontend_ready` after registering its event listeners so `app://ready`
/// is delivered without startup race conditions.
pub fn run() -> AppResult<()> {
    logging::init_logging()?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        "Starting MintDeck (Phase 1 – Application Foundation)"
    );

    let app_state = AppState::initialize()?;

    tauri::Builder::default()
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            app::commands::notify_frontend_ready,
            app::commands::get_app_info,
            app::commands::get_settings,
            app::commands::get_foundation_health,
        ])
        .run(tauri::generate_context!())
        .map_err(|err| AppError::Runtime(format!("Tauri runtime exited with error: {err}")))?;

    Ok(())
}
