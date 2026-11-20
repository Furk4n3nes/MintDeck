//! Phase 6.2 `MonitoringHistoryService`:
//! - Subscribes to `MonitoringService::subscribe_history()` (`HistoryTick`).
//! - Aggregates 1-second `HistoryMetricSample`s into 10-second `AVG`/`MIN`/`MAX`
//!   buckets (`ok` / `partial` / `error`) in memory, skipping
//!   `Unsupported`/`PendingBaseline` when no valid or error samples exist.
//! - Flushes completed 10-second buckets (and active bucket on shutdown) to
//!   SQLite via `tokio::task::spawn_blocking` + `upsert_batch`.
//! - Runs initial and periodic 60-second roll-up (>24h) and 7-day retention
//!   cleanup (`RETENTION_BATCH_SIZE = 5_000`), all cancellable via `CancellationToken`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::database::repositories::monitoring_history_repository::{
    derive_bucket_status, rollup_10s_to_60s, run_retention_cleanup, upsert_batch,
    HistoryRecordInput, RetentionReport, RollupReport, RETENTION_BATCH_SIZE,
};
use crate::database::Database;
use crate::error::{AppError, AppResult};
use crate::monitoring::collector::MonitoringService;
use crate::monitoring::models::{HistoryTick, SampleQuality};

/// 10-second bucket width in milliseconds.
pub const BUCKET_DURATION_MS: i64 = 10_000;

/// Roll-up threshold: 24 hours in milliseconds.
pub const ROLLUP_AGE_MS: i64 = 24 * 60 * 60 * 1_000;

/// Retention threshold: 7 days in milliseconds.
pub const RETENTION_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// Periodic 60s roll-up interval (1 hour).
pub const DEFAULT_ROLLUP_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Periodic retention cleanup interval (6 hours).
pub const DEFAULT_RETENTION_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Upper bound on distinct `(metric_key, source)` series tracked per 10s bucket
/// to prevent unbounded memory growth.
const MAX_SERIES_PER_BUCKET: usize = 1_024;

#[derive(Debug, Clone)]
struct SeriesAccumulator {
    unit: &'static str,
    sum: f64,
    min: f64,
    max: f64,
    sample_count: i64,
    error_count: i64,
}

impl SeriesAccumulator {
    fn new(unit: &'static str) -> Self {
        Self {
            unit,
            sum: 0.0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            sample_count: 0,
            error_count: 0,
        }
    }

    fn record_ok(&mut self, value: f64) {
        if !value.is_finite() {
            self.error_count += 1;
            return;
        }
        if self.sample_count == 0 {
            self.min = value;
            self.max = value;
        } else {
            self.min = self.min.min(value);
            self.max = self.max.max(value);
        }
        self.sum += value;
        self.sample_count += 1;
    }

    fn record_error(&mut self) {
        self.error_count += 1;
    }
}

#[derive(Debug)]
struct ActiveBucket {
    bucket_start_ms: i64,
    series: HashMap<(&'static str, String), SeriesAccumulator>,
}

impl ActiveBucket {
    fn new(bucket_start_ms: i64) -> Self {
        Self {
            bucket_start_ms,
            series: HashMap::new(),
        }
    }

    fn finalize(self) -> Vec<HistoryRecordInput> {
        let mut out = Vec::with_capacity(self.series.len());
        for ((metric_key, source), acc) in self.series {
            if acc.sample_count == 0 && acc.error_count == 0 {
                continue;
            }
            let status = derive_bucket_status(acc.sample_count, acc.error_count);
            let (avg_value, min_value, max_value) = if acc.sample_count > 0 {
                (
                    Some(acc.sum / acc.sample_count as f64),
                    Some(acc.min),
                    Some(acc.max),
                )
            } else {
                (None, None, None)
            };

            out.push(HistoryRecordInput {
                metric_key: metric_key.to_string(),
                source,
                avg_value,
                min_value,
                max_value,
                sample_count: acc.sample_count,
                error_count: acc.error_count,
                bucket_secs: 10,
                unit: Some(acc.unit.to_string()),
                status,
                recorded_at: self.bucket_start_ms,
            });
        }
        out
    }
}

/// Pure in-memory 10-second bucket aggregator.
#[derive(Debug, Default)]
pub struct BucketAggregator {
    active: Option<ActiveBucket>,
}

impl BucketAggregator {
    pub fn new() -> Self {
        Self { active: None }
    }

    /// Ingests one `HistoryTick`. When the tick falls into a different 10s
    /// bucket (including backward clock jumps), returns the finalized records
    /// from the previous bucket so the caller can flush them to SQLite.
    pub fn ingest_tick(&mut self, tick: &HistoryTick) -> Option<Vec<HistoryRecordInput>> {
        let bucket_start_ms = tick.timestamp_ms.div_euclid(BUCKET_DURATION_MS) * BUCKET_DURATION_MS;
        let mut flushed = None;

        if let Some(current) = &self.active {
            if current.bucket_start_ms != bucket_start_ms {
                if let Some(prev) = self.active.take() {
                    let records = prev.finalize();
                    if !records.is_empty() {
                        flushed = Some(records);
                    }
                }
            }
        }

        let bucket = self
            .active
            .get_or_insert_with(|| ActiveBucket::new(bucket_start_ms));

        for sample in &tick.samples {
            match sample.quality {
                SampleQuality::Ok(v) => {
                    if !v.is_finite() {
                        Self::record_error_entry(
                            &mut bucket.series,
                            sample.metric_key,
                            &sample.source,
                            sample.unit,
                        );
                    } else {
                        Self::record_ok_entry(
                            &mut bucket.series,
                            sample.metric_key,
                            &sample.source,
                            sample.unit,
                            v,
                        );
                    }
                }
                SampleQuality::ReadError => {
                    Self::record_error_entry(
                        &mut bucket.series,
                        sample.metric_key,
                        &sample.source,
                        sample.unit,
                    );
                }
                SampleQuality::Unsupported | SampleQuality::PendingBaseline => {
                    // Never emit empty/NULL rows when no valid or error sample exists.
                }
            }
        }

        flushed
    }

    /// Finalizes and clears any active in-memory bucket (used on shutdown).
    pub fn flush_active(&mut self) -> Vec<HistoryRecordInput> {
        self.active
            .take()
            .map(ActiveBucket::finalize)
            .unwrap_or_default()
    }

    fn record_ok_entry(
        series: &mut HashMap<(&'static str, String), SeriesAccumulator>,
        metric_key: &'static str,
        source: &str,
        unit: &'static str,
        value: f64,
    ) {
        let key = (metric_key, source.to_string());
        if let Some(acc) = series.get_mut(&key) {
            acc.record_ok(value);
            return;
        }
        if series.len() >= MAX_SERIES_PER_BUCKET {
            return;
        }
        let mut acc = SeriesAccumulator::new(unit);
        acc.record_ok(value);
        series.insert(key, acc);
    }

    fn record_error_entry(
        series: &mut HashMap<(&'static str, String), SeriesAccumulator>,
        metric_key: &'static str,
        source: &str,
        unit: &'static str,
    ) {
        let key = (metric_key, source.to_string());
        if let Some(acc) = series.get_mut(&key) {
            acc.record_error();
            return;
        }
        if series.len() >= MAX_SERIES_PER_BUCKET {
            return;
        }
        let mut acc = SeriesAccumulator::new(unit);
        acc.record_error();
        series.insert(key, acc);
    }
}

/// Central monitoring history persistence, roll-up, and retention service.
pub struct MonitoringHistoryService {
    database: Arc<Database>,
    running: Arc<AtomicBool>,
    local_shutdown: tokio::sync::Mutex<Option<CancellationToken>>,
    ingest_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    maintenance_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl MonitoringHistoryService {
    pub fn new(database: Arc<Database>) -> Self {
        Self {
            database,
            running: Arc::new(AtomicBool::new(false)),
            local_shutdown: tokio::sync::Mutex::new(None),
            ingest_task: tokio::sync::Mutex::new(None),
            maintenance_task: tokio::sync::Mutex::new(None),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// Starts the history aggregation, roll-up, and retention loops only if
    /// `enabled` is true.
    pub async fn start_if_enabled(
        &self,
        enabled: bool,
        monitoring: &MonitoringService,
        shutdown_token: CancellationToken,
    ) -> bool {
        if !enabled {
            info!("MonitoringHistoryService is disabled by monitoring_enabled setting");
            return false;
        }
        self.start(monitoring, shutdown_token).await;
        true
    }

    /// Starts the 10s history aggregation and periodic roll-up/retention tasks
    /// (idempotent).
    pub async fn start(&self, monitoring: &MonitoringService, shutdown_token: CancellationToken) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }

        let local_token = shutdown_token.child_token();
        {
            let mut guard = self.local_shutdown.lock().await;
            *guard = Some(local_token.clone());
        }

        let rx = monitoring.subscribe_history();
        let db_ingest = Arc::clone(&self.database);
        let token_ingest = local_token.clone();
        let running_flag = Arc::clone(&self.running);

        info!("Starting MonitoringHistoryService (10s aggregation + roll-up/retention)");

        let ingest_handle = tokio::spawn(async move {
            run_ingest_loop(rx, db_ingest, token_ingest).await;
        });

        let db_maint = Arc::clone(&self.database);
        let token_maint = local_token;
        let maint_handle = tokio::spawn(async move {
            run_maintenance_loop(db_maint, token_maint).await;
            running_flag.store(false, Ordering::Release);
        });

        {
            let mut guard = self.ingest_task.lock().await;
            *guard = Some(ingest_handle);
        }
        {
            let mut guard = self.maintenance_task.lock().await;
            *guard = Some(maint_handle);
        }
    }

    /// Cancels `MonitoringHistoryService`, flushes any incomplete active 10s
    /// bucket to SQLite, and waits for both background tasks to terminate.
    pub async fn shutdown_and_wait(&self) {
        if let Some(token) = self.local_shutdown.lock().await.take() {
            token.cancel();
        }
        let ingest_handle = self.ingest_task.lock().await.take();
        if let Some(h) = ingest_handle {
            let _ = h.await;
        }
        let maint_handle = self.maintenance_task.lock().await.take();
        if let Some(h) = maint_handle {
            let _ = h.await;
        }
        self.running.store(false, Ordering::Release);
        info!("MonitoringHistoryService stopped cleanly");
    }
}

async fn run_ingest_loop(
    mut rx: broadcast::Receiver<Arc<HistoryTick>>,
    database: Arc<Database>,
    shutdown_token: CancellationToken,
) {
    let mut aggregator = BucketAggregator::new();

    loop {
        tokio::select! {
            _ = shutdown_token.cancelled() => {
                debug!("MonitoringHistoryService ingest loop cancelled; flushing active bucket");
                break;
            }
            recv_res = rx.recv() => {
                match recv_res {
                    Ok(tick) => {
                        if let Some(records) = aggregator.ingest_tick(&tick) {
                            flush_records(&database, records).await;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(
                            skipped,
                            "MonitoringHistoryService lagged behind history broadcast; continuing"
                        );
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        debug!("MonitoringService history channel closed; flushing active bucket");
                        break;
                    }
                }
            }
        }
    }

    let remaining = aggregator.flush_active();
    if !remaining.is_empty() {
        flush_records(&database, remaining).await;
    }
}

async fn flush_records(database: &Arc<Database>, records: Vec<HistoryRecordInput>) {
    if records.is_empty() {
        return;
    }
    let db = Arc::clone(database);
    let res =
        tokio::task::spawn_blocking(move || db.with_connection(|c| upsert_batch(c, &records)))
            .await;

    match res {
        Ok(Ok(count)) => {
            debug!(
                rows_upserted = count,
                "Flushed 10s monitoring history bucket"
            );
        }
        Ok(Err(err)) => {
            error!(error = %err, "Failed to persist 10s monitoring history bucket");
        }
        Err(err) => {
            error!(error = %err, "Blocking history upsert task panicked");
        }
    }
}

async fn run_maintenance_loop(database: Arc<Database>, shutdown_token: CancellationToken) {
    // Initial startup maintenance pass (cancellable).
    if !shutdown_token.is_cancelled() {
        let now_ms = current_unix_ms();
        if let Err(err) = run_rollup_at(&database, now_ms).await {
            error!(error = %err, "Initial 60s monitoring history roll-up failed");
        }
    }
    if !shutdown_token.is_cancelled() {
        let now_ms = current_unix_ms();
        if let Err(err) = run_retention_at(&database, now_ms, &shutdown_token).await {
            error!(error = %err, "Initial monitoring history retention cleanup failed");
        }
    }

    let mut rollup_ticker = tokio::time::interval(DEFAULT_ROLLUP_INTERVAL);
    rollup_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    rollup_ticker.tick().await; // consume immediate tick

    let mut retention_ticker = tokio::time::interval(DEFAULT_RETENTION_INTERVAL);
    retention_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    retention_ticker.tick().await; // consume immediate tick

    loop {
        tokio::select! {
            _ = shutdown_token.cancelled() => {
                debug!("MonitoringHistoryService maintenance loop cancelled");
                break;
            }
            _ = rollup_ticker.tick() => {
                let now_ms = current_unix_ms();
                if let Err(err) = run_rollup_at(&database, now_ms).await {
                    error!(error = %err, "Periodic 60s monitoring history roll-up failed");
                }
            }
            _ = retention_ticker.tick() => {
                let now_ms = current_unix_ms();
                if let Err(err) = run_retention_at(&database, now_ms, &shutdown_token).await {
                    error!(error = %err, "Periodic monitoring history retention cleanup failed");
                }
            }
        }
    }
}

/// Runs a single 10s -> 60s roll-up for records older than 24h relative to
/// `now_ms` off the async runtime.
pub async fn run_rollup_at(database: &Arc<Database>, now_ms: i64) -> AppResult<RollupReport> {
    let cutoff_24h_ms = now_ms.saturating_sub(ROLLUP_AGE_MS);
    let db = Arc::clone(database);
    tokio::task::spawn_blocking(move || db.with_connection(|c| rollup_10s_to_60s(c, cutoff_24h_ms)))
        .await
        .map_err(|err| AppError::Runtime(format!("roll-up task join error: {err}")))?
}

/// Runs batched 7-day retention cleanup relative to `now_ms` off the async
/// runtime, respecting `cancel`.
pub async fn run_retention_at(
    database: &Arc<Database>,
    now_ms: i64,
    cancel: &CancellationToken,
) -> AppResult<RetentionReport> {
    let cutoff_7d_ms = now_ms.saturating_sub(RETENTION_AGE_MS);
    let db = Arc::clone(database);
    let cancel_clone = cancel.clone();
    tokio::task::spawn_blocking(move || {
        db.with_connection(|c| {
            run_retention_cleanup(c, cutoff_7d_ms, RETENTION_BATCH_SIZE, || {
                cancel_clone.is_cancelled()
            })
        })
    })
    .await
    .map_err(|err| AppError::Runtime(format!("retention task join error: {err}")))?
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
    use crate::database::repositories::monitoring_history_repository::{
        query_bucket_range, HistoryBucketStatus,
    };
    use crate::monitoring::models::HistoryMetricSample;
    use std::fs;
    use std::path::PathBuf;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-hist-svc-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn make_sample(
        metric_key: &'static str,
        source: &str,
        unit: &'static str,
        quality: SampleQuality,
    ) -> HistoryMetricSample {
        HistoryMetricSample {
            metric_key,
            source: source.to_string(),
            unit,
            quality,
        }
    }

    #[test]
    fn history_service_aggregates_ok_partial_error_and_skips_unsupported_pending() {
        let dir = unique_temp_dir("agg");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));

        let mut agg = BucketAggregator::new();

        // Tick 1 at 10_000ms
        assert!(agg
            .ingest_tick(&HistoryTick {
                timestamp_ms: 10_000,
                samples: vec![
                    make_sample("cpu.usage", "", "%", SampleQuality::Ok(20.0)),
                    make_sample("cpu.frequency", "", "GHz", SampleQuality::Ok(2.4)),
                    make_sample("cpu.temperature", "", "°C", SampleQuality::Unsupported),
                    make_sample(
                        "disk.read_speed",
                        "disk:total",
                        "bytes/sec",
                        SampleQuality::PendingBaseline,
                    ),
                    make_sample(
                        "gpu.usage",
                        "gpu:0000:01:00.0",
                        "%",
                        SampleQuality::ReadError,
                    ),
                ],
            })
            .is_none());

        // Tick 2 at 15_000ms (same 10s bucket)
        assert!(agg
            .ingest_tick(&HistoryTick {
                timestamp_ms: 15_000,
                samples: vec![
                    make_sample("cpu.usage", "", "%", SampleQuality::Ok(40.0)),
                    make_sample("cpu.frequency", "", "GHz", SampleQuality::ReadError),
                    make_sample("cpu.temperature", "", "°C", SampleQuality::Unsupported),
                    make_sample(
                        "disk.read_speed",
                        "disk:total",
                        "bytes/sec",
                        SampleQuality::PendingBaseline,
                    ),
                    make_sample(
                        "gpu.usage",
                        "gpu:0000:01:00.0",
                        "%",
                        SampleQuality::ReadError,
                    ),
                ],
            })
            .is_none());

        // Tick 3 at 20_000ms -> flushes bucket 10_000
        let flushed = agg
            .ingest_tick(&HistoryTick {
                timestamp_ms: 20_000,
                samples: vec![make_sample("cpu.usage", "", "%", SampleQuality::Ok(10.0))],
            })
            .expect("bucket 10_000 flushed");

        db.with_connection(|c| upsert_batch(c, &flushed))
            .expect("upsert flushed");

        // cpu.usage -> ok (avg=30, min=20, max=40, count=2, err=0)
        let cpu = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 10, 0, 30_000, true))
            .unwrap();
        assert_eq!(cpu.len(), 1);
        assert_eq!(cpu[0].status, HistoryBucketStatus::Ok);
        assert_eq!(cpu[0].avg_value, Some(30.0));
        assert_eq!(cpu[0].min_value, Some(20.0));
        assert_eq!(cpu[0].max_value, Some(40.0));
        assert_eq!(cpu[0].sample_count, 2);
        assert_eq!(cpu[0].error_count, 0);

        // cpu.frequency -> partial (avg=2.4, count=1, err=1)
        let freq = db
            .with_connection(|c| query_bucket_range(c, "cpu.frequency", "", 10, 0, 30_000, true))
            .unwrap();
        assert_eq!(freq.len(), 1);
        assert_eq!(freq[0].status, HistoryBucketStatus::Partial);
        assert_eq!(freq[0].sample_count, 1);
        assert_eq!(freq[0].error_count, 1);

        // gpu.usage -> error (avg=None, count=0, err=2)
        let gpu = db
            .with_connection(|c| {
                query_bucket_range(c, "gpu.usage", "gpu:0000:01:00.0", 10, 0, 30_000, true)
            })
            .unwrap();
        assert_eq!(gpu.len(), 1);
        assert_eq!(gpu[0].status, HistoryBucketStatus::Error);
        assert_eq!(gpu[0].avg_value, None);
        assert_eq!(gpu[0].sample_count, 0);
        assert_eq!(gpu[0].error_count, 2);

        // Unsupported & PendingBaseline must NOT produce any row.
        let temp = db
            .with_connection(|c| query_bucket_range(c, "cpu.temperature", "", 10, 0, 30_000, true))
            .unwrap();
        assert!(temp.is_empty());
        let disk = db
            .with_connection(|c| {
                query_bucket_range(c, "disk.read_speed", "disk:total", 10, 0, 30_000, true)
            })
            .unwrap();
        assert!(disk.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn history_service_flushes_active_bucket_on_shutdown() {
        let dir = unique_temp_dir("shutdown-flush");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        let monitoring = Arc::new(MonitoringService::new());
        let history = Arc::new(MonitoringHistoryService::new(Arc::clone(&db)));
        let token = CancellationToken::new();

        monitoring
            .start_if_enabled(true, Duration::from_millis(60), token.clone())
            .await;
        assert!(
            history
                .start_if_enabled(true, &monitoring, token.clone())
                .await
        );

        // Collect a few 1s ticks within the same 10s bucket, then shut down before 10s elapses.
        tokio::time::sleep(Duration::from_millis(220)).await;
        token.cancel();
        monitoring.wait_stopped().await;
        history.shutdown_and_wait().await;
        assert!(!history.is_running());

        let now_ms = current_unix_ms();
        let mem_rows = db
            .with_connection(|c| {
                query_bucket_range(c, "memory.used", "", 10, 0, now_ms + 60_000, true)
            })
            .unwrap();
        assert!(
            !mem_rows.is_empty(),
            "active 10s bucket must be flushed to SQLite on shutdown"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn history_service_runs_rollup_and_retention_cleanly() {
        let dir = unique_temp_dir("rollup-retention");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));

        let now_ms = 20 * 24 * 60 * 60 * 1_000i64; // Day 20
        let old_8d_ms = now_ms - 8 * 24 * 60 * 60 * 1_000; // >7 days -> deleted
        let old_30h_ms = now_ms - 30 * 60 * 60 * 1_000; // >24h -> rolled up to 60s
        let recent_1h_ms = now_ms - 60 * 60 * 1_000; // <24h -> kept as 10s

        let seed = vec![
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: String::new(),
                avg_value: Some(10.0),
                min_value: Some(10.0),
                max_value: Some(10.0),
                sample_count: 10,
                error_count: 0,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Ok,
                recorded_at: old_8d_ms,
            },
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: String::new(),
                avg_value: Some(20.0),
                min_value: Some(15.0),
                max_value: Some(25.0),
                sample_count: 10,
                error_count: 0,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Ok,
                recorded_at: old_30h_ms,
            },
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: String::new(),
                avg_value: Some(30.0),
                min_value: Some(25.0),
                max_value: Some(35.0),
                sample_count: 10,
                error_count: 0,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Ok,
                recorded_at: old_30h_ms + 10_000,
            },
            HistoryRecordInput {
                metric_key: "cpu.usage".to_string(),
                source: String::new(),
                avg_value: Some(50.0),
                min_value: Some(45.0),
                max_value: Some(55.0),
                sample_count: 10,
                error_count: 0,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Ok,
                recorded_at: recent_1h_ms,
            },
        ];
        db.with_connection(|c| upsert_batch(c, &seed)).unwrap();

        let token = CancellationToken::new();
        let ret_rep = run_retention_at(&db, now_ms, &token).await.unwrap();
        assert_eq!(ret_rep.rows_deleted, 1);

        let roll_rep = run_rollup_at(&db, now_ms).await.unwrap();
        assert_eq!(roll_rep.buckets_upserted, 1);
        assert_eq!(roll_rep.source_rows_deleted, 2);

        let rows_60 = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 60, 0, now_ms, true))
            .unwrap();
        assert_eq!(rows_60.len(), 1);
        assert_eq!(rows_60[0].avg_value, Some(25.0));

        let rows_10 = db
            .with_connection(|c| query_bucket_range(c, "cpu.usage", "", 10, 0, now_ms, true))
            .unwrap();
        assert_eq!(rows_10.len(), 1);
        assert_eq!(rows_10[0].recorded_at, recent_1h_ms);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn history_service_respects_disabled_monitoring_and_clean_shutdown() {
        let dir = unique_temp_dir("disabled");
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        let monitoring = Arc::new(MonitoringService::new());
        let history = Arc::new(MonitoringHistoryService::new(Arc::clone(&db)));
        let token = CancellationToken::new();

        let started = history.start_if_enabled(false, &monitoring, token).await;
        assert!(!started);
        assert!(!history.is_running());

        history.shutdown_and_wait().await;
        assert!(!history.is_running());

        let rows = db
            .with_connection(|c| query_bucket_range(c, "memory.used", "", 10, 0, i64::MAX, true))
            .unwrap();
        assert!(rows.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
