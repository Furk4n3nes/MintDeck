//! Parameterized SQLite repository for `action_logs` (Phase 7.1).
//!
//! Responsibilities:
//! - Idempotency lookup by `(device_id, request_id)`
//! - Device-scoped lookup by `(execution_id, device_id)`
//! - Terminal execution log insertion (`success`, `failed`, `rejected`, `cancelled`)
//! - Batched 30-day retention cleanup (`batch_limit == 0` guarded)

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{AppError, AppResult};

/// Default batch size for action log retention deletion.
pub const ACTION_LOG_RETENTION_BATCH_SIZE: usize = 5_000;

/// Terminal execution statuses persisted in `action_logs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionExecutionStatus {
    Success,
    Failed,
    Rejected,
    Cancelled,
}

impl ActionExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_strict(raw: &str) -> AppResult<Self> {
        match raw {
            "success" => Ok(Self::Success),
            "failed" => Ok(Self::Failed),
            "rejected" => Ok(Self::Rejected),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(AppError::Validation(format!(
                "invalid action_logs execution_status '{other}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionLogRecord {
    pub id: i64,
    pub execution_id: String,
    pub request_id: Option<String>,
    pub device_id: Option<String>,
    pub action_id: Option<String>,
    pub action_type: String,
    pub action_name: Option<String>,
    pub execution_status: ActionExecutionStatus,
    pub result_json: Option<String>,
    pub failure_reason: Option<String>,
    pub executed_at: i64,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewActionLogInput {
    pub execution_id: String,
    pub request_id: Option<String>,
    pub device_id: Option<String>,
    pub action_id: Option<String>,
    pub action_type: String,
    pub action_name: Option<String>,
    pub execution_status: ActionExecutionStatus,
    pub result_json: Option<String>,
    pub failure_reason: Option<String>,
    pub executed_at: i64,
    pub duration_ms: Option<i64>,
}

fn decode_action_log(row: &rusqlite::Row<'_>) -> rusqlite::Result<ActionLogRecord> {
    let status_str: String = row.get(7)?;
    let execution_status = ActionExecutionStatus::parse_strict(&status_str).map_err(|_| {
        rusqlite::Error::InvalidColumnType(
            7,
            "execution_status".to_string(),
            rusqlite::types::Type::Text,
        )
    })?;

    Ok(ActionLogRecord {
        id: row.get(0)?,
        execution_id: row.get(1)?,
        request_id: row.get(2)?,
        device_id: row.get(3)?,
        action_id: row.get(4)?,
        action_type: row.get(5)?,
        action_name: row.get(6)?,
        execution_status,
        result_json: row.get(8)?,
        failure_reason: row.get(9)?,
        executed_at: row.get(10)?,
        duration_ms: row.get(11)?,
    })
}

/// Looks up an existing terminal action log by `(device_id, request_id)` for
/// idempotency / retry response replay.
pub fn find_by_device_request_id(
    conn: &Connection,
    device_id: &str,
    request_id: &str,
) -> AppResult<Option<ActionLogRecord>> {
    conn.query_row(
        "SELECT id, execution_id, request_id, device_id, action_id, action_type,
                action_name, execution_status, result_json, failure_reason,
                executed_at, duration_ms
         FROM action_logs
         WHERE device_id = ?1 AND request_id = ?2",
        params![device_id, request_id],
        decode_action_log,
    )
    .optional()
    .map_err(|err| AppError::Database(format!("failed to query action_logs by request_id: {err}")))
}

/// Looks up an action log by `execution_id` scoped strictly to `device_id`.
pub fn find_by_execution_id_for_device(
    conn: &Connection,
    execution_id: &str,
    device_id: &str,
) -> AppResult<Option<ActionLogRecord>> {
    conn.query_row(
        "SELECT id, execution_id, request_id, device_id, action_id, action_type,
                action_name, execution_status, result_json, failure_reason,
                executed_at, duration_ms
         FROM action_logs
         WHERE execution_id = ?1 AND device_id = ?2",
        params![execution_id, device_id],
        decode_action_log,
    )
    .optional()
    .map_err(|err| {
        AppError::Database(format!(
            "failed to query action_logs by execution_id: {err}"
        ))
    })
}

/// Inserts a single terminal `action_logs` row.
pub fn insert_terminal_log(conn: &Connection, input: &NewActionLogInput) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO action_logs (
            execution_id, request_id, device_id, action_id, action_type,
            action_name, execution_status, result_json, failure_reason,
            executed_at, duration_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            input.execution_id,
            input.request_id,
            input.device_id,
            input.action_id,
            input.action_type,
            input.action_name,
            input.execution_status.as_str(),
            input.result_json,
            input.failure_reason,
            input.executed_at,
            input.duration_ms,
        ],
    )
    .map_err(|err| AppError::Database(format!("failed to insert action_log: {err}")))?;
    Ok(conn.last_insert_rowid())
}

/// Deletes expired `action_logs` (`executed_at < cutoff_ms`) in batches of
/// `batch_limit`. Guards `batch_limit == 0` against infinite loops.
pub fn delete_expired_action_logs(
    conn: &mut Connection,
    cutoff_ms: i64,
    batch_limit: usize,
) -> AppResult<usize> {
    if batch_limit == 0 {
        return Ok(0);
    }

    let mut total_deleted = 0usize;
    loop {
        let tx = conn.transaction().map_err(|err| {
            AppError::Database(format!("failed to start action_log retention tx: {err}"))
        })?;

        let deleted = tx
            .execute(
                "DELETE FROM action_logs
                 WHERE id IN (
                     SELECT id FROM action_logs
                     WHERE executed_at < ?1
                     ORDER BY executed_at ASC
                     LIMIT ?2
                 )",
                params![cutoff_ms, i64::try_from(batch_limit).unwrap_or(5_000)],
            )
            .map_err(|err| {
                AppError::Database(format!("action_log retention delete failed: {err}"))
            })?;

        tx.commit().map_err(|err| {
            AppError::Database(format!("failed to commit action_log retention tx: {err}"))
        })?;

        total_deleted += deleted;
        if deleted < batch_limit {
            break;
        }
    }

    Ok(total_deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::DATABASE_FILE_NAME;
    use crate::database::Database;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-action-logs-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn seed_device(conn: &Connection, id: &str) {
        conn.execute(
            "INSERT INTO devices (id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at)
             VALUES (?1, 'Phone', 'controller', 'active', 1, 2, 3)",
            params![id],
        )
        .unwrap();
    }

    #[test]
    fn action_logs_idempotency_uniqueness_and_30d_retention() {
        let dir = unique_temp_dir("idem-ret");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        db.with_connection(|c| {
            seed_device(c, "dev_1");
            seed_device(c, "dev_2");

            insert_terminal_log(
                c,
                &NewActionLogInput {
                    execution_id: "exec_1".to_string(),
                    request_id: Some("req_1".to_string()),
                    device_id: Some("dev_1".to_string()),
                    action_id: Some("act_1".to_string()),
                    action_type: "command".to_string(),
                    action_name: Some("Ping".to_string()),
                    execution_status: ActionExecutionStatus::Success,
                    result_json: Some(r#"{"ok":true}"#.to_string()),
                    failure_reason: None,
                    executed_at: 1_000,
                    duration_ms: Some(12),
                },
            )?;

            // Duplicate (device_id, request_id) MUST fail due to partial unique index.
            let dup = insert_terminal_log(
                c,
                &NewActionLogInput {
                    execution_id: "exec_2".to_string(),
                    request_id: Some("req_1".to_string()),
                    device_id: Some("dev_1".to_string()),
                    action_id: Some("act_1".to_string()),
                    action_type: "command".to_string(),
                    action_name: Some("Ping".to_string()),
                    execution_status: ActionExecutionStatus::Success,
                    result_json: None,
                    failure_reason: None,
                    executed_at: 2_000,
                    duration_ms: Some(5),
                },
            );
            assert!(dup.is_err());

            // Same request_id on a different device is allowed.
            insert_terminal_log(
                c,
                &NewActionLogInput {
                    execution_id: "exec_3".to_string(),
                    request_id: Some("req_1".to_string()),
                    device_id: Some("dev_2".to_string()),
                    action_id: Some("act_1".to_string()),
                    action_type: "command".to_string(),
                    action_name: Some("Ping".to_string()),
                    execution_status: ActionExecutionStatus::Success,
                    result_json: None,
                    failure_reason: None,
                    executed_at: 3_000,
                    duration_ms: Some(5),
                },
            )?;

            let found = find_by_device_request_id(c, "dev_1", "req_1")?.expect("found");
            assert_eq!(found.execution_id, "exec_1");
            assert_eq!(found.result_json.as_deref(), Some(r#"{"ok":true}"#));

            // Device-scoped lookup rejects cross-device access.
            assert!(find_by_execution_id_for_device(c, "exec_1", "dev_2")?.is_none());
            assert!(find_by_execution_id_for_device(c, "exec_1", "dev_1")?.is_some());
            Ok(())
        })
        .unwrap();

        // 30-day retention cleanup + batch_limit == 0 guard.
        db.with_connection(|c| {
            assert_eq!(delete_expired_action_logs(c, 2_500, 0)?, 0);
            let deleted = delete_expired_action_logs(c, 2_500, 1)?;
            assert_eq!(deleted, 1); // only executed_at=1_000 deleted
            assert!(find_by_device_request_id(c, "dev_1", "req_1")?.is_none());
            assert!(find_by_device_request_id(c, "dev_2", "req_1")?.is_some());
            Ok(())
        })
        .unwrap();

        let _ = fs::remove_dir_all(&dir);
    }
}
