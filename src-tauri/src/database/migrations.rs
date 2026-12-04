use rusqlite::Connection;
use tracing::info;

use crate::error::{AppError, AppResult};

/// Current SQLite schema version (`PRAGMA user_version`) for Phase 7.1.
///
/// Incremental migrations are appended without altering already-applied versions.
pub const CURRENT_SCHEMA_VERSION: u32 = 5;

struct Migration {
    version: u32,
    description: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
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
    },
    Migration {
        version: 2,
        description: "create devices, device_credentials, pairing_requests, and audit_logs tables",
        sql: "
            CREATE TABLE IF NOT EXISTS devices (
                id TEXT PRIMARY KEY,
                device_name TEXT NOT NULL,
                permission_role TEXT NOT NULL CHECK (permission_role IN ('viewer', 'controller')),
                status TEXT NOT NULL CHECK (status IN ('active', 'revoked')),
                first_seen_at INTEGER NOT NULL,
                last_seen_at INTEGER NOT NULL,
                paired_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS device_credentials (
                credential_id TEXT PRIMARY KEY,
                device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                secret_hmac TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                revoked_at INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_device_credentials_device_id
                ON device_credentials(device_id);

            CREATE TABLE IF NOT EXISTS pairing_requests (
                request_id TEXT PRIMARY KEY,
                device_id TEXT NOT NULL,
                device_name TEXT NOT NULL,
                claim_secret_hash TEXT NOT NULL,
                status TEXT NOT NULL CHECK (status IN (
                    'pending', 'approved', 'rejected', 'expired', 'claimed', 'cancelled_shutdown'
                )),
                assigned_role TEXT CHECK (assigned_role IS NULL OR assigned_role IN ('viewer', 'controller')),
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                resolved_at INTEGER,
                claimed_at INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_pairing_requests_device_id
                ON pairing_requests(device_id);

            CREATE TABLE IF NOT EXISTS audit_logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_type TEXT NOT NULL,
                actor TEXT NOT NULL,
                device_id TEXT,
                detail TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_audit_logs_created_at
                ON audit_logs(created_at);
        ",
    },
    Migration {
        version: 3,
        description: "create monitoring_history table and indexes",
        sql: "
            CREATE TABLE monitoring_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                metric_key TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT '',
                avg_value REAL,
                min_value REAL,
                max_value REAL,
                sample_count INTEGER NOT NULL DEFAULT 0,
                error_count INTEGER NOT NULL DEFAULT 0,
                bucket_secs INTEGER NOT NULL DEFAULT 10
                    CHECK (bucket_secs IN (10, 60)),
                unit TEXT,
                status TEXT NOT NULL DEFAULT 'ok'
                    CHECK (status IN ('ok', 'partial', 'error')),
                recorded_at INTEGER NOT NULL
            );

            CREATE UNIQUE INDEX idx_monitoring_unique_bucket
                ON monitoring_history(metric_key, source, bucket_secs, recorded_at);

            CREATE INDEX idx_monitoring_metric_source_time
                ON monitoring_history(metric_key, source, recorded_at);

            CREATE INDEX idx_monitoring_recorded_at
                ON monitoring_history(recorded_at);
        ",
    },
    Migration {
        version: 4,
        description: "create dashboards, dashboard_profiles, dashboard_buttons, action_configs, and action_logs tables",
        sql: "
            CREATE TABLE dashboards (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT,
                is_default INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                is_deleted INTEGER NOT NULL DEFAULT 0 CHECK (is_deleted IN (0, 1))
            );

            CREATE TABLE dashboard_profiles (
                id TEXT PRIMARY KEY,
                dashboard_id TEXT NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
                device_id TEXT REFERENCES devices(id) ON DELETE CASCADE,
                profile_type TEXT NOT NULL CHECK (profile_type IN ('shared', 'device')),
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                CHECK (
                    (profile_type = 'shared' AND device_id IS NULL)
                    OR (profile_type = 'device' AND device_id IS NOT NULL)
                )
            );

            CREATE UNIQUE INDEX idx_dashboard_profiles_shared
                ON dashboard_profiles(dashboard_id)
                WHERE profile_type = 'shared';

            CREATE UNIQUE INDEX idx_dashboard_profiles_device
                ON dashboard_profiles(dashboard_id, device_id)
                WHERE profile_type = 'device';

            CREATE TABLE dashboard_buttons (
                id TEXT PRIMARY KEY,
                dashboard_profile_id TEXT NOT NULL REFERENCES dashboard_profiles(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                icon_type TEXT NOT NULL,
                icon_value TEXT,
                background_color TEXT,
                text_color TEXT,
                width_cells INTEGER NOT NULL CHECK (width_cells IN (1, 2)),
                height_cells INTEGER NOT NULL CHECK (height_cells IN (1, 2)),
                grid_x INTEGER NOT NULL CHECK (grid_x >= 0),
                grid_y INTEGER NOT NULL CHECK (grid_y >= 0),
                show_icon INTEGER NOT NULL DEFAULT 1 CHECK (show_icon IN (0, 1)),
                show_text INTEGER NOT NULL DEFAULT 1 CHECK (show_text IN (0, 1)),
                text_size REAL,
                text_position TEXT,
                border_config TEXT,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE action_configs (
                id TEXT PRIMARY KEY,
                button_id TEXT NOT NULL UNIQUE REFERENCES dashboard_buttons(id) ON DELETE CASCADE,
                action_type TEXT NOT NULL CHECK (
                    action_type IN ('command', 'audio', 'system', 'macro', 'web', 'monitor')
                ),
                behavior_type TEXT NOT NULL CHECK (
                    behavior_type IN ('single', 'toggle', 'multi', 'display')
                ),
                configuration_json TEXT NOT NULL,
                requires_confirmation INTEGER NOT NULL DEFAULT 0 CHECK (requires_confirmation IN (0, 1)),
                enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE action_logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                execution_id TEXT NOT NULL UNIQUE,
                request_id TEXT,
                device_id TEXT REFERENCES devices(id) ON DELETE SET NULL,
                action_id TEXT,
                action_type TEXT NOT NULL,
                action_name TEXT,
                execution_status TEXT NOT NULL CHECK (
                    execution_status IN ('success', 'failed', 'rejected', 'cancelled')
                ),
                result_json TEXT,
                failure_reason TEXT,
                executed_at INTEGER NOT NULL,
                duration_ms INTEGER
            );

            CREATE UNIQUE INDEX idx_action_logs_device_request_id
                ON action_logs(device_id, request_id)
                WHERE device_id IS NOT NULL AND request_id IS NOT NULL;

            CREATE INDEX idx_action_logs_executed_at
                ON action_logs(executed_at);

            CREATE INDEX idx_action_logs_device_time
                ON action_logs(device_id, executed_at);

            CREATE INDEX idx_action_logs_status_time
                ON action_logs(execution_status, executed_at);
        ",
    },
    Migration {
        version: 5,
        description: "allow 1..=12 width_cells and height_cells on dashboard_buttons",
        sql: "
            CREATE TABLE dashboard_buttons_new (
                id TEXT PRIMARY KEY,
                dashboard_profile_id TEXT NOT NULL REFERENCES dashboard_profiles(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                icon_type TEXT NOT NULL,
                icon_value TEXT,
                background_color TEXT,
                text_color TEXT,
                width_cells INTEGER NOT NULL CHECK (width_cells BETWEEN 1 AND 12),
                height_cells INTEGER NOT NULL CHECK (height_cells BETWEEN 1 AND 12),
                grid_x INTEGER NOT NULL CHECK (grid_x >= 0),
                grid_y INTEGER NOT NULL CHECK (grid_y >= 0),
                show_icon INTEGER NOT NULL DEFAULT 1 CHECK (show_icon IN (0, 1)),
                show_text INTEGER NOT NULL DEFAULT 1 CHECK (show_text IN (0, 1)),
                text_size REAL,
                text_position TEXT,
                border_config TEXT,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            INSERT INTO dashboard_buttons_new SELECT * FROM dashboard_buttons;

            CREATE TABLE action_configs_new (
                id TEXT PRIMARY KEY,
                button_id TEXT NOT NULL UNIQUE REFERENCES dashboard_buttons_new(id) ON DELETE CASCADE,
                action_type TEXT NOT NULL CHECK (
                    action_type IN ('command', 'audio', 'system', 'macro', 'web', 'monitor')
                ),
                behavior_type TEXT NOT NULL CHECK (
                    behavior_type IN ('single', 'toggle', 'multi', 'display')
                ),
                configuration_json TEXT NOT NULL,
                requires_confirmation INTEGER NOT NULL DEFAULT 0 CHECK (requires_confirmation IN (0, 1)),
                enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            INSERT INTO action_configs_new SELECT * FROM action_configs;

            DROP TABLE action_configs;
            DROP TABLE dashboard_buttons;

            ALTER TABLE dashboard_buttons_new RENAME TO dashboard_buttons;
            ALTER TABLE action_configs_new RENAME TO action_configs;
        ",
    },
];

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
    fn runs_v1_to_v4_migrations_and_is_idempotent() {
        let dir = unique_temp_dir("idempotent");
        let db_path = dir.join(DATABASE_FILE_NAME);
        let (mut conn, _) = open_connection(&db_path).expect("open db");

        assert_eq!(get_schema_version(&conn).expect("version 0"), 0);

        let v = run_migrations(&mut conn).expect("migrate");
        assert_eq!(v, CURRENT_SCHEMA_VERSION);
        assert_eq!(
            get_schema_version(&conn).expect("current version"),
            CURRENT_SCHEMA_VERSION
        );

        // Re-running migrations must be a safe no-op.
        let v_again = run_migrations(&mut conn).expect("idempotent migrate");
        assert_eq!(v_again, CURRENT_SCHEMA_VERSION);

        // Enforce CHECK constraint: remote 'admin' role must be rejected by SQLite.
        let admin_insert = conn.execute(
            "INSERT INTO devices (id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at)
             VALUES ('dev-1', 'Bad', 'admin', 'active', 1, 1, 1)",
            [],
        );
        assert!(admin_insert.is_err());

        // Enforce CHECK constraints on monitoring_history (bucket_secs & status).
        assert!(conn
            .execute(
                "INSERT INTO monitoring_history (metric_key, bucket_secs, status, recorded_at)
                 VALUES ('cpu.usage', 15, 'ok', 1000)",
                [],
            )
            .is_err());
        assert!(conn
            .execute(
                "INSERT INTO monitoring_history (metric_key, bucket_secs, status, recorded_at)
                 VALUES ('cpu.usage', 10, 'bogus', 1000)",
                [],
            )
            .is_err());

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upgrades_from_v1_and_v2_preserving_existing_data() {
        let dir = unique_temp_dir("upgrade-preserve");
        let db_path = dir.join(DATABASE_FILE_NAME);
        let (mut conn, _) = open_connection(&db_path).expect("open db");

        // Apply v1 only and insert v1 data.
        conn.execute_batch(MIGRATIONS[0].sql).expect("apply v1");
        conn.pragma_update(None, "user_version", 1u32).expect("v1");
        conn.execute(
            "INSERT INTO app_settings (key, value, value_type, updated_at)
             VALUES ('application_language', 'tr', 'string', 1000)",
            [],
        )
        .expect("insert setting");

        // Upgrade v1 -> v4.
        let ver = run_migrations(&mut conn).expect("v1->v4");
        assert_eq!(ver, CURRENT_SCHEMA_VERSION);
        let lang: String = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'application_language'",
                [],
                |r| r.get(0),
            )
            .expect("setting preserved");
        assert_eq!(lang, "tr");

        // Also verify v2 -> v4 preserves devices.
        let dir2 = unique_temp_dir("upgrade-v2");
        let db2_path = dir2.join(DATABASE_FILE_NAME);
        let (mut conn2, _) = open_connection(&db2_path).expect("open db2");
        conn2.execute_batch(MIGRATIONS[0].sql).expect("v1");
        conn2.execute_batch(MIGRATIONS[1].sql).expect("v2");
        conn2.pragma_update(None, "user_version", 2u32).expect("v2");
        conn2
            .execute(
                "INSERT INTO devices (id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at)
                 VALUES ('dev-keep', 'Phone', 'viewer', 'active', 1, 2, 3)",
                [],
            )
            .expect("insert dev");

        let ver2 = run_migrations(&mut conn2).expect("v2->v4");
        assert_eq!(ver2, CURRENT_SCHEMA_VERSION);
        let dev_name: String = conn2
            .query_row(
                "SELECT device_name FROM devices WHERE id = 'dev-keep'",
                [],
                |r| r.get(0),
            )
            .expect("device preserved");
        assert_eq!(dev_name, "Phone");

        // Verify v3 -> v4 preserves monitoring_history and enforces v4 CHECKs.
        let dir3 = unique_temp_dir("upgrade-v3");
        let db3_path = dir3.join(DATABASE_FILE_NAME);
        let (mut conn3, _) = open_connection(&db3_path).expect("open db3");
        conn3.execute_batch(MIGRATIONS[0].sql).expect("v1");
        conn3.execute_batch(MIGRATIONS[1].sql).expect("v2");
        conn3.execute_batch(MIGRATIONS[2].sql).expect("v3");
        conn3.pragma_update(None, "user_version", 3u32).expect("v3");
        conn3
            .execute(
                "INSERT INTO monitoring_history (metric_key, avg_value, min_value, max_value, sample_count, error_count, bucket_secs, status, recorded_at)
                 VALUES ('cpu.usage', 42.0, 40.0, 44.0, 10, 0, 10, 'ok', 10000)",
                [],
            )
            .expect("insert v3 monitoring");

        let ver3 = run_migrations(&mut conn3).expect("v3->v4");
        assert_eq!(ver3, CURRENT_SCHEMA_VERSION);
        let hist_avg: f64 = conn3
            .query_row(
                "SELECT avg_value FROM monitoring_history WHERE recorded_at = 10000",
                [],
                |r| r.get(0),
            )
            .expect("v3 history preserved");
        assert_eq!(hist_avg, 42.0);

        drop(conn);
        drop(conn2);
        drop(conn3);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
        let _ = fs::remove_dir_all(&dir3);
    }

    #[test]
    fn rejects_corrupted_preexisting_table_and_rolls_back_cleanly() {
        let dir = unique_temp_dir("rollback-v3");
        let db_path = dir.join(DATABASE_FILE_NAME);
        let (mut conn, _) = open_connection(&db_path).expect("open db");

        conn.execute_batch(MIGRATIONS[0].sql).expect("v1");
        conn.execute_batch(MIGRATIONS[1].sql).expect("v2");
        conn.pragma_update(None, "user_version", 2u32).expect("v2");

        // Simulate a broken/incompatible pre-existing monitoring_history table.
        conn.execute_batch("CREATE TABLE monitoring_history (id INTEGER PRIMARY KEY);")
            .expect("corrupt table");

        let err = run_migrations(&mut conn);
        assert!(matches!(err, Err(AppError::Migration(_))));
        // Version MUST remain 2 (rolled back, not silently accepted).
        assert_eq!(get_schema_version(&conn).expect("still v2"), 2);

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
