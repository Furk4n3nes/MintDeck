//! Parameterized SQLite repository for `dashboards`, `dashboard_profiles`,
//! `dashboard_buttons`, and `action_configs` (Phase 7.3).

use std::fmt::Write;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::actions::ActionConfigRecord;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DashboardSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionConfigView {
    pub id: String,
    pub button_id: String,
    pub action_type: String,
    pub behavior_type: String,
    pub configuration_json: String,
    pub requires_confirmation: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DashboardButtonView {
    pub id: String,
    pub dashboard_profile_id: String,
    pub title: String,
    pub icon_type: String,
    pub icon_value: Option<String>,
    pub background_color: Option<String>,
    pub text_color: Option<String>,
    pub width_cells: i64,
    pub height_cells: i64,
    pub grid_x: i64,
    pub grid_y: i64,
    pub show_icon: bool,
    pub show_text: bool,
    pub text_size: Option<f64>,
    pub text_position: Option<String>,
    pub border_config: Option<String>,
    pub sort_order: i64,
    pub action: Option<ActionConfigView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResolvedDashboard {
    pub dashboard: DashboardSummary,
    pub profile_id: String,
    pub profile_type: String,
    pub device_id: Option<String>,
    pub buttons: Vec<DashboardButtonView>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveButtonInput {
    pub id: Option<String>,
    pub title: String,
    pub icon_type: String,
    pub icon_value: Option<String>,
    pub background_color: Option<String>,
    pub text_color: Option<String>,
    pub width_cells: i64,
    pub height_cells: i64,
    pub grid_x: i64,
    pub grid_y: i64,
    #[serde(default = "default_true")]
    pub show_icon: bool,
    #[serde(default = "default_true")]
    pub show_text: bool,
    pub text_size: Option<f64>,
    pub text_position: Option<String>,
    pub border_config: Option<String>,
    #[serde(default)]
    pub sort_order: i64,
    pub action_type: String,
    pub behavior_type: String,
    pub configuration_json: String,
    #[serde(default)]
    pub requires_confirmation: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

fn new_id(prefix: &str) -> String {
    let mut bytes = [0u8; 12];
    let _ = getrandom::getrandom(&mut bytes);
    let mut out = String::with_capacity(prefix.len() + 25);
    out.push_str(prefix);
    out.push('_');
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Ensures at least one non-deleted dashboard (with a `shared` profile and
/// harmless starter buttons) exists on first launch.
pub fn ensure_default_dashboard(conn: &mut Connection, now_ms: i64) -> AppResult<String> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM dashboards WHERE is_deleted = 0 ORDER BY is_default DESC, created_at ASC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Database(format!("failed to check default dashboard: {e}")))?;

    if let Some(id) = existing {
        return Ok(id);
    }

    let created = create_dashboard(
        conn,
        "Default Deck",
        Some("Default shared dashboard"),
        true,
        now_ms,
    )?;

    let profile_id: String = conn
        .query_row(
            "SELECT id FROM dashboard_profiles WHERE dashboard_id = ?1 AND profile_type = 'shared'",
            params![created.id],
            |r| r.get(0),
        )
        .map_err(|e| AppError::Database(format!("failed to fetch shared profile: {e}")))?;

    let mute_btn = SaveButtonInput {
        id: None,
        title: "Mute Audio".to_string(),
        icon_type: "builtin".to_string(),
        icon_value: Some("volume-mute".to_string()),
        background_color: Some("#1f6feb".to_string()),
        text_color: Some("#ffffff".to_string()),
        width_cells: 1,
        height_cells: 1,
        grid_x: 0,
        grid_y: 0,
        show_icon: true,
        show_text: true,
        text_size: None,
        text_position: None,
        border_config: None,
        sort_order: 0,
        action_type: "audio".to_string(),
        behavior_type: "single".to_string(),
        configuration_json: r#"{"operation":"mute_toggle"}"#.to_string(),
        requires_confirmation: false,
        enabled: true,
    };
    upsert_button_with_action(conn, &profile_id, &mute_btn, now_ms)?;

    let play_btn = SaveButtonInput {
        id: None,
        title: "Play / Pause".to_string(),
        icon_type: "builtin".to_string(),
        icon_value: Some("play-pause".to_string()),
        background_color: Some("#238636".to_string()),
        text_color: Some("#ffffff".to_string()),
        width_cells: 1,
        height_cells: 1,
        grid_x: 1,
        grid_y: 0,
        show_icon: true,
        show_text: true,
        text_size: None,
        text_position: None,
        border_config: None,
        sort_order: 1,
        action_type: "audio".to_string(),
        behavior_type: "single".to_string(),
        configuration_json: r#"{"operation":"play_pause"}"#.to_string(),
        requires_confirmation: false,
        enabled: true,
    };
    upsert_button_with_action(conn, &profile_id, &play_btn, now_ms)?;

    Ok(created.id)
}

pub fn list_dashboards(conn: &Connection) -> AppResult<Vec<DashboardSummary>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, description, is_default, created_at, updated_at
             FROM dashboards
             WHERE is_deleted = 0
             ORDER BY is_default DESC, created_at ASC",
        )
        .map_err(|e| AppError::Database(format!("failed to prepare list_dashboards: {e}")))?;

    let rows = stmt
        .query_map([], |r| {
            Ok(DashboardSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                is_default: r.get::<_, i64>(3)? != 0,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })
        .map_err(|e| AppError::Database(format!("list_dashboards failed: {e}")))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| AppError::Database(format!("dashboard row decode: {e}")))?);
    }
    Ok(out)
}

pub fn create_dashboard(
    conn: &mut Connection,
    name: &str,
    description: Option<&str>,
    is_default: bool,
    now_ms: i64,
) -> AppResult<DashboardSummary> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return Err(AppError::Validation(
            "dashboard name must be 1..=80 characters".to_string(),
        ));
    }

    let dash_id = new_id("dash");
    let profile_id = new_id("prof");

    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("failed to start create_dashboard tx: {e}")))?;

    if is_default {
        tx.execute(
            "UPDATE dashboards SET is_default = 0 WHERE is_deleted = 0",
            [],
        )
        .map_err(|e| AppError::Database(format!("failed to clear default dashboard: {e}")))?;
    }

    tx.execute(
        "INSERT INTO dashboards (id, name, description, is_default, created_at, updated_at, is_deleted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, 0)",
        params![dash_id, trimmed, description, if is_default { 1i64 } else { 0i64 }, now_ms],
    )
    .map_err(|e| AppError::Database(format!("failed to insert dashboard: {e}")))?;

    tx.execute(
        "INSERT INTO dashboard_profiles (id, dashboard_id, device_id, profile_type, created_at, updated_at)
         VALUES (?1, ?2, NULL, 'shared', ?3, ?3)",
        params![profile_id, dash_id, now_ms],
    )
    .map_err(|e| AppError::Database(format!("failed to insert shared profile: {e}")))?;

    tx.commit()
        .map_err(|e| AppError::Database(format!("failed to commit create_dashboard tx: {e}")))?;

    Ok(DashboardSummary {
        id: dash_id,
        name: trimmed.to_string(),
        description: description.map(ToString::to_string),
        is_default,
        created_at: now_ms,
        updated_at: now_ms,
    })
}

pub fn rename_dashboard(
    conn: &Connection,
    dashboard_id: &str,
    new_name: &str,
    now_ms: i64,
) -> AppResult<bool> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return Err(AppError::Validation(
            "dashboard name must be 1..=80 characters".to_string(),
        ));
    }
    let updated = conn
        .execute(
            "UPDATE dashboards SET name = ?1, updated_at = ?2 WHERE id = ?3 AND is_deleted = 0",
            params![trimmed, now_ms, dashboard_id],
        )
        .map_err(|e| AppError::Database(format!("failed to rename dashboard: {e}")))?;
    Ok(updated > 0)
}

pub fn set_default_dashboard(
    conn: &mut Connection,
    dashboard_id: &str,
    now_ms: i64,
) -> AppResult<bool> {
    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("failed to start set_default tx: {e}")))?;
    tx.execute(
        "UPDATE dashboards SET is_default = 0 WHERE is_deleted = 0",
        [],
    )
    .map_err(|e| AppError::Database(format!("failed to clear default flag: {e}")))?;
    let updated = tx
        .execute(
            "UPDATE dashboards SET is_default = 1, updated_at = ?1 WHERE id = ?2 AND is_deleted = 0",
            params![now_ms, dashboard_id],
        )
        .map_err(|e| AppError::Database(format!("failed to set default dashboard: {e}")))?;
    tx.commit()
        .map_err(|e| AppError::Database(format!("failed to commit set_default tx: {e}")))?;
    Ok(updated > 0)
}

pub fn delete_dashboard(conn: &Connection, dashboard_id: &str, now_ms: i64) -> AppResult<bool> {
    let updated = conn
        .execute(
            "UPDATE dashboards SET is_deleted = 1, is_default = 0, updated_at = ?1 WHERE id = ?2 AND is_deleted = 0",
            params![now_ms, dashboard_id],
        )
        .map_err(|e| AppError::Database(format!("failed to delete dashboard: {e}")))?;
    Ok(updated > 0)
}

pub fn clone_dashboard(
    conn: &mut Connection,
    source_dashboard_id: &str,
    new_name: &str,
    now_ms: i64,
) -> AppResult<DashboardSummary> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return Err(AppError::Validation(
            "cloned dashboard name must be 1..=80 characters".to_string(),
        ));
    }

    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("failed to start clone_dashboard tx: {e}")))?;

    let desc: Option<String> = tx
        .query_row(
            "SELECT description FROM dashboards WHERE id = ?1 AND is_deleted = 0",
            params![source_dashboard_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Database(format!("clone lookup failed: {e}")))?
        .ok_or_else(|| AppError::Validation("source dashboard not found".to_string()))?;

    let new_dash_id = new_id("dash");
    tx.execute(
        "INSERT INTO dashboards (id, name, description, is_default, created_at, updated_at, is_deleted)
         VALUES (?1, ?2, ?3, 0, ?4, ?4, 0)",
        params![new_dash_id, trimmed, desc, now_ms],
    )
    .map_err(|e| AppError::Database(format!("failed to insert cloned dashboard: {e}")))?;

    // Clone profiles (shared + device).
    let mut prof_stmt = tx
        .prepare(
            "SELECT id, device_id, profile_type FROM dashboard_profiles WHERE dashboard_id = ?1",
        )
        .map_err(|e| AppError::Database(format!("failed to prepare profile clone: {e}")))?;
    let profiles: Vec<(String, Option<String>, String)> = prof_stmt
        .query_map(params![source_dashboard_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(|e| AppError::Database(format!("profile clone query failed: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| AppError::Database(format!("profile clone decode failed: {e}")))?;
    drop(prof_stmt);

    for (old_prof_id, dev_id, ptype) in profiles {
        let new_prof_id = new_id("prof");
        tx.execute(
            "INSERT INTO dashboard_profiles (id, dashboard_id, device_id, profile_type, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![new_prof_id, new_dash_id, dev_id, ptype, now_ms],
        )
        .map_err(|e| AppError::Database(format!("failed to insert cloned profile: {e}")))?;

        let btns = load_buttons_for_profile(&tx, &old_prof_id)?;
        for b in btns {
            let new_btn_id = new_id("btn");
            tx.execute(
                "INSERT INTO dashboard_buttons (
                    id, dashboard_profile_id, title, icon_type, icon_value, background_color,
                    text_color, width_cells, height_cells, grid_x, grid_y, show_icon, show_text,
                    text_size, text_position, border_config, sort_order, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)",
                params![
                    new_btn_id,
                    new_prof_id,
                    b.title,
                    b.icon_type,
                    b.icon_value,
                    b.background_color,
                    b.text_color,
                    b.width_cells,
                    b.height_cells,
                    b.grid_x,
                    b.grid_y,
                    if b.show_icon { 1i64 } else { 0i64 },
                    if b.show_text { 1i64 } else { 0i64 },
                    b.text_size,
                    b.text_position,
                    b.border_config,
                    b.sort_order,
                    now_ms,
                ],
            )
            .map_err(|e| AppError::Database(format!("failed to insert cloned button: {e}")))?;

            if let Some(act) = b.action {
                let new_act_id = new_id("act");
                tx.execute(
                    "INSERT INTO action_configs (
                        id, button_id, action_type, behavior_type, configuration_json,
                        requires_confirmation, enabled, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    params![
                        new_act_id,
                        new_btn_id,
                        act.action_type,
                        act.behavior_type,
                        act.configuration_json,
                        if act.requires_confirmation {
                            1i64
                        } else {
                            0i64
                        },
                        if act.enabled { 1i64 } else { 0i64 },
                        now_ms,
                    ],
                )
                .map_err(|e| AppError::Database(format!("failed to insert cloned action: {e}")))?;
            }
        }
    }

    tx.commit()
        .map_err(|e| AppError::Database(format!("failed to commit clone_dashboard tx: {e}")))?;

    Ok(DashboardSummary {
        id: new_dash_id,
        name: trimmed.to_string(),
        description: desc,
        is_default: false,
        created_at: now_ms,
        updated_at: now_ms,
    })
}

pub fn ensure_device_profile(
    conn: &Connection,
    dashboard_id: &str,
    device_id: &str,
    now_ms: i64,
) -> AppResult<String> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM dashboard_profiles WHERE dashboard_id = ?1 AND device_id = ?2 AND profile_type = 'device'",
            params![dashboard_id, device_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Database(format!("failed to lookup device profile: {e}")))?;

    if let Some(id) = existing {
        return Ok(id);
    }

    let prof_id = new_id("prof");
    conn.execute(
        "INSERT INTO dashboard_profiles (id, dashboard_id, device_id, profile_type, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'device', ?4, ?4)",
        params![prof_id, dashboard_id, device_id, now_ms],
    )
    .map_err(|e| AppError::Database(format!("failed to insert device profile: {e}")))?;
    Ok(prof_id)
}

/// Ensures a device-specific profile exists for `(dashboard_id, device_id)`.
/// If newly created, copies all buttons and action configs from the dashboard's
/// `shared` profile and returns `(device_profile_id, old_btn_id -> new_btn_id)`.
pub fn ensure_device_profile_with_clone_map(
    conn: &mut Connection,
    dashboard_id: &str,
    device_id: &str,
    now_ms: i64,
) -> AppResult<(String, std::collections::HashMap<String, String>)> {
    let mut id_map = std::collections::HashMap::new();
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM dashboard_profiles WHERE dashboard_id = ?1 AND device_id = ?2 AND profile_type = 'device'",
            params![dashboard_id, device_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Database(format!("failed to lookup device profile: {e}")))?;

    if let Some(id) = existing {
        return Ok((id, id_map));
    }

    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("failed to start device profile tx: {e}")))?;

    let prof_id = new_id("prof");
    tx.execute(
        "INSERT INTO dashboard_profiles (id, dashboard_id, device_id, profile_type, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'device', ?4, ?4)",
        params![prof_id, dashboard_id, device_id, now_ms],
    )
    .map_err(|e| AppError::Database(format!("failed to insert device profile: {e}")))?;

    let shared_prof_id: Option<String> = tx
        .query_row(
            "SELECT id FROM dashboard_profiles WHERE dashboard_id = ?1 AND profile_type = 'shared'",
            params![dashboard_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Database(format!("failed to lookup shared profile: {e}")))?;

    if let Some(spid) = shared_prof_id {
        let mut cloned_btns: Vec<(String, String)> = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT id FROM dashboard_buttons WHERE dashboard_profile_id = ?1")
                .map_err(|e| {
                    AppError::Database(format!("failed to prepare shared buttons query: {e}"))
                })?;
            let rows = stmt
                .query_map(params![spid], |r| r.get::<_, String>(0))
                .map_err(|e| AppError::Database(format!("failed to list shared buttons: {e}")))?;
            for row in rows {
                let old_id = row.map_err(|e| AppError::Database(format!("bad button row: {e}")))?;
                let new_btn_id = new_id("btn");
                id_map.insert(old_id.clone(), new_btn_id.clone());
                cloned_btns.push((old_id, new_btn_id));
            }
        }

        for (old_btn_id, new_btn_id) in cloned_btns {
            tx.execute(
                "INSERT INTO dashboard_buttons (
                    id, dashboard_profile_id, title, icon_type, icon_value, background_color,
                    text_color, width_cells, height_cells, grid_x, grid_y, show_icon, show_text,
                    text_size, text_position, border_config, sort_order, created_at, updated_at
                 )
                 SELECT ?1, ?2, title, icon_type, icon_value, background_color,
                        text_color, width_cells, height_cells, grid_x, grid_y, show_icon, show_text,
                        text_size, text_position, border_config, sort_order, ?3, ?3
                 FROM dashboard_buttons WHERE id = ?4",
                params![new_btn_id, prof_id, now_ms, old_btn_id],
            )
            .map_err(|e| {
                AppError::Database(format!("failed to copy button to device profile: {e}"))
            })?;

            let new_act_id = new_id("act");
            tx.execute(
                "INSERT INTO action_configs (
                    id, button_id, action_type, behavior_type, configuration_json,
                    requires_confirmation, enabled, created_at, updated_at
                 )
                 SELECT ?1, ?2, action_type, behavior_type, configuration_json,
                        requires_confirmation, enabled, ?3, ?3
                 FROM action_configs WHERE button_id = ?4",
                params![new_act_id, new_btn_id, now_ms, old_btn_id],
            )
            .map_err(|e| {
                AppError::Database(format!(
                    "failed to copy action_config to device profile: {e}"
                ))
            })?;
        }
    }

    tx.commit()
        .map_err(|e| AppError::Database(format!("failed to commit device profile tx: {e}")))?;
    Ok((prof_id, id_map))
}

/// Deletes a device-specific profile override so the device falls back to `shared`.
pub fn delete_device_profile(
    conn: &Connection,
    dashboard_id: &str,
    device_id: &str,
) -> AppResult<bool> {
    let deleted = conn
        .execute(
            "DELETE FROM dashboard_profiles WHERE dashboard_id = ?1 AND device_id = ?2 AND profile_type = 'device'",
            params![dashboard_id, device_id],
        )
        .map_err(|e| AppError::Database(format!("failed to delete device profile: {e}")))?;
    Ok(deleted > 0)
}

/// Resolves the active dashboard for `device_id` (`device` override > `shared`).
pub fn resolve_active_dashboard_for_device(
    conn: &mut Connection,
    device_id: &str,
) -> AppResult<ResolvedDashboard> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let dash_id = ensure_default_dashboard(conn, now_ms)?;
    resolve_dashboard_by_id_for_device(conn, &dash_id, Some(device_id))?
        .ok_or_else(|| AppError::Database("active dashboard disappeared".to_string()))
}

/// Resolves a specific `dashboard_id` for `device_id` (device override > shared).
pub fn resolve_dashboard_by_id_for_device(
    conn: &Connection,
    dashboard_id: &str,
    device_id: Option<&str>,
) -> AppResult<Option<ResolvedDashboard>> {
    let dash: Option<DashboardSummary> = conn
        .query_row(
            "SELECT id, name, description, is_default, created_at, updated_at
             FROM dashboards
             WHERE id = ?1 AND is_deleted = 0",
            params![dashboard_id],
            |r| {
                Ok(DashboardSummary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    is_default: r.get::<_, i64>(3)? != 0,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|e| AppError::Database(format!("failed to fetch dashboard: {e}")))?;

    let Some(dashboard) = dash else {
        return Ok(None);
    };

    // 1. Device-specific profile takes precedence.
    let device_prof: Option<(String, String, Option<String>)> = if let Some(dev) = device_id {
        conn.query_row(
            "SELECT id, profile_type, device_id
             FROM dashboard_profiles
             WHERE dashboard_id = ?1 AND profile_type = 'device' AND device_id = ?2",
            params![dashboard_id, dev],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| AppError::Database(format!("failed to query device profile: {e}")))?
    } else {
        None
    };

    // 2. Fallback to shared profile.
    let (profile_id, profile_type, resolved_dev) = match device_prof {
        Some(p) => p,
        None => conn
            .query_row(
                "SELECT id, profile_type, device_id
                 FROM dashboard_profiles
                 WHERE dashboard_id = ?1 AND profile_type = 'shared'",
                params![dashboard_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| AppError::Database(format!("failed to query shared profile: {e}")))?,
    };

    let buttons = load_buttons_for_profile(conn, &profile_id)?;
    Ok(Some(ResolvedDashboard {
        dashboard,
        profile_id,
        profile_type,
        device_id: resolved_dev,
        buttons,
    }))
}

fn load_buttons_for_profile(
    conn: &Connection,
    profile_id: &str,
) -> AppResult<Vec<DashboardButtonView>> {
    let mut stmt = conn
        .prepare(
            "SELECT b.id, b.dashboard_profile_id, b.title, b.icon_type, b.icon_value,
                    b.background_color, b.text_color, b.width_cells, b.height_cells,
                    b.grid_x, b.grid_y, b.show_icon, b.show_text, b.text_size,
                    b.text_position, b.border_config, b.sort_order,
                    a.id, a.action_type, a.behavior_type, a.configuration_json,
                    a.requires_confirmation, a.enabled
             FROM dashboard_buttons b
             LEFT JOIN action_configs a ON a.button_id = b.id
             WHERE b.dashboard_profile_id = ?1
             ORDER BY b.sort_order ASC, b.grid_y ASC, b.grid_x ASC",
        )
        .map_err(|e| AppError::Database(format!("failed to prepare button query: {e}")))?;

    let rows = stmt
        .query_map(params![profile_id], |r| {
            let btn_id: String = r.get(0)?;
            let action_id: Option<String> = r.get(17)?;
            let action = action_id.map(|aid| ActionConfigView {
                id: aid,
                button_id: btn_id.clone(),
                action_type: r.get(18).unwrap_or_default(),
                behavior_type: r.get(19).unwrap_or_default(),
                configuration_json: r.get(20).unwrap_or_default(),
                requires_confirmation: r.get::<_, i64>(21).unwrap_or(0) != 0,
                enabled: r.get::<_, i64>(22).unwrap_or(1) != 0,
            });
            Ok(DashboardButtonView {
                id: btn_id,
                dashboard_profile_id: r.get(1)?,
                title: r.get(2)?,
                icon_type: r.get(3)?,
                icon_value: r.get(4)?,
                background_color: r.get(5)?,
                text_color: r.get(6)?,
                width_cells: r.get(7)?,
                height_cells: r.get(8)?,
                grid_x: r.get(9)?,
                grid_y: r.get(10)?,
                show_icon: r.get::<_, i64>(11)? != 0,
                show_text: r.get::<_, i64>(12)? != 0,
                text_size: r.get(13)?,
                text_position: r.get(14)?,
                border_config: r.get(15)?,
                sort_order: r.get(16)?,
                action,
            })
        })
        .map_err(|e| AppError::Database(format!("button query failed: {e}")))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| AppError::Database(format!("button decode failed: {e}")))?);
    }
    Ok(out)
}

pub fn upsert_button_with_action(
    conn: &mut Connection,
    profile_id: &str,
    input: &SaveButtonInput,
    now_ms: i64,
) -> AppResult<DashboardButtonView> {
    let title = input.title.trim();
    if title.is_empty() || title.len() > 64 {
        return Err(AppError::Validation(
            "button title must be 1..=64 characters".to_string(),
        ));
    }
    if input.grid_x < 0 || input.grid_y < 0 {
        return Err(AppError::Validation(
            "button grid coordinates must be non-negative".to_string(),
        ));
    }
    if !matches!(
        (input.width_cells, input.height_cells),
        (1, 1) | (2, 1) | (1, 2) | (2, 2)
    ) {
        return Err(AppError::Validation(
            "button dimensions must be 1x1, 2x1, 1x2, or 2x2".to_string(),
        ));
    }
    if let Some(ref icon_val) = input.icon_value {
        if icon_val.len() > 98_304 {
            return Err(AppError::Validation(
                "button icon_value exceeds maximum size (96 KiB)".to_string(),
            ));
        }
    }

    let btn_id = input.id.clone().unwrap_or_else(|| new_id("btn"));
    let act_id = new_id("act");

    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("failed to start upsert_button tx: {e}")))?;

    tx.execute(
        "INSERT INTO dashboard_buttons (
            id, dashboard_profile_id, title, icon_type, icon_value, background_color,
            text_color, width_cells, height_cells, grid_x, grid_y, show_icon, show_text,
            text_size, text_position, border_config, sort_order, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)
         ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            icon_type = excluded.icon_type,
            icon_value = excluded.icon_value,
            background_color = excluded.background_color,
            text_color = excluded.text_color,
            width_cells = excluded.width_cells,
            height_cells = excluded.height_cells,
            grid_x = excluded.grid_x,
            grid_y = excluded.grid_y,
            show_icon = excluded.show_icon,
            show_text = excluded.show_text,
            text_size = excluded.text_size,
            text_position = excluded.text_position,
            border_config = excluded.border_config,
            sort_order = excluded.sort_order,
            updated_at = excluded.updated_at",
        params![
            btn_id,
            profile_id,
            title,
            input.icon_type,
            input.icon_value,
            input.background_color,
            input.text_color,
            input.width_cells,
            input.height_cells,
            input.grid_x,
            input.grid_y,
            if input.show_icon { 1i64 } else { 0i64 },
            if input.show_text { 1i64 } else { 0i64 },
            input.text_size,
            input.text_position,
            input.border_config,
            input.sort_order,
            now_ms,
        ],
    )
    .map_err(|e| AppError::Database(format!("failed to upsert button: {e}")))?;

    tx.execute(
        "INSERT INTO action_configs (
            id, button_id, action_type, behavior_type, configuration_json,
            requires_confirmation, enabled, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
         ON CONFLICT(button_id) DO UPDATE SET
            action_type = excluded.action_type,
            behavior_type = excluded.behavior_type,
            configuration_json = excluded.configuration_json,
            requires_confirmation = excluded.requires_confirmation,
            enabled = excluded.enabled,
            updated_at = excluded.updated_at",
        params![
            act_id,
            btn_id,
            input.action_type,
            input.behavior_type,
            input.configuration_json,
            if input.requires_confirmation {
                1i64
            } else {
                0i64
            },
            if input.enabled { 1i64 } else { 0i64 },
            now_ms,
        ],
    )
    .map_err(|e| AppError::Database(format!("failed to upsert action_config: {e}")))?;

    let persisted_act_id: String = tx
        .query_row(
            "SELECT id FROM action_configs WHERE button_id = ?1",
            params![btn_id],
            |r| r.get(0),
        )
        .map_err(|e| AppError::Database(format!("failed to read action id: {e}")))?;

    tx.commit()
        .map_err(|e| AppError::Database(format!("failed to commit upsert_button tx: {e}")))?;

    Ok(DashboardButtonView {
        id: btn_id.clone(),
        dashboard_profile_id: profile_id.to_string(),
        title: title.to_string(),
        icon_type: input.icon_type.clone(),
        icon_value: input.icon_value.clone(),
        background_color: input.background_color.clone(),
        text_color: input.text_color.clone(),
        width_cells: input.width_cells,
        height_cells: input.height_cells,
        grid_x: input.grid_x,
        grid_y: input.grid_y,
        show_icon: input.show_icon,
        show_text: input.show_text,
        text_size: input.text_size,
        text_position: input.text_position.clone(),
        border_config: input.border_config.clone(),
        sort_order: input.sort_order,
        action: Some(ActionConfigView {
            id: persisted_act_id,
            button_id: btn_id,
            action_type: input.action_type.clone(),
            behavior_type: input.behavior_type.clone(),
            configuration_json: input.configuration_json.clone(),
            requires_confirmation: input.requires_confirmation,
            enabled: input.enabled,
        }),
    })
}

pub fn delete_button(conn: &Connection, button_id: &str) -> AppResult<bool> {
    let deleted = conn
        .execute(
            "DELETE FROM dashboard_buttons WHERE id = ?1",
            params![button_id],
        )
        .map_err(|e| AppError::Database(format!("failed to delete button: {e}")))?;
    Ok(deleted > 0)
}

pub fn find_action_for_button(
    conn: &Connection,
    dashboard_id: &str,
    button_id: &str,
    device_id: &str,
) -> AppResult<Option<ActionConfigRecord>> {
    let resolved = resolve_dashboard_by_id_for_device(conn, dashboard_id, Some(device_id))?;
    let Some(dash) = resolved else {
        return Ok(None);
    };
    let btn = dash.buttons.into_iter().find(|b| b.id == button_id);
    Ok(btn.and_then(|b| {
        let title = b.title;
        b.action.map(|a| ActionConfigRecord {
            id: a.id,
            action_type: a.action_type,
            behavior_type: a.behavior_type,
            configuration_json: a.configuration_json,
            requires_confirmation: a.requires_confirmation,
            enabled: a.enabled,
            action_name: title,
        })
    }))
}

pub fn find_action_by_id(
    conn: &Connection,
    action_id: &str,
) -> AppResult<Option<ActionConfigRecord>> {
    conn.query_row(
        "SELECT a.id, a.action_type, a.behavior_type, a.configuration_json,
                a.requires_confirmation, a.enabled, b.title
         FROM action_configs a
         JOIN dashboard_buttons b ON b.id = a.button_id
         JOIN dashboard_profiles p ON p.id = b.dashboard_profile_id
         JOIN dashboards d ON d.id = p.dashboard_id
         WHERE a.id = ?1 AND d.is_deleted = 0",
        params![action_id],
        |r| {
            Ok(ActionConfigRecord {
                id: r.get(0)?,
                action_type: r.get(1)?,
                behavior_type: r.get(2)?,
                configuration_json: r.get(3)?,
                requires_confirmation: r.get::<_, i64>(4)? != 0,
                enabled: r.get::<_, i64>(5)? != 0,
                action_name: r.get(6)?,
            })
        },
    )
    .optional()
    .map_err(|e| AppError::Database(format!("failed to find action_config: {e}")))
}
