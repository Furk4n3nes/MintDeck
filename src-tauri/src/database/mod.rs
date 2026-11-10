//! Centralized SQLite database layer for MintDeck.
//!
//! All database access must flow through this module and its repositories.
//! Every opened connection enforces and verifies `WAL`, `foreign_keys = ON`,
//! `synchronous = FULL`, and `busy_timeout = 5000`.

pub mod connection;
pub mod migrations;
pub mod repositories;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::Connection;
use tracing::info;

use crate::database::connection::{open_connection, resolve_database_path, ConnectionPragmaStatus};
use crate::database::migrations::run_migrations;
use crate::error::{AppError, AppResult};

/// Outcome of `PRAGMA wal_checkpoint(TRUNCATE)` executed during clean shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalCheckpointResult {
    pub busy: i64,
    pub log_frames: i64,
    pub checkpointed_frames: i64,
}

/// Centralized handle to the single MintDeck SQLite database.
pub struct Database {
    path: PathBuf,
    schema_version: u32,
    pragma_status: ConnectionPragmaStatus,
    conn: Mutex<Connection>,
}

impl Database {
    /// Initializes the database at the XDG Base Directory path.
    pub fn initialize_default() -> AppResult<Self> {
        let path = resolve_database_path()?;
        Self::initialize_at(path)
    }

    /// Initializes the database at an explicit path (used by tests and default startup).
    pub fn initialize_at(path: PathBuf) -> AppResult<Self> {
        let (mut conn, pragma_status) = open_connection(&path)?;
        let schema_version = run_migrations(&mut conn)?;

        info!(
            db_path = %path.display(),
            schema_version,
            journal_mode = %pragma_status.journal_mode,
            synchronous = pragma_status.synchronous,
            busy_timeout_ms = pragma_status.busy_timeout_ms,
            "SQLite database initialized and verified"
        );

        Ok(Self {
            path,
            schema_version,
            pragma_status,
            conn: Mutex::new(conn),
        })
    }

    /// Executes a closure with a locked reference to the SQLite connection.
    pub fn with_connection<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T>,
    {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| AppError::Database("database mutex was poisoned".to_string()))?;
        f(&mut guard)
    }

    /// Opens an additional verified SQLite connection to the same database file
    /// with all per-connection PRAGMAs applied and checked.
    pub fn open_additional_connection(&self) -> AppResult<(Connection, ConnectionPragmaStatus)> {
        open_connection(&self.path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn pragma_status(&self) -> &ConnectionPragmaStatus {
        &self.pragma_status
    }

    /// Performs a synchronized `PRAGMA wal_checkpoint(TRUNCATE)` under the
    /// database connection mutex so no active DB access can race with shutdown.
    pub fn checkpoint_wal(&self) -> AppResult<WalCheckpointResult> {
        self.with_connection(|conn| {
            let (busy, log_frames, checkpointed_frames): (i64, i64, i64) = conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .map_err(|err| {
                    AppError::Database(format!("PRAGMA wal_checkpoint(TRUNCATE) failed: {err}"))
                })?;

            info!(
                busy,
                log_frames, checkpointed_frames, "SQLite WAL checkpoint (TRUNCATE) completed"
            );

            Ok(WalCheckpointResult {
                busy,
                log_frames,
                checkpointed_frames,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::DATABASE_FILE_NAME;
    use crate::database::repositories::settings_repository::{self, SettingRecord};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-db-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn checkpoint_wal_flushes_and_preserves_data() {
        let dir = unique_temp_dir("wal-ckpt");
        let db_path = dir.join(DATABASE_FILE_NAME);
        let db = Database::initialize_at(db_path.clone()).expect("init db");

        db.with_connection(|conn| {
            settings_repository::upsert(
                conn,
                &SettingRecord {
                    key: "application_language".to_string(),
                    value: "tr".to_string(),
                    value_type: "string".to_string(),
                    updated_at: 1_700_000_000_000,
                },
            )
        })
        .expect("upsert");

        let ckpt = db.checkpoint_wal().expect("wal checkpoint");
        assert_eq!(ckpt.busy, 0);
        drop(db);

        // Reopen database and confirm committed data survived checkpoint cleanly.
        let reopened = Database::initialize_at(db_path).expect("reopen db");
        let all = reopened
            .with_connection(|conn| settings_repository::list_all(conn))
            .expect("list_all");
        assert_eq!(
            all.get("application_language").map(|r| r.value.as_str()),
            Some("tr")
        );

        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }
}
