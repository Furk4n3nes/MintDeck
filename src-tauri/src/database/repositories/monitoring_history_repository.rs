//! Parameterized SQLite repository for `monitoring_history` (Phase 6.1).
//!
//! Responsibilities:
//! - Validated, transactional batch insert/upsert (`idx_monitoring_unique_bucket`)
//! - Atomic, idempotent 10s -> 60s roll-up with `sample_count`-weighted `AVG`,
//!   `MIN`, `MAX`, and status aggregation inside a single transaction
//! - Controlled batch retention cleanup (5,000 rows per batch) with cancellation
//!   check and trailing `PRAGMA wal_checkpoint(PASSIVE)`
//! - Indexed range/bucket queries and split 24h (10s) / >24h (60s) history queries
//! - Deterministic source discovery per `metric_key`

use rusqlite::{params, Connection};

use crate::error::{AppError, AppResult};

/// Default batch size for retention deletion so WAL never bloats or locks readers.
pub const RETENTION_BATCH_SIZE: usize = 5_000;

/// Bucket quality status persisted in `monitoring_history.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryBucketStatus {
    Ok,
    Partial,
    Error,
}

impl HistoryBucketStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Partial => "partial",
            Self::Error => "error",
        }
    }

    pub fn parse_strict(raw: &str) -> AppResult<Self> {
        match raw {
            "ok" => Ok(Self::Ok),
            "partial" => Ok(Self::Partial),
            "error" => Ok(Self::Error),
            other => Err(AppError::Validation(format!(
                "invalid monitoring_history status '{other}'"
            ))),
        }
    }
}

/// Validated input record for batch inserting/upserting into `monitoring_history`.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRecordInput {
    pub metric_key: String,
    pub source: String,
    pub avg_value: Option<f64>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub sample_count: i64,
    pub error_count: i64,
    pub bucket_secs: i64,
    pub unit: Option<String>,
    pub status: HistoryBucketStatus,
    pub recorded_at: i64,
}

impl HistoryRecordInput {
    /// Validates all fields and numeric/status invariants before SQL execution.
    pub fn validate(&self) -> AppResult<()> {
        let key = self.metric_key.trim();
        if key.is_empty() || key.len() > 64 || key.chars().any(|c| c.is_control()) {
            return Err(AppError::Validation(
                "metric_key must be 1..=64 printable characters".to_string(),
            ));
        }

        if self.source.len() > 64 || self.source.chars().any(|c| c.is_control()) {
            return Err(AppError::Validation(
                "source must be <= 64 printable characters".to_string(),
            ));
        }

        if self.bucket_secs != 10 && self.bucket_secs != 60 {
            return Err(AppError::Validation(format!(
                "bucket_secs must be 10 or 60, got {}",
                self.bucket_secs
            )));
        }

        if self.sample_count < 0 || self.error_count < 0 {
            return Err(AppError::Validation(
                "sample_count and error_count must be non-negative".to_string(),
            ));
        }

        if self.sample_count == 0 && self.error_count == 0 {
            return Err(AppError::Validation(
                "cannot persist an empty bucket with sample_count=0 and error_count=0".to_string(),
            ));
        }

        let expected_status = derive_bucket_status(self.sample_count, self.error_count);
        if self.status != expected_status {
            return Err(AppError::Validation(format!(
                "status '{}' does not match sample_count={} and error_count={}",
                self.status.as_str(),
                self.sample_count,
                self.error_count
            )));
        }

        if self.sample_count == 0 {
            if self.avg_value.is_some() || self.min_value.is_some() || self.max_value.is_some() {
                return Err(AppError::Validation(
                    "avg_value, min_value, and max_value must be NULL when sample_count=0"
                        .to_string(),
                ));
            }
        } else {
            let (Some(avg), Some(min), Some(max)) =
                (self.avg_value, self.min_value, self.max_value)
            else {
                return Err(AppError::Validation(
                    "avg_value, min_value, and max_value are required when sample_count > 0"
                        .to_string(),
                ));
            };
            if !avg.is_finite() || !min.is_finite() || !max.is_finite() {
                return Err(AppError::Validation(
                    "avg_value, min_value, and max_value must be finite numbers".to_string(),
                ));
            }
            if min > avg + 1e-9 || avg > max + 1e-9 || min > max {
                return Err(AppError::Validation(format!(
                    "inconsistent min/avg/max values: min={min}, avg={avg}, max={max}"
                )));
            }
        }

        Ok(())
    }
}

/// Output row returned by history range/split queries.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryPoint {
    pub metric_key: String,
    pub source: String,
    pub avg_value: Option<f64>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub sample_count: i64,
    pub error_count: i64,
    pub bucket_secs: i64,
    pub unit: Option<String>,
    pub status: HistoryBucketStatus,
    pub recorded_at: i64,
}

/// Discovered `(metric_key, source, unit)` descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSource {
    pub metric_key: String,
    pub source: String,
    pub unit: Option<String>,
}

/// Summary returned by [`rollup_10s_to_60s`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollupReport {
    pub buckets_upserted: usize,
    pub source_rows_deleted: usize,
}

/// Summary returned by [`run_retention_cleanup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionReport {
    pub rows_deleted: usize,
    pub batches_executed: usize,
    pub cancelled: bool,
}

pub fn derive_bucket_status(sample_count: i64, error_count: i64) -> HistoryBucketStatus {
    if sample_count > 0 && error_count > 0 {
        HistoryBucketStatus::Partial
    } else if sample_count == 0 && error_count > 0 {
        HistoryBucketStatus::Error
    } else {
        HistoryBucketStatus::Ok
    }
}

/// Validates and upserts a batch of `monitoring_history` rows in one transaction.
///
/// Any validation or SQL failure rolls back the entire transaction cleanly.
pub fn upsert_batch(conn: &mut Connection, records: &[HistoryRecordInput]) -> AppResult<usize> {
    if records.is_empty() {
        return Ok(0);
    }

    for rec in records {
        rec.validate()?;
    }

    let tx = conn.transaction().map_err(|err| {
        AppError::Database(format!(
            "failed to start monitoring_history batch tx: {err}"
        ))
    })?;

    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO monitoring_history (
                    metric_key, source, avg_value, min_value, max_value,
                    sample_count, error_count, bucket_secs, unit, status, recorded_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(metric_key, source, bucket_secs, recorded_at) DO UPDATE SET
                    avg_value = excluded.avg_value,
                    min_value = excluded.min_value,
                    max_value = excluded.max_value,
                    sample_count = excluded.sample_count,
                    error_count = excluded.error_count,
                    unit = COALESCE(excluded.unit, monitoring_history.unit),
                    status = excluded.status",
            )
            .map_err(|err| {
                AppError::Database(format!("failed to prepare history upsert stmt: {err}"))
            })?;

        for rec in records {
            stmt.execute(params![
                rec.metric_key.trim(),
                rec.source,
                rec.avg_value,
                rec.min_value,
                rec.max_value,
                rec.sample_count,
                rec.error_count,
                rec.bucket_secs,
                rec.unit,
                rec.status.as_str(),
                rec.recorded_at,
            ])
            .map_err(|err| {
                AppError::Database(format!("failed to upsert monitoring_history row: {err}"))
            })?;
        }
    }

    tx.commit().map_err(|err| {
        AppError::Database(format!(
            "failed to commit monitoring_history batch tx: {err}"
        ))
    })?;

    Ok(records.len())
}

/// Atomically rolls up `bucket_secs = 10` records older than `cutoff_24h_ms`
/// (aligned to 60s boundary) into `bucket_secs = 60` summaries using
/// `sample_count`-weighted `AVG`, `MIN`, `MAX`, and summed counters.
///
/// Idempotent: if executed again on the same data or after a prior crash,
/// `ON CONFLICT DO UPDATE` produces identical 60s summaries and only deletes
/// `bucket_secs = 10` source rows after all 60s upserts succeed inside the
/// same transaction.
pub fn rollup_10s_to_60s(conn: &mut Connection, cutoff_24h_ms: i64) -> AppResult<RollupReport> {
    let aligned_cutoff = cutoff_24h_ms.div_euclid(60_000) * 60_000;

    let tx = conn
        .transaction()
        .map_err(|err| AppError::Database(format!("failed to start rollup tx: {err}")))?;

    let mut aggregated = Vec::new();
    {
        let mut sel = tx
            .prepare(
                "SELECT
                    metric_key,
                    source,
                    (recorded_at / 60000) * 60000 AS bucket_60,
                    SUM(sample_count) AS total_samples,
                    SUM(error_count) AS total_errors,
                    SUM(CASE WHEN sample_count > 0 AND avg_value IS NOT NULL
                             THEN avg_value * sample_count ELSE 0.0 END) AS weighted_sum,
                    MIN(CASE WHEN sample_count > 0 THEN min_value ELSE NULL END) AS min_val,
                    MAX(CASE WHEN sample_count > 0 THEN max_value ELSE NULL END) AS max_val,
                    MAX(unit) AS unit_val
                 FROM monitoring_history
                 WHERE bucket_secs = 10 AND recorded_at < ?1
                 GROUP BY metric_key, source, bucket_60
                 ORDER BY metric_key ASC, source ASC, bucket_60 ASC",
            )
            .map_err(|err| AppError::Database(format!("failed to prepare rollup query: {err}")))?;

        let rows = sel
            .query_map(params![aligned_cutoff], |row| {
                let metric_key: String = row.get(0)?;
                let source: String = row.get(1)?;
                let bucket_60: i64 = row.get(2)?;
                let total_samples: i64 = row.get(3)?;
                let total_errors: i64 = row.get(4)?;
                let weighted_sum: f64 = row.get(5)?;
                let min_val: Option<f64> = row.get(6)?;
                let max_val: Option<f64> = row.get(7)?;
                let unit_val: Option<String> = row.get(8)?;
                Ok((
                    metric_key,
                    source,
                    bucket_60,
                    total_samples,
                    total_errors,
                    weighted_sum,
                    min_val,
                    max_val,
                    unit_val,
                ))
            })
            .map_err(|err| AppError::Database(format!("rollup aggregation query failed: {err}")))?;

        for item in rows {
            let (
                metric_key,
                source,
                bucket_60,
                total_samples,
                total_errors,
                weighted_sum,
                min_val,
                max_val,
                unit_val,
            ) = item.map_err(|err| AppError::Database(format!("rollup row decode: {err}")))?;

            if total_samples == 0 && total_errors == 0 {
                continue;
            }

            let status = derive_bucket_status(total_samples, total_errors);
            let (avg_out, min_out, max_out) = if total_samples > 0 {
                (Some(weighted_sum / total_samples as f64), min_val, max_val)
            } else {
                (None, None, None)
            };

            aggregated.push(HistoryRecordInput {
                metric_key,
                source,
                avg_value: avg_out,
                min_value: min_out,
                max_value: max_out,
                sample_count: total_samples,
                error_count: total_errors,
                bucket_secs: 60,
                unit: unit_val,
                status,
                recorded_at: bucket_60,
            });
        }
    }

    let buckets_upserted = aggregated.len();
    if !aggregated.is_empty() {
        let mut ups = tx
            .prepare(
                "INSERT INTO monitoring_history (
                    metric_key, source, avg_value, min_value, max_value,
                    sample_count, error_count, bucket_secs, unit, status, recorded_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 60, ?8, ?9, ?10)
                 ON CONFLICT(metric_key, source, bucket_secs, recorded_at) DO UPDATE SET
                    avg_value = excluded.avg_value,
                    min_value = excluded.min_value,
                    max_value = excluded.max_value,
                    sample_count = excluded.sample_count,
                    error_count = excluded.error_count,
                    unit = COALESCE(excluded.unit, monitoring_history.unit),
                    status = excluded.status",
            )
            .map_err(|err| AppError::Database(format!("failed to prepare rollup upsert: {err}")))?;

        for rec in &aggregated {
            ups.execute(params![
                rec.metric_key,
                rec.source,
                rec.avg_value,
                rec.min_value,
                rec.max_value,
                rec.sample_count,
                rec.error_count,
                rec.unit,
                rec.status.as_str(),
                rec.recorded_at,
            ])
            .map_err(|err| AppError::Database(format!("rollup upsert failed: {err}")))?;
        }
    }

    let source_rows_deleted = tx
        .execute(
            "DELETE FROM monitoring_history WHERE bucket_secs = 10 AND recorded_at < ?1",
            params![aligned_cutoff],
        )
        .map_err(|err| AppError::Database(format!("failed to delete rolled-up 10s rows: {err}")))?;

    tx.commit()
        .map_err(|err| AppError::Database(format!("failed to commit rollup tx: {err}")))?;

    Ok(RollupReport {
        buckets_upserted,
        source_rows_deleted,
    })
}

/// Deletes at most `batch_limit` expired rows (`recorded_at < cutoff_ms`) in
/// a short transaction.
pub fn delete_expired_batch(
    conn: &mut Connection,
    cutoff_ms: i64,
    batch_limit: usize,
) -> AppResult<usize> {
    if batch_limit == 0 {
        return Ok(0);
    }

    let tx = conn
        .transaction()
        .map_err(|err| AppError::Database(format!("failed to start retention tx: {err}")))?;

    let deleted = tx
        .execute(
            "DELETE FROM monitoring_history
             WHERE id IN (
                 SELECT id FROM monitoring_history
                 WHERE recorded_at < ?1
                 ORDER BY recorded_at ASC
                 LIMIT ?2
             )",
            params![cutoff_ms, i64::try_from(batch_limit).unwrap_or(5_000)],
        )
        .map_err(|err| AppError::Database(format!("retention batch delete failed: {err}")))?;

    tx.commit()
        .map_err(|err| AppError::Database(format!("failed to commit retention tx: {err}")))?;

    Ok(deleted)
}

/// Runs looped batch retention deletion (`batch_limit` rows per transaction),
/// checking `should_cancel()` after each batch, and finishes with a
/// `PRAGMA wal_checkpoint(PASSIVE)`.
pub fn run_retention_cleanup<F>(
    conn: &mut Connection,
    cutoff_ms: i64,
    batch_limit: usize,
    should_cancel: F,
) -> AppResult<RetentionReport>
where
    F: Fn() -> bool,
{
    if batch_limit == 0 {
        return Ok(RetentionReport {
            rows_deleted: 0,
            batches_executed: 0,
            cancelled: false,
        });
    }

    let mut rows_deleted = 0usize;
    let mut batches_executed = 0usize;
    let mut cancelled = false;

    loop {
        if should_cancel() {
            cancelled = true;
            break;
        }

        let deleted = delete_expired_batch(conn, cutoff_ms, batch_limit)?;
        batches_executed += 1;
        rows_deleted += deleted;

        if deleted < batch_limit {
            break;
        }
        if should_cancel() {
            cancelled = true;
            break;
        }
    }

    conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);")
        .map_err(|err| AppError::Database(format!("PASSIVE wal_checkpoint failed: {err}")))?;

    Ok(RetentionReport {
        rows_deleted,
        batches_executed,
        cancelled,
    })
}

/// Queries `monitoring_history` for a specific `metric_key`, `source`, and
/// `bucket_secs` within `[from_ms, to_ms]` (or `[from_ms, to_ms)` when
/// `to_inclusive == false`), ordered by `recorded_at ASC`.
pub fn query_bucket_range(
    conn: &Connection,
    metric_key: &str,
    source: &str,
    bucket_secs: i64,
    from_ms: i64,
    to_ms: i64,
    to_inclusive: bool,
) -> AppResult<Vec<HistoryPoint>> {
    let sql = if to_inclusive {
        "SELECT metric_key, source, avg_value, min_value, max_value,
                sample_count, error_count, bucket_secs, unit, status, recorded_at
         FROM monitoring_history
         WHERE metric_key = ?1
           AND source = ?2
           AND bucket_secs = ?3
           AND recorded_at >= ?4
           AND recorded_at <= ?5
         ORDER BY recorded_at ASC"
    } else {
        "SELECT metric_key, source, avg_value, min_value, max_value,
                sample_count, error_count, bucket_secs, unit, status, recorded_at
         FROM monitoring_history
         WHERE metric_key = ?1
           AND source = ?2
           AND bucket_secs = ?3
           AND recorded_at >= ?4
           AND recorded_at < ?5
         ORDER BY recorded_at ASC"
    };

    let mut stmt = conn
        .prepare(sql)
        .map_err(|err| AppError::Database(format!("failed to prepare history query: {err}")))?;

    let rows = stmt
        .query_map(
            params![metric_key, source, bucket_secs, from_ms, to_ms],
            decode_history_point,
        )
        .map_err(|err| AppError::Database(format!("history query failed: {err}")))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|err| AppError::Database(format!("history row decode: {err}")))?);
    }
    Ok(out)
}

/// Queries `bucket_secs = 10` rows in `[from_ms, to_ms]` (or `[from_ms, to_ms)`
/// when `to_inclusive == false`) **only** for minutes where no `bucket_secs = 60`
/// summary exists for the same `(metric_key, source)`.
fn query_unrolled_10s_range(
    conn: &Connection,
    metric_key: &str,
    source: &str,
    from_ms: i64,
    to_ms: i64,
    to_inclusive: bool,
) -> AppResult<Vec<HistoryPoint>> {
    let sql = if to_inclusive {
        "SELECT metric_key, source, avg_value, min_value, max_value,
                sample_count, error_count, bucket_secs, unit, status, recorded_at
         FROM monitoring_history
         WHERE metric_key = ?1
           AND source = ?2
           AND bucket_secs = 10
           AND recorded_at >= ?3
           AND recorded_at <= ?4
           AND NOT EXISTS (
               SELECT 1 FROM monitoring_history AS h60
               WHERE h60.metric_key = monitoring_history.metric_key
                 AND h60.source = monitoring_history.source
                 AND h60.bucket_secs = 60
                 AND h60.recorded_at = (monitoring_history.recorded_at / 60000) * 60000
           )
         ORDER BY recorded_at ASC"
    } else {
        "SELECT metric_key, source, avg_value, min_value, max_value,
                sample_count, error_count, bucket_secs, unit, status, recorded_at
         FROM monitoring_history
         WHERE metric_key = ?1
           AND source = ?2
           AND bucket_secs = 10
           AND recorded_at >= ?3
           AND recorded_at < ?4
           AND NOT EXISTS (
               SELECT 1 FROM monitoring_history AS h60
               WHERE h60.metric_key = monitoring_history.metric_key
                 AND h60.source = monitoring_history.source
                 AND h60.bucket_secs = 60
                 AND h60.recorded_at = (monitoring_history.recorded_at / 60000) * 60000
           )
         ORDER BY recorded_at ASC"
    };

    let mut stmt = conn.prepare(sql).map_err(|err| {
        AppError::Database(format!("failed to prepare unrolled 10s query: {err}"))
    })?;

    let rows = stmt
        .query_map(
            params![metric_key, source, from_ms, to_ms],
            decode_history_point,
        )
        .map_err(|err| AppError::Database(format!("unrolled 10s query failed: {err}")))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|err| AppError::Database(format!("history row decode: {err}")))?);
    }
    Ok(out)
}

/// Queries `[from_ms, to_ms]` seamlessly across the 24-hour boundary:
/// - `[from_ms, min(to_ms, cutoff_24h_ms))`: uses `bucket_secs = 60` summaries
///   for rolled-up minutes, and falls back per-`(metric_key, source, minute)` to
///   `bucket_secs = 10` for minutes not yet rolled up (never returning both).
/// - `[max(from_ms, cutoff_24h_ms), to_ms]`: uses `bucket_secs = 10` records.
///
/// Guarantees chronological ordering (`recorded_at ASC`), per-source
/// independence, zero overlap at `cutoff_24h_ms`, and zero data gaps during
/// delayed roll-up.
pub fn query_split_history(
    conn: &Connection,
    metric_key: &str,
    source: &str,
    from_ms: i64,
    to_ms: i64,
    cutoff_24h_ms: i64,
) -> AppResult<Vec<HistoryPoint>> {
    if from_ms > to_ms {
        return Ok(Vec::new());
    }

    let aligned_cutoff = cutoff_24h_ms.div_euclid(60_000) * 60_000;
    let mut out = Vec::new();

    if from_ms < aligned_cutoff {
        let older_to = to_ms.min(aligned_cutoff);
        let inclusive = to_ms < aligned_cutoff;

        let mut older_60 =
            query_bucket_range(conn, metric_key, source, 60, from_ms, older_to, inclusive)?;
        let unrolled_10 =
            query_unrolled_10s_range(conn, metric_key, source, from_ms, older_to, inclusive)?;

        if unrolled_10.is_empty() {
            out.extend(older_60);
        } else if older_60.is_empty() {
            out.extend(unrolled_10);
        } else {
            older_60.extend(unrolled_10);
            older_60.sort_by_key(|p| p.recorded_at);
            out.extend(older_60);
        }
    }

    if to_ms >= aligned_cutoff {
        let recent_from = from_ms.max(aligned_cutoff);
        let recent = query_bucket_range(conn, metric_key, source, 10, recent_from, to_ms, true)?;
        out.extend(recent);
    }

    Ok(out)
}

/// Discovers distinct `(metric_key, source, unit)` combinations available for
/// `metric_key` within `[from_ms, to_ms]`, sorted deterministically by `source ASC`.
pub fn discover_sources(
    conn: &Connection,
    metric_key: &str,
    from_ms: i64,
    to_ms: i64,
) -> AppResult<Vec<DiscoveredSource>> {
    let mut stmt = conn
        .prepare(
            "SELECT metric_key, source, MAX(unit) AS unit_val
             FROM monitoring_history
             WHERE metric_key = ?1
               AND recorded_at >= ?2
               AND recorded_at <= ?3
             GROUP BY metric_key, source
             ORDER BY source ASC",
        )
        .map_err(|err| AppError::Database(format!("failed to prepare source discovery: {err}")))?;

    let rows = stmt
        .query_map(params![metric_key, from_ms, to_ms], |row| {
            Ok(DiscoveredSource {
                metric_key: row.get(0)?,
                source: row.get(1)?,
                unit: row.get(2)?,
            })
        })
        .map_err(|err| AppError::Database(format!("source discovery failed: {err}")))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|err| AppError::Database(format!("source row decode: {err}")))?);
    }
    Ok(out)
}

fn decode_history_point(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryPoint> {
    let status_str: String = row.get(9)?;
    let status = HistoryBucketStatus::parse_strict(&status_str).map_err(|_| {
        rusqlite::Error::InvalidColumnType(9, "status".to_string(), rusqlite::types::Type::Text)
    })?;

    Ok(HistoryPoint {
        metric_key: row.get(0)?,
        source: row.get(1)?,
        avg_value: row.get(2)?,
        min_value: row.get(3)?,
        max_value: row.get(4)?,
        sample_count: row.get(5)?,
        error_count: row.get(6)?,
        bucket_secs: row.get(7)?,
        unit: row.get(8)?,
        status,
        recorded_at: row.get(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::DATABASE_FILE_NAME;
    use crate::database::Database;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-hist-repo-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn ok_row(metric: &str, source: &str, val: f64, ts: i64) -> HistoryRecordInput {
        HistoryRecordInput {
            metric_key: metric.to_string(),
            source: source.to_string(),
            avg_value: Some(val),
            min_value: Some(val - 1.0),
            max_value: Some(val + 1.0),
            sample_count: 10,
            error_count: 0,
            bucket_secs: 10,
            unit: Some("%".to_string()),
            status: HistoryBucketStatus::Ok,
            recorded_at: ts,
        }
    }

    #[test]
    fn batch_insert_upsert_validation_and_rollback() {
        let dir = unique_temp_dir("upsert");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        // 1. Single & multi-row batch insert.
        let inserted = db
            .with_connection(|c| {
                upsert_batch(
                    c,
                    &[
                        ok_row("cpu.usage", "", 25.0, 10_000),
                        ok_row("cpu.usage", "", 35.0, 20_000),
                    ],
                )
            })
            .expect("batch insert");
        assert_eq!(inserted, 2);

        // 2. Re-upsert same bucket updates values idempotently without duplicate row.
        db.with_connection(|c| upsert_batch(c, &[ok_row("cpu.usage", "", 42.0, 10_000)]))
            .expect("re-upsert");
        let rows = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 10, 0, 30_000, true))
            .expect("query");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].avg_value, Some(42.0));

        // 3. Invalid inputs (bucket_secs, negative counts, inconsistent status, non-null on error) rejected.
        let mut bad_bucket = ok_row("cpu.usage", "", 10.0, 30_000);
        bad_bucket.bucket_secs = 15;
        assert!(bad_bucket.validate().is_err());

        let mut neg_err = ok_row("cpu.usage", "", 10.0, 30_000);
        neg_err.error_count = -1;
        assert!(neg_err.validate().is_err());

        let mut bad_err_vals = ok_row("cpu.usage", "", 10.0, 30_000);
        bad_err_vals.sample_count = 0;
        bad_err_vals.error_count = 2;
        bad_err_vals.status = HistoryBucketStatus::Error;
        assert!(bad_err_vals.validate().is_err()); // avg/min/max must be None when sample_count=0

        // 4. Failed batch (row 1 valid, row 2 invalid) rolls back completely (atomic).
        let rollback_res = db.with_connection(|c| {
            upsert_batch(
                c,
                &[ok_row("cpu.usage", "", 99.0, 40_000), bad_bucket.clone()],
            )
        });
        assert!(rollback_res.is_err());
        let after_rb = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 10, 35_000, 50_000, true))
            .expect("query");
        assert!(after_rb.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollup_10s_to_60s_weighted_avg_min_max_partial_error_and_idempotency() {
        let dir = unique_temp_dir("rollup");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        let base_min = 60_000;
        // 6 sub-buckets in minute [60_000..120_000):
        // - 5 ok/partial buckets + 1 error-only bucket
        //   sub0: count=10, avg=10, min=5, max=15
        //   sub1: count=5, err=5 (partial), avg=40, min=30, max=50
        //   sub2: count=0, err=3 (error), avg=None
        //   Expected weighted AVG = (10*10 + 5*40) / 15 = 300 / 15 = 20.0
        //   Expected MIN = 5.0, MAX = 50.0, sample_count = 15, error_count = 8, status = Partial
        let batch = vec![
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: "".to_string(),
                avg_value: Some(10.0),
                min_value: Some(5.0),
                max_value: Some(15.0),
                sample_count: 10,
                error_count: 0,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Ok,
                recorded_at: base_min,
            },
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: "".to_string(),
                avg_value: Some(40.0),
                min_value: Some(30.0),
                max_value: Some(50.0),
                sample_count: 5,
                error_count: 5,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Partial,
                recorded_at: base_min + 10_000,
            },
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: "".to_string(),
                avg_value: None,
                min_value: None,
                max_value: None,
                sample_count: 0,
                error_count: 3,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Error,
                recorded_at: base_min + 20_000,
            },
            // Separate error-only series in minute 120_000
            HistoryRecordInput {
                metric_key: "cpu.temperature".to_string(),
                source: "".to_string(),
                avg_value: None,
                min_value: None,
                max_value: None,
                sample_count: 0,
                error_count: 4,
                bucket_secs: 10,
                unit: Some("C".to_string()),
                status: HistoryBucketStatus::Error,
                recorded_at: base_min + 60_000,
            },
        ];

        db.with_connection(|c| upsert_batch(c, &batch)).unwrap();

        let report1 = db
            .with_connection(|c| rollup_10s_to_60s(c, base_min + 120_000))
            .expect("rollup");
        assert_eq!(report1.buckets_upserted, 2);
        assert_eq!(report1.source_rows_deleted, 4);

        let r60 = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 60, 0, 200_000, true))
            .unwrap();
        assert_eq!(r60.len(), 1);
        assert!((r60[0].avg_value.unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(r60[0].min_value, Some(5.0));
        assert_eq!(r60[0].max_value, Some(50.0));
        assert_eq!(r60[0].sample_count, 15);
        assert_eq!(r60[0].error_count, 8);
        assert_eq!(r60[0].status, HistoryBucketStatus::Partial);

        let err60 = db
            .with_connection(|c| query_bucket_range(c, "cpu.temperature", "", 60, 0, 200_000, true))
            .unwrap();
        assert_eq!(err60.len(), 1);
        assert_eq!(err60[0].status, HistoryBucketStatus::Error);
        assert!(err60[0].avg_value.is_none());
        assert_eq!(err60[0].error_count, 4);

        // Idempotency: re-running rollup is a clean no-op and preserves 60s data.
        let report2 = db
            .with_connection(|c| rollup_10s_to_60s(c, base_min + 120_000))
            .expect("rollup 2");
        assert_eq!(report2.buckets_upserted, 0);
        assert_eq!(report2.source_rows_deleted, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retention_batch_deletion_respects_boundary_and_cancellation() {
        let dir = unique_temp_dir("retention");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        let mut rows = Vec::new();
        for i in 0..12 {
            rows.push(ok_row("cpu.usage", "", 10.0, (i + 1) * 10_000));
        }
        db.with_connection(|c| upsert_batch(c, &rows)).unwrap();

        // Cutoff at 80_000 -> rows 10_000..=70_000 (7 rows) expired; 80_000..=120_000 (5 rows) kept.
        let calls = AtomicUsize::new(0);
        let rep = db
            .with_connection(|c| {
                run_retention_cleanup(c, 80_000, 3, || {
                    // Cancel after 1st batch (3 rows deleted).
                    calls.fetch_add(1, Ordering::SeqCst) >= 1
                })
            })
            .unwrap();
        assert!(rep.cancelled);
        assert_eq!(rep.rows_deleted, 3);

        // Finish remaining retention without cancel.
        let rep2 = db
            .with_connection(|c| run_retention_cleanup(c, 80_000, 3, || false))
            .unwrap();
        assert!(!rep2.cancelled);
        assert_eq!(rep2.rows_deleted, 4);

        let remaining = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 10, 0, 200_000, true))
            .unwrap();
        assert_eq!(remaining.len(), 5);
        assert_eq!(remaining[0].recorded_at, 80_000);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_24h_query_and_multi_source_discovery() {
        let dir = unique_temp_dir("split-query");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        let cutoff = 1_000_000;
        let rows = vec![
            HistoryRecordInput {
                bucket_secs: 60,
                ..ok_row("gpu.usage", "gpu:0000:01:00.0", 20.0, cutoff - 60_000)
            },
            // Boundary point at cutoff in bucket_secs=10 (must not overlap with < cutoff 60s query).
            ok_row("gpu.usage", "gpu:0000:01:00.0", 30.0, cutoff),
            ok_row("gpu.usage", "gpu:0000:01:00.0", 40.0, cutoff + 10_000),
            ok_row("gpu.usage", "gpu:0000:00:02.0", 12.0, cutoff),
        ];
        db.with_connection(|c| upsert_batch(c, &rows)).unwrap();

        let split = db
            .with_connection(|c| {
                query_split_history(
                    c,
                    "gpu.usage",
                    "gpu:0000:01:00.0",
                    cutoff - 60_000,
                    cutoff + 10_000,
                    cutoff,
                )
            })
            .unwrap();
        assert_eq!(split.len(), 3);
        assert_eq!(split[0].bucket_secs, 60);
        assert_eq!(split[0].recorded_at, cutoff - 60_000);
        assert_eq!(split[1].bucket_secs, 10);
        assert_eq!(split[1].recorded_at, cutoff);
        assert_eq!(split[2].recorded_at, cutoff + 10_000);

        let sources = db
            .with_connection(|c| discover_sources(c, "gpu.usage", 0, cutoff + 20_000))
            .unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].source, "gpu:0000:00:02.0");
        assert_eq!(sources[1].source, "gpu:0000:01:00.0");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_query_handles_delayed_rollup_per_source_and_empty_ranges() {
        let dir = unique_temp_dir("split-delayed");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        let cutoff = 600_000; // 10 minutes mark (aligned to 60_000)
                              // Minute [480_000..540_000):
                              // - gpu:A is rolled up (has 60s row at 480_000 AND stale 10s row at 480_000 -> must NOT return 10s duplicate)
                              // - gpu:B is NOT yet rolled up (only 10s rows at 480_000 and 490_000 -> MUST return 10s rows)
                              // Minute [540_000..600_000):
                              // - gpu:A is NOT yet rolled up (10s row at 540_000 -> MUST return 10s row)
                              // Cutoff [600_000..]:
                              // - gpu:A has 10s row at 600_000
        let rows = vec![
            HistoryRecordInput {
                bucket_secs: 60,
                ..ok_row("gpu.usage", "gpu:A", 11.0, 480_000)
            },
            ok_row("gpu.usage", "gpu:A", 99.0, 480_000), // must be excluded because 60s exists for minute 480_000
            ok_row("gpu.usage", "gpu:A", 22.0, 540_000), // unrolled older minute -> included
            ok_row("gpu.usage", "gpu:A", 33.0, 600_000), // >= cutoff -> included
            ok_row("gpu.usage", "gpu:B", 44.0, 480_000), // gpu:B unrolled -> included despite gpu:A being rolled up
            ok_row("gpu.usage", "gpu:B", 55.0, 490_000),
        ];
        db.with_connection(|c| upsert_batch(c, &rows)).unwrap();

        let res_a = db
            .with_connection(|c| {
                query_split_history(c, "gpu.usage", "gpu:A", 480_000, 610_000, cutoff)
            })
            .unwrap();
        assert_eq!(res_a.len(), 3);
        assert_eq!(res_a[0].bucket_secs, 60);
        assert_eq!(res_a[0].avg_value, Some(11.0));
        assert_eq!(res_a[1].bucket_secs, 10);
        assert_eq!(res_a[1].recorded_at, 540_000);
        assert_eq!(res_a[2].recorded_at, 600_000);

        let res_b = db
            .with_connection(|c| {
                query_split_history(c, "gpu.usage", "gpu:B", 480_000, 610_000, cutoff)
            })
            .unwrap();
        assert_eq!(res_b.len(), 2);
        assert_eq!(res_b[0].recorded_at, 480_000);
        assert_eq!(res_b[1].recorded_at, 490_000);

        // Empty range (from > to and no-data window) returns empty cleanly.
        let empty1 = db
            .with_connection(|c| {
                query_split_history(c, "gpu.usage", "gpu:A", 700_000, 600_000, cutoff)
            })
            .unwrap();
        assert!(empty1.is_empty());
        let empty2 = db
            .with_connection(|c| {
                query_split_history(c, "gpu.usage", "gpu:A", 1_000_000, 1_100_000, cutoff)
            })
            .unwrap();
        assert!(empty2.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollup_failure_rolls_back_and_preserves_10s_source_rows() {
        let dir = unique_temp_dir("rollup-rollback");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        db.with_connection(|c| {
            upsert_batch(
                c,
                &[
                    ok_row("cpu.usage", "", 20.0, 60_000),
                    ok_row("cpu.usage", "", 30.0, 70_000),
                ],
            )
        })
        .unwrap();

        // Install trigger that aborts any 60s insert during roll-up.
        db.with_connection(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_rollup_60s
                 BEFORE INSERT ON monitoring_history
                 WHEN NEW.bucket_secs = 60
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated_rollup_failure');
                 END;",
            )
            .map_err(|e| AppError::Database(e.to_string()))
        })
        .unwrap();

        let err = db.with_connection(|c| rollup_10s_to_60s(c, 120_000));
        assert!(err.is_err());

        // Source 10s rows MUST still exist and zero 60s rows may exist.
        let remaining_10 = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 10, 0, 200_000, true))
            .unwrap();
        assert_eq!(remaining_10.len(), 2);
        let created_60 = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 60, 0, 200_000, true))
            .unwrap();
        assert!(created_60.is_empty());

        // Drop trigger and retry -> roll-up succeeds cleanly.
        db.with_connection(|c| {
            c.execute_batch("DROP TRIGGER fail_rollup_60s;")
                .map_err(|e| AppError::Database(e.to_string()))
        })
        .unwrap();

        let ok_rep = db
            .with_connection(|c| rollup_10s_to_60s(c, 120_000))
            .unwrap();
        assert_eq!(ok_rep.buckets_upserted, 1);
        assert_eq!(ok_rep.source_rows_deleted, 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retention_zero_batch_limit_and_5000_row_multi_batch_boundary() {
        let dir = unique_temp_dir("retention-5000");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        // 1. batch_limit == 0 must return immediately without infinite loop.
        let zero_rep = db
            .with_connection(|c| run_retention_cleanup(c, 100_000, 0, || false))
            .unwrap();
        assert_eq!(
            zero_rep,
            RetentionReport {
                rows_deleted: 0,
                batches_executed: 0,
                cancelled: false,
            }
        );

        // 2. Insert 5,250 expired rows + 50 non-expired rows.
        let cutoff = 60_000_000;
        let mut rows = Vec::with_capacity(5_300);
        for i in 0..5_250 {
            rows.push(ok_row("cpu.usage", "", 15.0, (i as i64 + 1) * 10_000));
        }
        for i in 0..50 {
            rows.push(ok_row("cpu.usage", "", 25.0, cutoff + (i as i64) * 10_000));
        }
        db.with_connection(|c| upsert_batch(c, &rows)).unwrap();

        // Cancel after 1st 5,000-row batch -> 5,000 deleted, 250 expired + 50 fresh remain.
        let batch_calls = AtomicUsize::new(0);
        let partial_rep = db
            .with_connection(|c| {
                run_retention_cleanup(c, cutoff, RETENTION_BATCH_SIZE, || {
                    batch_calls.fetch_add(1, Ordering::SeqCst) >= 1
                })
            })
            .unwrap();
        assert!(partial_rep.cancelled);
        assert_eq!(partial_rep.rows_deleted, RETENTION_BATCH_SIZE);
        assert_eq!(partial_rep.batches_executed, 1);

        // Finish remaining 250 expired rows without cancellation.
        let final_rep = db
            .with_connection(|c| run_retention_cleanup(c, cutoff, RETENTION_BATCH_SIZE, || false))
            .unwrap();
        assert!(!final_rep.cancelled);
        assert_eq!(final_rep.rows_deleted, 250);
        assert_eq!(final_rep.batches_executed, 1);

        let kept = db
            .with_connection(|c| {
                query_bucket_range(c, "cpu.usage", "", 10, 0, cutoff + 1_000_000, true)
            })
            .unwrap();
        assert_eq!(kept.len(), 50);
        assert_eq!(kept[0].recorded_at, cutoff);

        let _ = fs::remove_dir_all(&dir);
    }
}
