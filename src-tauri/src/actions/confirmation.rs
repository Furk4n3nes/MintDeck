//! RAM-only atomic dangerous-action confirmation registry (Phase 7.1).
//!
//! Enforces `SECURITY.md` §7.4 and `AGENTS.md` §8.3:
//! - Pending confirmations exist **only** in RAM inside a single synchronized
//!   registry (never persisted as executable requests in SQLite).
//! - Atomic `first-commit-wins` transitions (`ApprovedForExecution`,
//!   `RejectedLocal`, `CancelledRemote`, `CancelledTimeout`, `CancelledShutdown`),
//!   with shutdown always overriding pending approvals.
//! - Remote `action.cancel` verifies `origin_device_id == caller_device_id`;
//!   mismatches leave state untouched, return `Forbidden`, and write an
//!   `audit_logs` record.
//! - Each winning terminal transition emits exactly one `action_logs` row and
//!   one `audit_logs` row (`ApprovedForExecution` emits its `audit_logs` row on
//!   approval; its terminal `action_logs` row is written by the executor).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::database::repositories::action_logs_repository::{
    insert_terminal_log, ActionExecutionStatus, NewActionLogInput,
};
use crate::database::repositories::devices_repository::insert_audit_log;
use crate::database::Database;
use crate::error::{AppError, AppResult};

/// Maximum number of recently resolved `execution_id`s remembered in RAM so
/// late competing callers receive `Conflict` rather than `NotFound`.
const MAX_RESOLVED_HISTORY: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PendingConfirmationEntry {
    pub execution_id: String,
    pub request_id: Option<String>,
    pub origin_device_id: String,
    pub action_id: Option<String>,
    pub action_type: String,
    pub action_name: String,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationOutcomeKind {
    ApprovedForExecution,
    RejectedLocal,
    CancelledRemote,
    CancelledTimeout,
    CancelledShutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationError {
    NotFound,
    Forbidden,
    Conflict(ConfirmationOutcomeKind),
    ShuttingDown,
    Expired,
    Database(String),
}

struct RegistryState {
    shutting_down: bool,
    pending: HashMap<String, PendingConfirmationEntry>,
    resolved: HashMap<String, ConfirmationOutcomeKind>,
    resolved_order: VecDeque<String>,
}

impl RegistryState {
    fn new() -> Self {
        Self {
            shutting_down: false,
            pending: HashMap::new(),
            resolved: HashMap::new(),
            resolved_order: VecDeque::new(),
        }
    }

    fn record_resolved(&mut self, execution_id: String, kind: ConfirmationOutcomeKind) {
        if !self.resolved.contains_key(&execution_id) {
            self.resolved_order.push_back(execution_id.clone());
        }
        self.resolved.insert(execution_id, kind);
        while self.resolved_order.len() > MAX_RESOLVED_HISTORY {
            if let Some(oldest) = self.resolved_order.pop_front() {
                self.resolved.remove(&oldest);
            }
        }
    }
}

/// Thread-safe, RAM-only registry for pending dangerous-action confirmations.
pub struct PendingConfirmationRegistry {
    database: Arc<Database>,
    state: Mutex<RegistryState>,
}

impl PendingConfirmationRegistry {
    pub fn new(database: Arc<Database>) -> Self {
        Self {
            database,
            state: Mutex::new(RegistryState::new()),
        }
    }

    /// Registers a new pending dangerous action in RAM (fails closed during shutdown).
    pub fn register_pending(
        &self,
        entry: PendingConfirmationEntry,
    ) -> Result<(), ConfirmationError> {
        let mut guard = self.state.lock().map_err(|_| {
            ConfirmationError::Database("confirmation registry lock poisoned".into())
        })?;
        if guard.shutting_down {
            return Err(ConfirmationError::ShuttingDown);
        }
        if guard.pending.contains_key(&entry.execution_id) {
            return Err(ConfirmationError::Conflict(
                ConfirmationOutcomeKind::ApprovedForExecution,
            ));
        }
        if let Some(&prev) = guard.resolved.get(&entry.execution_id) {
            return Err(ConfirmationError::Conflict(prev));
        }
        guard.pending.insert(entry.execution_id.clone(), entry);
        Ok(())
    }

    /// Returns a snapshot of currently pending confirmations for the local desktop UI.
    pub fn list_pending(&self) -> Vec<PendingConfirmationEntry> {
        let Ok(guard) = self.state.lock() else {
            return Vec::new();
        };
        let mut list: Vec<PendingConfirmationEntry> = guard.pending.values().cloned().collect();
        list.sort_by_key(|e| e.created_at_ms);
        list
    }

    /// Local desktop approval (`ApprovedForExecution`).
    /// Shutdown always overrides pending approvals; expired entries transition
    /// atomically to `CancelledTimeout` and return `Err(ConfirmationError::Expired)`.
    pub fn local_approve(
        &self,
        execution_id: &str,
        now_ms: i64,
    ) -> Result<PendingConfirmationEntry, ConfirmationError> {
        enum Decision {
            Approved(PendingConfirmationEntry),
            TimedOut(PendingConfirmationEntry),
        }

        let decision = {
            let mut guard = self.state.lock().map_err(|_| {
                ConfirmationError::Database("confirmation registry lock poisoned".into())
            })?;
            if guard.shutting_down {
                return Err(ConfirmationError::ShuttingDown);
            }
            let Some(entry) = guard.pending.remove(execution_id) else {
                if let Some(&prev) = guard.resolved.get(execution_id) {
                    return Err(ConfirmationError::Conflict(prev));
                }
                return Err(ConfirmationError::NotFound);
            };
            if now_ms >= entry.expires_at_ms {
                guard.record_resolved(
                    execution_id.to_string(),
                    ConfirmationOutcomeKind::CancelledTimeout,
                );
                Decision::TimedOut(entry)
            } else {
                guard.record_resolved(
                    execution_id.to_string(),
                    ConfirmationOutcomeKind::ApprovedForExecution,
                );
                Decision::Approved(entry)
            }
        };

        match decision {
            Decision::Approved(entry) => {
                self.database
                    .with_connection(|conn| {
                        insert_audit_log(
                            conn,
                            "action_confirmation_approved",
                            "local_admin",
                            Some(&entry.origin_device_id),
                            &format!(
                                "execution_id={} action_type={} approved locally",
                                entry.execution_id, entry.action_type
                            ),
                            now_ms,
                        )
                    })
                    .map_err(|e| ConfirmationError::Database(e.to_string()))?;
                Ok(entry)
            }
            Decision::TimedOut(entry) => {
                self.persist_terminal_cancellation(
                    &entry,
                    ActionExecutionStatus::Cancelled,
                    "confirmation timeout",
                    "action_confirmation_timeout",
                    "system_timeout",
                    Some(&entry.origin_device_id),
                    now_ms,
                )
                .map_err(|e| ConfirmationError::Database(e.to_string()))?;
                Err(ConfirmationError::Expired)
            }
        }
    }

    /// Local desktop rejection (`RejectedLocal`).
    pub fn local_reject(&self, execution_id: &str, now_ms: i64) -> Result<(), ConfirmationError> {
        let entry = {
            let mut guard = self.state.lock().map_err(|_| {
                ConfirmationError::Database("confirmation registry lock poisoned".into())
            })?;
            if guard.shutting_down {
                return Err(ConfirmationError::ShuttingDown);
            }
            let Some(entry) = guard.pending.remove(execution_id) else {
                if let Some(&prev) = guard.resolved.get(execution_id) {
                    return Err(ConfirmationError::Conflict(prev));
                }
                return Err(ConfirmationError::NotFound);
            };
            guard.record_resolved(
                execution_id.to_string(),
                ConfirmationOutcomeKind::RejectedLocal,
            );
            entry
        };

        self.persist_terminal_cancellation(
            &entry,
            ActionExecutionStatus::Rejected,
            "rejected locally by desktop user",
            "action_confirmation_rejected",
            "local_admin",
            Some(&entry.origin_device_id),
            now_ms,
        )
        .map_err(|e| ConfirmationError::Database(e.to_string()))
    }

    /// Remote `action.cancel` from a `Controller`.
    /// Verifies `origin_device_id == caller_device_id` before any mutation.
    pub fn remote_cancel(
        &self,
        execution_id: &str,
        caller_device_id: &str,
        now_ms: i64,
    ) -> Result<(), ConfirmationError> {
        let entry = {
            let mut guard = self.state.lock().map_err(|_| {
                ConfirmationError::Database("confirmation registry lock poisoned".into())
            })?;
            if guard.shutting_down {
                return Err(ConfirmationError::ShuttingDown);
            }
            let Some(existing) = guard.pending.get(execution_id) else {
                if let Some(&prev) = guard.resolved.get(execution_id) {
                    return Err(ConfirmationError::Conflict(prev));
                }
                return Err(ConfirmationError::NotFound);
            };
            if existing.origin_device_id != caller_device_id {
                let expected_owner = existing.origin_device_id.clone();
                drop(guard);
                let _ = self.database.with_connection(|conn| {
                    insert_audit_log(
                        conn,
                        "action_cancel_unauthorized",
                        "remote_device",
                        Some(caller_device_id),
                        &format!(
                            "cross-device action.cancel rejected for execution_id={execution_id} owner={expected_owner}"
                        ),
                        now_ms,
                    )
                });
                return Err(ConfirmationError::Forbidden);
            }
            let removed = guard
                .pending
                .remove(execution_id)
                .ok_or(ConfirmationError::NotFound)?;
            guard.record_resolved(
                execution_id.to_string(),
                ConfirmationOutcomeKind::CancelledRemote,
            );
            removed
        };

        self.persist_terminal_cancellation(
            &entry,
            ActionExecutionStatus::Cancelled,
            "cancelled by originating remote device",
            "action_confirmation_cancelled_remote",
            "remote_device",
            Some(caller_device_id),
            now_ms,
        )
        .map_err(|e| ConfirmationError::Database(e.to_string()))
    }

    /// Expires all pending confirmations whose `expires_at_ms <= now_ms`.
    pub fn expire_timeouts(&self, now_ms: i64) -> AppResult<usize> {
        let expired: Vec<PendingConfirmationEntry> = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Runtime("confirmation registry lock poisoned".into()))?;
            let ids: Vec<String> = guard
                .pending
                .iter()
                .filter_map(|(id, e)| {
                    if now_ms >= e.expires_at_ms {
                        Some(id.clone())
                    } else {
                        None
                    }
                })
                .collect();
            let mut drained = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(e) = guard.pending.remove(&id) {
                    guard.record_resolved(id, ConfirmationOutcomeKind::CancelledTimeout);
                    drained.push(e);
                }
            }
            drained
        };

        let count = expired.len();
        for entry in expired {
            self.persist_terminal_cancellation(
                &entry,
                ActionExecutionStatus::Cancelled,
                "confirmation timeout",
                "action_confirmation_timeout",
                "system_timeout",
                Some(&entry.origin_device_id),
                now_ms,
            )?;
        }
        Ok(count)
    }

    /// Atomically marks the registry as shutting down and cancels every
    /// remaining in-memory pending confirmation, persisting 1 `action_logs`
    /// (`cancelled`) + 1 `audit_logs` entry per cancelled request.
    pub fn cancel_all_on_shutdown(&self) -> AppResult<usize> {
        let drained: Vec<PendingConfirmationEntry> = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Runtime("confirmation registry lock poisoned".into()))?;
            guard.shutting_down = true;
            let entries: Vec<PendingConfirmationEntry> =
                guard.pending.drain().map(|(_, v)| v).collect();
            for e in &entries {
                guard.record_resolved(
                    e.execution_id.clone(),
                    ConfirmationOutcomeKind::CancelledShutdown,
                );
            }
            entries
        };

        let count = drained.len();
        if count == 0 {
            return Ok(0);
        }

        let now_ms = current_unix_ms();
        self.database.with_connection(|conn| {
            let tx = conn.transaction().map_err(|err| {
                AppError::Database(format!("failed to start shutdown cancel tx: {err}"))
            })?;
            for entry in &drained {
                write_terminal_and_audit(
                    &tx,
                    entry,
                    ActionExecutionStatus::Cancelled,
                    "application shutdown",
                    "action_confirmation_cancelled_shutdown",
                    "system_shutdown",
                    Some(&entry.origin_device_id),
                    now_ms,
                )?;
            }
            tx.commit().map_err(|err| {
                AppError::Database(format!("failed to commit shutdown cancel tx: {err}"))
            })?;
            Ok(())
        })?;

        Ok(count)
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_terminal_cancellation(
        &self,
        entry: &PendingConfirmationEntry,
        status: ActionExecutionStatus,
        reason: &str,
        audit_event: &str,
        audit_actor: &str,
        audit_device_id: Option<&str>,
        now_ms: i64,
    ) -> AppResult<()> {
        self.database.with_connection(|conn| {
            let tx = conn.transaction().map_err(|err| {
                AppError::Database(format!("failed to start confirmation persist tx: {err}"))
            })?;
            write_terminal_and_audit(
                &tx,
                entry,
                status,
                reason,
                audit_event,
                audit_actor,
                audit_device_id,
                now_ms,
            )?;
            tx.commit().map_err(|err| {
                AppError::Database(format!("failed to commit confirmation persist tx: {err}"))
            })?;
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn write_terminal_and_audit(
    conn: &Connection,
    entry: &PendingConfirmationEntry,
    status: ActionExecutionStatus,
    reason: &str,
    audit_event: &str,
    audit_actor: &str,
    audit_device_id: Option<&str>,
    now_ms: i64,
) -> AppResult<()> {
    insert_terminal_log(
        conn,
        &NewActionLogInput {
            execution_id: entry.execution_id.clone(),
            request_id: entry.request_id.clone(),
            device_id: Some(entry.origin_device_id.clone()),
            action_id: entry.action_id.clone(),
            action_type: entry.action_type.clone(),
            action_name: Some(entry.action_name.clone()),
            execution_status: status,
            result_json: None,
            failure_reason: Some(reason.to_string()),
            executed_at: now_ms,
            duration_ms: Some(now_ms.saturating_sub(entry.created_at_ms)),
        },
    )?;

    insert_audit_log(
        conn,
        audit_event,
        audit_actor,
        audit_device_id,
        &format!(
            "execution_id={} action_type={} reason={reason}",
            entry.execution_id, entry.action_type
        ),
        now_ms,
    )?;

    Ok(())
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::DATABASE_FILE_NAME;
    use crate::database::repositories::action_logs_repository::find_by_execution_id_for_device;
    use crate::database::repositories::devices_repository::count_audit_logs_by_event;
    use rusqlite::params;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Barrier;
    use std::thread;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-confirm-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn seed_device(db: &Database, id: &str) {
        db.with_connection(|c| {
            c.execute(
                "INSERT INTO devices (id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at)
                 VALUES (?1, 'Phone', 'controller', 'active', 1, 2, 3)",
                params![id],
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
            Ok(())
        })
        .unwrap();
    }

    fn sample_entry(exec_id: &str, dev_id: &str, expires_at_ms: i64) -> PendingConfirmationEntry {
        PendingConfirmationEntry {
            execution_id: exec_id.to_string(),
            request_id: Some(format!("req_{exec_id}")),
            origin_device_id: dev_id.to_string(),
            action_id: Some("act_shutdown".to_string()),
            action_type: "system".to_string(),
            action_name: "Shutdown PC".to_string(),
            created_at_ms: 10_000,
            expires_at_ms,
        }
    }

    #[test]
    fn cross_device_remote_cancel_is_forbidden_audited_and_preserves_pending() {
        let dir = unique_temp_dir("cross-dev");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        seed_device(&db, "dev_owner");
        seed_device(&db, "dev_attacker");

        let reg = PendingConfirmationRegistry::new(Arc::clone(&db));
        reg.register_pending(sample_entry("exec_x", "dev_owner", 60_000))
            .unwrap();

        let res = reg.remote_cancel("exec_x", "dev_attacker", 15_000);
        assert_eq!(res, Err(ConfirmationError::Forbidden));

        // Pending entry MUST remain intact and approvable by local admin.
        assert_eq!(reg.list_pending().len(), 1);
        let audited = db
            .with_connection(|c| count_audit_logs_by_event(c, "action_cancel_unauthorized"))
            .unwrap();
        assert_eq!(audited, 1);

        assert!(reg.local_approve("exec_x", 20_000).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_cancel_vs_approve_has_single_winner_first_commit_wins() {
        let dir = unique_temp_dir("race");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        seed_device(&db, "dev_owner");

        let reg = Arc::new(PendingConfirmationRegistry::new(Arc::clone(&db)));
        reg.register_pending(sample_entry("exec_race", "dev_owner", 60_000))
            .unwrap();

        let barrier = Arc::new(Barrier::new(2));
        let r1 = Arc::clone(&reg);
        let b1 = Arc::clone(&barrier);
        let t_approve = thread::spawn(move || {
            b1.wait();
            r1.local_approve("exec_race", 20_000)
        });

        let r2 = Arc::clone(&reg);
        let b2 = Arc::clone(&barrier);
        let t_cancel = thread::spawn(move || {
            b2.wait();
            r2.remote_cancel("exec_race", "dev_owner", 20_000)
        });

        let approve_res = t_approve.join().unwrap();
        let cancel_res = t_cancel.join().unwrap();

        match (approve_res, cancel_res) {
            (
                Ok(_),
                Err(ConfirmationError::Conflict(ConfirmationOutcomeKind::ApprovedForExecution)),
            ) => {
                let approved_audits = db
                    .with_connection(|c| {
                        count_audit_logs_by_event(c, "action_confirmation_approved")
                    })
                    .unwrap();
                assert_eq!(approved_audits, 1);
            }
            (
                Err(ConfirmationError::Conflict(ConfirmationOutcomeKind::CancelledRemote)),
                Ok(()),
            ) => {
                let cancel_audits = db
                    .with_connection(|c| {
                        count_audit_logs_by_event(c, "action_confirmation_cancelled_remote")
                    })
                    .unwrap();
                assert_eq!(cancel_audits, 1);
                let row = db
                    .with_connection(|c| {
                        find_by_execution_id_for_device(c, "exec_race", "dev_owner")
                    })
                    .unwrap()
                    .expect("terminal cancelled row");
                assert_eq!(row.execution_status, ActionExecutionStatus::Cancelled);
            }
            other => panic!("unexpected race result: {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_cancels_all_pending_and_blocks_subsequent_approve() {
        let dir = unique_temp_dir("shutdown");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        seed_device(&db, "dev_1");

        let reg = PendingConfirmationRegistry::new(Arc::clone(&db));
        reg.register_pending(sample_entry("exec_s1", "dev_1", 60_000))
            .unwrap();
        reg.register_pending(sample_entry("exec_s2", "dev_1", 60_000))
            .unwrap();

        let cancelled = reg.cancel_all_on_shutdown().unwrap();
        assert_eq!(cancelled, 2);
        assert!(reg.list_pending().is_empty());

        // Subsequent approve or registration MUST fail closed with ShuttingDown.
        assert_eq!(
            reg.local_approve("exec_s1", 25_000),
            Err(ConfirmationError::ShuttingDown)
        );
        assert_eq!(
            reg.register_pending(sample_entry("exec_s3", "dev_1", 60_000)),
            Err(ConfirmationError::ShuttingDown)
        );

        let audits = db
            .with_connection(|c| {
                count_audit_logs_by_event(c, "action_confirmation_cancelled_shutdown")
            })
            .unwrap();
        assert_eq!(audits, 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timeout_invalidates_pending_and_rejects_late_approve_or_cancel() {
        let dir = unique_temp_dir("timeout");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        seed_device(&db, "dev_1");

        let reg = PendingConfirmationRegistry::new(Arc::clone(&db));
        reg.register_pending(sample_entry("exec_t1", "dev_1", 30_000))
            .unwrap();

        let expired = reg.expire_timeouts(30_000).unwrap();
        assert_eq!(expired, 1);

        assert_eq!(
            reg.local_approve("exec_t1", 31_000),
            Err(ConfirmationError::Conflict(
                ConfirmationOutcomeKind::CancelledTimeout
            ))
        );
        assert_eq!(
            reg.remote_cancel("exec_t1", "dev_1", 31_000),
            Err(ConfirmationError::Conflict(
                ConfirmationOutcomeKind::CancelledTimeout
            ))
        );

        let row = db
            .with_connection(|c| find_by_execution_id_for_device(c, "exec_t1", "dev_1"))
            .unwrap()
            .expect("timeout action_log");
        assert_eq!(row.execution_status, ActionExecutionStatus::Cancelled);

        let _ = fs::remove_dir_all(&dir);
    }
}
