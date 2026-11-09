use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::{AppError, AppResult};

pub const DATABASE_FILE_NAME: &str = "mintdeck.db";
pub const APP_DIR_NAME: &str = "mintdeck";
pub const REQUIRED_BUSY_TIMEOUT_MS: i64 = 5000;
const SQLITE_SYNCHRONOUS_FULL: i64 = 2;

/// Verified SQLite PRAGMA state observed on an open connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionPragmaStatus {
    pub journal_mode: String,
    pub foreign_keys: bool,
    pub synchronous: i64,
    pub busy_timeout_ms: i64,
}

/// Resolves the MintDeck application data directory according to the Linux
/// XDG Base Directory Specification (`$XDG_DATA_HOME/mintdeck`, falling back to
/// `$HOME/.local/share/mintdeck` when `XDG_DATA_HOME` is unset, empty, or relative).
pub fn resolve_app_data_dir() -> AppResult<PathBuf> {
    let xdg_data_home = std::env::var("XDG_DATA_HOME").ok();
    let home = std::env::var("HOME").ok();
    resolve_app_data_dir_from(xdg_data_home.as_deref(), home.as_deref())
}

/// Pure, deterministic helper for XDG Base Directory resolution.
pub fn resolve_app_data_dir_from(
    xdg_data_home: Option<&str>,
    home: Option<&str>,
) -> AppResult<PathBuf> {
    if let Some(xdg) = xdg_data_home.map(str::trim).filter(|s| !s.is_empty()) {
        let xdg_path = Path::new(xdg);
        if xdg_path.is_absolute() {
            return Ok(xdg_path.join(APP_DIR_NAME));
        }
    }

    if let Some(home_dir) = home.map(str::trim).filter(|s| !s.is_empty()) {
        let home_path = Path::new(home_dir);
        if home_path.is_absolute() {
            return Ok(home_path.join(".local").join("share").join(APP_DIR_NAME));
        }
    }

    Err(AppError::Filesystem(
        "Unable to resolve XDG application data directory: neither XDG_DATA_HOME nor HOME is an absolute path."
            .to_string(),
    ))
}

/// Resolves the SQLite database file path inside the XDG application data directory.
pub fn resolve_database_path() -> AppResult<PathBuf> {
    Ok(resolve_app_data_dir()?.join(DATABASE_FILE_NAME))
}

/// Opens a new SQLite connection to `db_path` and applies + verifies all
/// mandatory per-connection PRAGMA settings (`WAL`, `foreign_keys = ON`,
/// `synchronous = FULL`, `busy_timeout = 5000`).
///
/// Every new SQLite connection in MintDeck must be opened through this function
/// so connection-scoped PRAGMAs (especially `synchronous = FULL`,
/// `foreign_keys = ON`, and `busy_timeout = 5000`) are guaranteed on every
/// connection.
pub fn open_connection(db_path: &Path) -> AppResult<(Connection, ConnectionPragmaStatus)> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::Filesystem(format!(
                    "failed to create database directory '{}': {err}",
                    parent.display()
                ))
            })?;
        }
    }

    let conn = Connection::open(db_path).map_err(|err| {
        AppError::Database(format!(
            "failed to open sqlite database '{}': {err}",
            db_path.display()
        ))
    })?;

    let status = apply_and_verify_pragmas(&conn)?;
    Ok((conn, status))
}

/// Applies and verifies all required PRAGMAs on an open SQLite connection.
pub fn apply_and_verify_pragmas(conn: &Connection) -> AppResult<ConnectionPragmaStatus> {
    // 1. Set busy_timeout first so concurrent WAL initialization waits cleanly.
    conn.pragma_update(None, "busy_timeout", REQUIRED_BUSY_TIMEOUT_MS)
        .map_err(|err| AppError::Database(format!("failed to set PRAGMA busy_timeout: {err}")))?;

    // 2. Enforce foreign key constraints on this connection.
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(|err| AppError::Database(format!("failed to set PRAGMA foreign_keys: {err}")))?;

    // 3. Enable WAL journal mode (database-level, verified on every connection).
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode = WAL;", [], |row| row.get(0))
        .map_err(|err| {
            AppError::Database(format!("failed to set PRAGMA journal_mode=WAL: {err}"))
        })?;

    if !journal_mode.eq_ignore_ascii_case("wal") {
        return Err(AppError::Database(format!(
            "expected SQLite journal_mode 'wal', got '{journal_mode}'"
        )));
    }

    // 4. Enforce synchronous = FULL on this connection (connection-scoped in SQLite).
    conn.pragma_update(None, "synchronous", "FULL")
        .map_err(|err| {
            AppError::Database(format!("failed to set PRAGMA synchronous=FULL: {err}"))
        })?;

    // Verify all connection-scoped PRAGMAs via explicit readback.
    let foreign_keys: i64 = conn
        .query_row("PRAGMA foreign_keys;", [], |row| row.get(0))
        .map_err(|err| {
            AppError::Database(format!("failed to verify PRAGMA foreign_keys: {err}"))
        })?;

    if foreign_keys != 1 {
        return Err(AppError::Database(format!(
            "PRAGMA foreign_keys verification failed: expected 1, got {foreign_keys}"
        )));
    }

    let synchronous: i64 = conn
        .query_row("PRAGMA synchronous;", [], |row| row.get(0))
        .map_err(|err| AppError::Database(format!("failed to verify PRAGMA synchronous: {err}")))?;

    if synchronous != SQLITE_SYNCHRONOUS_FULL {
        return Err(AppError::Database(format!(
            "PRAGMA synchronous verification failed: expected {SQLITE_SYNCHRONOUS_FULL} (FULL), got {synchronous}"
        )));
    }

    let busy_timeout_ms: i64 = conn
        .query_row("PRAGMA busy_timeout;", [], |row| row.get(0))
        .map_err(|err| {
            AppError::Database(format!("failed to verify PRAGMA busy_timeout: {err}"))
        })?;

    if busy_timeout_ms != REQUIRED_BUSY_TIMEOUT_MS {
        return Err(AppError::Database(format!(
            "PRAGMA busy_timeout verification failed: expected {REQUIRED_BUSY_TIMEOUT_MS}, got {busy_timeout_ms}"
        )));
    }

    Ok(ConnectionPragmaStatus {
        journal_mode: journal_mode.to_ascii_lowercase(),
        foreign_keys: true,
        synchronous,
        busy_timeout_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-test-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn resolves_xdg_data_home_when_absolute() {
        let dir = resolve_app_data_dir_from(Some("/custom/xdg/data"), Some("/home/tester"));
        assert_eq!(dir.ok(), Some(PathBuf::from("/custom/xdg/data/mintdeck")));
    }

    #[test]
    fn falls_back_to_home_local_share_when_xdg_unset_or_relative() {
        let unset = resolve_app_data_dir_from(None, Some("/home/tester"));
        assert_eq!(
            unset.ok(),
            Some(PathBuf::from("/home/tester/.local/share/mintdeck"))
        );

        let relative = resolve_app_data_dir_from(Some("relative/path"), Some("/home/tester"));
        assert_eq!(
            relative.ok(),
            Some(PathBuf::from("/home/tester/.local/share/mintdeck"))
        );
    }

    #[test]
    fn fails_closed_when_neither_xdg_nor_home_is_valid() {
        let err = resolve_app_data_dir_from(Some("relative"), None);
        assert!(matches!(err, Err(AppError::Filesystem(_))));
    }

    #[test]
    fn enforces_and_verifies_pragmas_on_every_new_connection() {
        let dir = unique_temp_dir("pragmas");
        let db_path = dir.join(DATABASE_FILE_NAME);

        let (conn1, status1) = open_connection(&db_path).expect("first connection should open");
        assert_eq!(status1.journal_mode, "wal");
        assert!(status1.foreign_keys);
        assert_eq!(status1.synchronous, 2);
        assert_eq!(status1.busy_timeout_ms, 5000);

        // Opening a second independent connection must also apply & verify
        // connection-scoped PRAGMAs (especially synchronous=FULL and foreign_keys=ON).
        let (conn2, status2) = open_connection(&db_path).expect("second connection should open");
        assert_eq!(status2.journal_mode, "wal");
        assert!(status2.foreign_keys);
        assert_eq!(status2.synchronous, 2);
        assert_eq!(status2.busy_timeout_ms, 5000);

        drop(conn2);
        drop(conn1);
        let _ = fs::remove_dir_all(&dir);
    }
}
