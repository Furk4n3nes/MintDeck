//! System tray integration and single-window navigation for MintDeck (Phase 2).
//!
//! Uses Tauri v2's built-in `TrayIconBuilder` (backed by `libayatana-appindicator3`
//! on Linux Mint Cinnamon). Because Linux AppIndicator opens the context menu on
//! click rather than firing a separate left-click callback, `Open Dashboard` is
//! placed as the top menu item.

use serde::Serialize;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{App, AppHandle, Emitter, Manager};
use tracing::{error, info, warn};

use crate::app::AppState;
use crate::error::{AppError, AppResult};

pub const TRAY_ID: &str = "mintdeck-tray";
pub const MENU_ID_OPEN_DASHBOARD: &str = "open_dashboard";
pub const MENU_ID_SERVER_STATUS: &str = "server_status";
pub const MENU_ID_SETTINGS: &str = "settings";
pub const MENU_ID_QUIT: &str = "quit";

/// Typed representation of MintDeck's tray context menu actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuAction {
    OpenDashboard,
    ServerStatus,
    Settings,
    Quit,
}

impl TrayMenuAction {
    pub fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            MENU_ID_OPEN_DASHBOARD => Some(Self::OpenDashboard),
            MENU_ID_SERVER_STATUS => Some(Self::ServerStatus),
            MENU_ID_SETTINGS => Some(Self::Settings),
            MENU_ID_QUIT => Some(Self::Quit),
            _ => None,
        }
    }

    pub fn navigation_section(self) -> Option<&'static str> {
        match self {
            Self::OpenDashboard => Some("dashboard"),
            Self::ServerStatus => Some("server-status"),
            Self::Settings => Some("settings"),
            Self::Quit => None,
        }
    }
}

/// Event payload emitted on `app://navigate` when the user selects a tray menu view.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NavigateEvent {
    pub section: &'static str,
}

/// Initializes the MintDeck system tray icon and context menu during startup.
pub fn init_tray(app: &App) -> AppResult<()> {
    let open_dashboard = MenuItemBuilder::with_id(MENU_ID_OPEN_DASHBOARD, "Open Dashboard")
        .build(app)
        .map_err(|err| AppError::Runtime(format!("failed to build Open Dashboard item: {err}")))?;

    let server_status = MenuItemBuilder::with_id(MENU_ID_SERVER_STATUS, "Server Status")
        .build(app)
        .map_err(|err| AppError::Runtime(format!("failed to build Server Status item: {err}")))?;

    let settings = MenuItemBuilder::with_id(MENU_ID_SETTINGS, "Settings")
        .build(app)
        .map_err(|err| AppError::Runtime(format!("failed to build Settings item: {err}")))?;

    let quit = MenuItemBuilder::with_id(MENU_ID_QUIT, "Quit")
        .build(app)
        .map_err(|err| AppError::Runtime(format!("failed to build Quit item: {err}")))?;

    let menu = MenuBuilder::new(app)
        .item(&open_dashboard)
        .item(&server_status)
        .item(&settings)
        .separator()
        .item(&quit)
        .build()
        .map_err(|err| AppError::Runtime(format!("failed to build tray menu: {err}")))?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("MintDeck")
        .menu(&menu)
        .on_menu_event(|app_handle, event| {
            handle_tray_menu_event(app_handle, event.id().as_ref());
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    } else {
        warn!("Default window icon unavailable; creating tray icon without embedded image");
    }

    builder
        .build(app)
        .map_err(|err| AppError::Runtime(format!("failed to initialize system tray: {err}")))?;

    info!(tray_id = TRAY_ID, "System tray initialized");
    Ok(())
}

fn handle_tray_menu_event(app_handle: &AppHandle, menu_id: &str) {
    let Some(action) = TrayMenuAction::from_menu_id(menu_id) else {
        warn!(menu_id, "Ignored unknown tray menu item");
        return;
    };

    match action {
        TrayMenuAction::OpenDashboard | TrayMenuAction::ServerStatus | TrayMenuAction::Settings => {
            if let Some(section) = action.navigation_section() {
                show_main_window(app_handle, section);
            }
        }
        TrayMenuAction::Quit => {
            request_graceful_exit(app_handle);
        }
    }
}

/// Restores and focuses the single existing `"main"` window without creating a
/// second window, and notifies the frontend which section to highlight.
pub fn show_main_window(app_handle: &AppHandle, section: &'static str) {
    let Some(window) = app_handle.get_webview_window("main") else {
        error!("Main window 'main' was not found when restoring from tray");
        return;
    };

    if let Err(err) = window.unminimize() {
        warn!(error = %err, "Failed to unminimize main window");
    }
    if let Err(err) = window.show() {
        error!(error = %err, "Failed to show main window from tray");
        return;
    }
    if let Err(err) = window.set_focus() {
        warn!(error = %err, "Failed to focus main window");
    }

    let payload = NavigateEvent { section };
    if let Err(err) = window.emit("app://navigate", &payload) {
        warn!(error = %err, section, "Failed to emit app://navigate event");
    }

    info!(section, "Restored existing main window from system tray");
}

/// Runs the idempotent shutdown sequence to completion before exiting Tauri.
pub fn request_graceful_exit(app_handle: &AppHandle) {
    info!("Quit selected from system tray");
    let state = app_handle.state::<AppState>();
    let _report = state.shutdown();
    app_handle.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_tray_menu_ids_and_navigation_targets() {
        assert_eq!(
            TrayMenuAction::from_menu_id(MENU_ID_OPEN_DASHBOARD),
            Some(TrayMenuAction::OpenDashboard)
        );
        assert_eq!(
            TrayMenuAction::OpenDashboard.navigation_section(),
            Some("dashboard")
        );

        assert_eq!(
            TrayMenuAction::from_menu_id(MENU_ID_SERVER_STATUS),
            Some(TrayMenuAction::ServerStatus)
        );
        assert_eq!(
            TrayMenuAction::ServerStatus.navigation_section(),
            Some("server-status")
        );

        assert_eq!(
            TrayMenuAction::from_menu_id(MENU_ID_SETTINGS),
            Some(TrayMenuAction::Settings)
        );
        assert_eq!(
            TrayMenuAction::Settings.navigation_section(),
            Some("settings")
        );

        assert_eq!(
            TrayMenuAction::from_menu_id(MENU_ID_QUIT),
            Some(TrayMenuAction::Quit)
        );
        assert_eq!(TrayMenuAction::Quit.navigation_section(), None);

        assert_eq!(TrayMenuAction::from_menu_id("unknown"), None);
    }
}
