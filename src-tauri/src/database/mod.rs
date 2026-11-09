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
}
