//! Parameterized SQLite repository for `devices`, `device_credentials`,
//! `pairing_requests`, and `audit_logs`.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DeviceRecord {
    pub id: String,
    pub device_name: String,
    pub permission_role: String,
    pub status: String,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub paired_at: i64,
}

#[derive(Debug, Clone)]
pub struct CredentialLookup {
    pub credential_id: String,
    pub device_id: String,
    pub secret_hmac: String,
    pub credential_revoked_at: Option<i64>,
    pub device_role: String,
    pub device_status: String,
}

pub fn upsert_active_device(conn: &Connection, rec: &DeviceRecord) -> AppResult<()> {
    conn.execute(
        "INSERT INTO devices (id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
            device_name = excluded.device_name,
            permission_role = excluded.permission_role,
            status = excluded.status,
            last_seen_at = excluded.last_seen_at,
            paired_at = excluded.paired_at",
        params![
            rec.id,
            rec.device_name,
            rec.permission_role,
            rec.status,
            rec.first_seen_at,
            rec.last_seen_at,
            rec.paired_at,
        ],
    )
    .map_err(|err| AppError::Database(format!("failed to upsert device '{}': {err}", rec.id)))?;
    Ok(())
}

pub fn insert_credential(
    conn: &Connection,
    credential_id: &str,
    device_id: &str,
    secret_hmac: &str,
    created_at: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO device_credentials (credential_id, device_id, secret_hmac, created_at, revoked_at)
         VALUES (?1, ?2, ?3, ?4, NULL)",
        params![credential_id, device_id, secret_hmac, created_at],
    )
    .map_err(|err| AppError::Database(format!("failed to insert credential: {err}")))?;
    Ok(())
}

pub fn find_credential(
    conn: &Connection,
    credential_id: &str,
) -> AppResult<Option<CredentialLookup>> {
    conn.query_row(
        "SELECT c.credential_id, c.device_id, c.secret_hmac, c.revoked_at,
                d.permission_role, d.status
         FROM device_credentials c
         INNER JOIN devices d ON d.id = c.device_id
         WHERE c.credential_id = ?1",
        params![credential_id],
        |row| {
            Ok(CredentialLookup {
                credential_id: row.get(0)?,
                device_id: row.get(1)?,
                secret_hmac: row.get(2)?,
                credential_revoked_at: row.get(3)?,
                device_role: row.get(4)?,
                device_status: row.get(5)?,
            })
        },
    )
    .optional()
    .map_err(|err| AppError::Database(format!("failed to query credential: {err}")))
}

pub fn touch_device_last_seen(conn: &Connection, device_id: &str, now_ms: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE devices SET last_seen_at = ?1 WHERE id = ?2",
        params![now_ms, device_id],
    )
    .map_err(|err| AppError::Database(format!("failed to update last_seen_at: {err}")))?;
    Ok(())
}

pub fn list_devices(conn: &Connection) -> AppResult<Vec<DeviceRecord>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at
             FROM devices
             ORDER BY paired_at DESC",
        )
        .map_err(|err| AppError::Database(format!("failed to prepare devices query: {err}")))?;

    let rows = stmt
        .query_map([], |row| {
            Ok(DeviceRecord {
                id: row.get(0)?,
                device_name: row.get(1)?,
                permission_role: row.get(2)?,
                status: row.get(3)?,
                first_seen_at: row.get(4)?,
                last_seen_at: row.get(5)?,
                paired_at: row.get(6)?,
            })
        })
        .map_err(|err| AppError::Database(format!("failed to query devices: {err}")))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|err| AppError::Database(format!("device row decode: {err}")))?);
    }
    Ok(out)
}

pub fn revoke_device_and_credentials(
    conn: &mut Connection,
    device_id: &str,
    now_ms: i64,
) -> AppResult<bool> {
    let tx = conn
        .transaction()
        .map_err(|err| AppError::Database(format!("failed to start revoke tx: {err}")))?;

    let updated = tx
        .execute(
            "UPDATE devices SET status = 'revoked', last_seen_at = ?1 WHERE id = ?2",
            params![now_ms, device_id],
        )
        .map_err(|err| AppError::Database(format!("failed to revoke device: {err}")))?;

    tx.execute(
        "UPDATE device_credentials SET revoked_at = COALESCE(revoked_at, ?1) WHERE device_id = ?2",
        params![now_ms, device_id],
    )
    .map_err(|err| AppError::Database(format!("failed to revoke credentials: {err}")))?;

    tx.commit()
        .map_err(|err| AppError::Database(format!("failed to commit revoke tx: {err}")))?;

    Ok(updated > 0)
}

pub fn delete_device_and_credentials(
    conn: &mut Connection,
    device_id: &str,
) -> AppResult<bool> {
    let tx = conn
        .transaction()
        .map_err(|err| AppError::Database(format!("failed to start delete device tx: {err}")))?;

    tx.execute(
        "DELETE FROM device_credentials WHERE device_id = ?1",
        params![device_id],
    )
    .map_err(|err| AppError::Database(format!("failed to delete device credentials: {err}")))?;

    let deleted = tx
        .execute("DELETE FROM devices WHERE id = ?1", params![device_id])
        .map_err(|err| AppError::Database(format!("failed to delete device: {err}")))?;

    tx.commit()
        .map_err(|err| AppError::Database(format!("failed to commit delete device tx: {err}")))?;

    Ok(deleted > 0)
}

#[allow(clippy::too_many_arguments)]
pub fn record_pairing_request(
    conn: &Connection,
    request_id: &str,
    device_id: &str,
    device_name: &str,
    claim_secret_hash: &str,
    status: &str,
    assigned_role: Option<&str>,
    created_at: i64,
    expires_at: i64,
    resolved_at: Option<i64>,
    claimed_at: Option<i64>,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO pairing_requests (
            request_id, device_id, device_name, claim_secret_hash, status,
            assigned_role, created_at, expires_at, resolved_at, claimed_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(request_id) DO UPDATE SET
            status = excluded.status,
            assigned_role = excluded.assigned_role,
            resolved_at = excluded.resolved_at,
            claimed_at = excluded.claimed_at",
        params![
            request_id,
            device_id,
            device_name,
            claim_secret_hash,
            status,
            assigned_role,
            created_at,
            expires_at,
            resolved_at,
            claimed_at,
        ],
    )
    .map_err(|err| AppError::Database(format!("failed to record pairing_request: {err}")))?;
    Ok(())
}

pub fn insert_audit_log(
    conn: &Connection,
    event_type: &str,
    actor: &str,
    device_id: Option<&str>,
    detail: &str,
    created_at: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO audit_logs (event_type, actor, device_id, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![event_type, actor, device_id, detail, created_at],
    )
    .map_err(|err| AppError::Database(format!("failed to insert audit_log: {err}")))?;
    Ok(())
}

pub fn count_audit_logs_by_event(conn: &Connection, event_type: &str) -> AppResult<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM audit_logs WHERE event_type = ?1",
        params![event_type],
        |row| row.get(0),
    )
    .map_err(|err| AppError::Database(format!("failed to count audit_logs: {err}")))
}
