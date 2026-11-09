use std::collections::HashMap;

use rusqlite::{params, Connection};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRecord {
    pub key: String,
    pub value: String,
    pub value_type: String,
    pub updated_at: i64,
}

/// Reads all key-value rows from `app_settings`.
pub fn list_all(conn: &Connection) -> AppResult<HashMap<String, SettingRecord>> {
    let mut stmt = conn
        .prepare("SELECT key, value, value_type, updated_at FROM app_settings")
        .map_err(|err| {
            AppError::Database(format!("failed to prepare app_settings query: {err}"))
        })?;

    let rows = stmt
        .query_map([], |row| {
            Ok(SettingRecord {
                key: row.get(0)?,
                value: row.get(1)?,
                value_type: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })
        .map_err(|err| AppError::Database(format!("failed to query app_settings: {err}")))?;

    let mut map = HashMap::new();
    for item in rows {
        let record = item
            .map_err(|err| AppError::Database(format!("failed to read app_settings row: {err}")))?;
        map.insert(record.key.clone(), record);
    }

    Ok(map)
}

/// Inserts or updates a single setting using parameterized SQL.
pub fn upsert(conn: &Connection, record: &SettingRecord) -> AppResult<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value, value_type, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           value_type = excluded.value_type,
           updated_at = excluded.updated_at",
        params![
            record.key,
            record.value,
            record.value_type,
            record.updated_at
        ],
    )
    .map_err(|err| {
        AppError::Database(format!("failed to upsert setting '{}': {err}", record.key))
    })?;

    Ok(())
}

/// Inserts a setting only if the key does not already exist.
pub fn insert_if_missing(conn: &Connection, record: &SettingRecord) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO app_settings (key, value, value_type, updated_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            record.key,
            record.value,
            record.value_type,
            record.updated_at
        ],
    )
    .map_err(|err| {
        AppError::Database(format!(
            "failed to seed default setting '{}': {err}",
            record.key
        ))
    })?;

    Ok(())
}
