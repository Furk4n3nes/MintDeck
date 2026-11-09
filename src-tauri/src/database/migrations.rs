use rusqlite::Connection;
use tracing::info;

use crate::error::{AppError, AppResult};

/// Current SQLite schema version (`PRAGMA user_version`) for Phase 1.
///
/// Later phases (notably Phase 4) append incremental migrations without
/// altering already-applied version numbers.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

struct Migration {
    version: u32,
    description: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    description: "create app_settings table",
    sql: "
        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            value_type TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
    ",
}];

/// Reads the current SQLite `PRAGMA user_version`.
pub fn get_schema_version(conn: &Connection) -> AppResult<u32> {
    let version: i64 = conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .map_err(|err| AppError::Migration(format!("failed to read PRAGMA user_version: {err}")))?;

    u32::try_from(version).map_err(|_| {
        AppError::Migration(format!(
            "invalid negative or out-of-range PRAGMA user_version: {version}"
        ))
    })
}

/// Runs all pending schema migrations in order inside individual transactions.
///
/// Rejects databases whose `user_version` is newer than [`CURRENT_SCHEMA_VERSION`]
/// without deleting or modifying existing user data.
pub fn run_migrations(conn: &mut Connection) -> AppResult<u32> {
    let mut current = get_schema_version(conn)?;

    if current > CURRENT_SCHEMA_VERSION {
        return Err(AppError::Migration(format!(
            "unsupported database schema version {current} (maximum supported: {CURRENT_SCHEMA_VERSION})"
        )));
    }

    for migration in MIGRATIONS {
        if migration.version <= current {
            continue;
        }

        let tx = conn.transaction().map_err(|err| {
            AppError::Migration(format!(
                "failed to start transaction for migration v{}: {err}",
                migration.version
            ))
        })?;

        tx.execute_batch(migration.sql).map_err(|err| {
            AppError::Migration(format!(
                "migration v{} ({}) failed: {err}",
                migration.version, migration.description
            ))
        })?;

        tx.pragma_update(None, "user_version", migration.version)
            .map_err(|err| {
                AppError::Migration(format!(
                    "failed to update PRAGMA user_version to {}: {err}",
                    migration.version
                ))
            })?;

        tx.commit().map_err(|err| {
            AppError::Migration(format!(
                "failed to commit migration v{}: {err}",
                migration.version
            ))
        })?;

        info!(
            schema_version = migration.version,
            description = migration.description,
            "Applied SQLite database migration"
        );
        current = migration.version;
    }

    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::{open_connection, DATABASE_FILE_NAME};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-mig-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn runs_v1_migration_and_is_idempotent() {
        let dir = unique_temp_dir("idempotent");
        let db_path = dir.join(DATABASE_FILE_NAME);
        let (mut conn, _) = open_connection(&db_path).expect("open db");

        assert_eq!(get_schema_version(&conn).expect("version 0"), 0);

        let v1 = run_migrations(&mut conn).expect("migrate v1");
        assert_eq!(v1, CURRENT_SCHEMA_VERSION);
        assert_eq!(get_schema_version(&conn).expect("version 1"), 1);

        // Re-running migrations must be a safe no-op.
        let v1_again = run_migrations(&mut conn).expect("idempotent migrate");
        assert_eq!(v1_again, CURRENT_SCHEMA_VERSION);

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unsupported_future_schema_version_without_modifying_db() {
        let dir = unique_temp_dir("future");
        let db_path = dir.join(DATABASE_FILE_NAME);
        let (mut conn, _) = open_connection(&db_path).expect("open db");

        conn.pragma_update(None, "user_version", 999u32)
            .expect("set future version");

        let err = run_migrations(&mut conn);
        assert!(matches!(err, Err(AppError::Migration(_))));
        assert_eq!(get_schema_version(&conn).expect("still 999"), 999);

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }
}
