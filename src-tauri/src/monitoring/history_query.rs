//! Shared Phase 6.3 monitoring history query, validation, source discovery,
//! and 500-point downsampling service used by both HTTP REST and Tauri IPC.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::database::repositories::monitoring_history_repository::{
    derive_bucket_status, discover_sources, query_split_history, HistoryPoint,
};
use crate::database::Database;
use crate::error::{AppError, AppResult};

/// Strict 14-metric allowlist for history queries.
pub const ALLOWED_HISTORY_METRICS: [&str; 14] = [
    "cpu.usage",
    "cpu.frequency",
    "cpu.temperature",
    "memory.used",
    "memory.total",
    "memory.usage_percent",
    "gpu.usage",
    "gpu.temperature",
    "gpu.vram_used",
    "gpu.vram_total",
    "disk.read_speed",
    "disk.write_speed",
    "network.download_speed",
    "network.upload_speed",
];

/// Maximum allowed query window (7 days in milliseconds).
pub const MAX_HISTORY_RANGE_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// Allowed clock-skew tolerance for `to_ms` in the future (60 seconds).
pub const FUTURE_CLOCK_SKEW_MS: i64 = 60_000;

/// 24-hour boundary separating 10s records from 60s roll-ups.
pub const ROLLUP_AGE_MS: i64 = 24 * 60 * 60 * 1_000;

/// Maximum number of `(metric_key, source)` series per request.
pub const MAX_SERIES_PER_REQUEST: usize = 8;

/// Maximum number of data points returned per series.
pub const MAX_POINTS_PER_SERIES: usize = 500;

/// Maximum allowed `source` identifier length.
pub const MAX_SOURCE_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HistorySeriesRequest {
    pub metric_key: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryPointDto {
    pub recorded_at: i64,
    pub avg_value: Option<f64>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub sample_count: i64,
    pub error_count: i64,
    pub bucket_secs: i64,
    pub status: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistorySeriesResponse {
    pub metric_key: String,
    pub source: String,
    pub unit: Option<String>,
    pub downsampled: bool,
    pub points: Vec<HistoryPointDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryQueryResponse {
    pub from_ms: i64,
    pub to_ms: i64,
    pub max_points_per_series: usize,
    pub series: Vec<HistorySeriesResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistorySourceDto {
    pub metric_key: String,
    pub source: String,
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistorySourcesResponse {
    pub from_ms: i64,
    pub to_ms: i64,
    pub sources: Vec<HistorySourceDto>,
}

/// Validates a metric key against the strict 14-metric allowlist.
pub fn validate_metric_key(metric_key: &str) -> AppResult<()> {
    if ALLOWED_HISTORY_METRICS.contains(&metric_key) {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "unsupported metric_key '{metric_key}'"
        )))
    }
}

/// Validates a `source` string (`""`, `"disk:total"`, `"net:total"`,
/// `"net:<if_name>"`, or `"gpu:<id>"`, `<= 128` printable chars).
pub fn validate_source(source: &str) -> AppResult<()> {
    if source.len() > MAX_SOURCE_LEN || source.chars().any(|c| c.is_control()) {
        return Err(AppError::Validation(
            "source must be <= 128 printable characters".to_string(),
        ));
    }
    if source.is_empty() || source == "disk:total" || source == "net:total" {
        return Ok(());
    }
    if let Some(if_name) = source.strip_prefix("net:") {
        if !if_name.trim().is_empty() {
            return Ok(());
        }
    }
    if let Some(gpu_id) = source.strip_prefix("gpu:") {
        if !gpu_id.trim().is_empty() {
            return Ok(());
        }
    }
    Err(AppError::Validation(format!("invalid source '{source}'")))
}

/// Validates `[from_ms, to_ms]` against `now_ms`.
pub fn validate_time_range(from_ms: i64, to_ms: i64, now_ms: i64) -> AppResult<()> {
    if from_ms < 0 || to_ms < 0 {
        return Err(AppError::Validation(
            "from_ms and to_ms must be non-negative UTC Unix milliseconds".to_string(),
        ));
    }
    if from_ms >= to_ms {
        return Err(AppError::Validation(
            "from_ms must be strictly less than to_ms".to_string(),
        ));
    }
    if to_ms.saturating_sub(from_ms) > MAX_HISTORY_RANGE_MS {
        return Err(AppError::Validation(
            "requested range exceeds maximum 7 days".to_string(),
        ));
    }
    if from_ms > now_ms {
        return Err(AppError::Validation(
            "from_ms cannot be in the future".to_string(),
        ));
    }
    if to_ms > now_ms.saturating_add(FUTURE_CLOCK_SKEW_MS) {
        return Err(AppError::Validation(
            "to_ms exceeds allowed future clock skew".to_string(),
        ));
    }
    Ok(())
}

/// Validates a list of requested `(metric_key, source)` series (1..=8).
pub fn validate_series_list(series: &[HistorySeriesRequest]) -> AppResult<()> {
    if series.is_empty() || series.len() > MAX_SERIES_PER_REQUEST {
        return Err(AppError::Validation(format!(
            "series count must be between 1 and {MAX_SERIES_PER_REQUEST}"
        )));
    }
    for item in series {
        validate_metric_key(&item.metric_key)?;
        validate_source(&item.source)?;
    }
    Ok(())
}

/// Deterministically downsamples `points` to at most `max_points` buckets
/// while preserving `sample_count`-weighted `avg`, true `min`/`max`, total
/// `sample_count`/`error_count`, and derived `status`.
pub fn downsample_points(
    points: &[HistoryPoint],
    max_points: usize,
) -> (Vec<HistoryPointDto>, bool, Option<String>) {
    let unit = points.iter().find_map(|p| p.unit.clone());

    if points.len() <= max_points || max_points == 0 {
        let out = points
            .iter()
            .map(|p| HistoryPointDto {
                recorded_at: p.recorded_at,
                avg_value: p.avg_value,
                min_value: p.min_value,
                max_value: p.max_value,
                sample_count: p.sample_count,
                error_count: p.error_count,
                bucket_secs: p.bucket_secs,
                status: p.status.as_str(),
            })
            .collect();
        return (out, false, unit);
    }

    let n = points.len();
    let mut out = Vec::with_capacity(max_points);

    for i in 0..max_points {
        let start = (i * n) / max_points;
        let end = ((i + 1) * n) / max_points;
        let slice = &points[start..end];
        if slice.is_empty() {
            continue;
        }

        let mut total_samples: i64 = 0;
        let mut total_errors: i64 = 0;
        let mut weighted_sum: f64 = 0.0;
        let mut min_val: Option<f64> = None;
        let mut max_val: Option<f64> = None;
        let mut max_bucket_secs = slice[0].bucket_secs;

        for p in slice {
            total_samples = total_samples.saturating_add(p.sample_count);
            total_errors = total_errors.saturating_add(p.error_count);
            if p.bucket_secs > max_bucket_secs {
                max_bucket_secs = p.bucket_secs;
            }
            if p.sample_count > 0 {
                if let Some(avg) = p.avg_value {
                    weighted_sum += avg * (p.sample_count as f64);
                }
                if let Some(mn) = p.min_value {
                    min_val = Some(match min_val {
                        Some(cur) => cur.min(mn),
                        None => mn,
                    });
                }
                if let Some(mx) = p.max_value {
                    max_val = Some(match max_val {
                        Some(cur) => cur.max(mx),
                        None => mx,
                    });
                }
            }
        }

        let avg_value = if total_samples > 0 {
            Some(weighted_sum / (total_samples as f64))
        } else {
            None
        };
        let status = derive_bucket_status(total_samples, total_errors).as_str();

        out.push(HistoryPointDto {
            recorded_at: slice[0].recorded_at,
            avg_value,
            min_value: min_val,
            max_value: max_val,
            sample_count: total_samples,
            error_count: total_errors,
            bucket_secs: max_bucket_secs,
            status,
        });
    }

    (out, true, unit)
}

/// Queries monitoring history across the 24h split boundary with validation
/// and per-series 500-point downsampling on `tokio::task::spawn_blocking`.
pub async fn query_monitoring_history(
    database: &Arc<Database>,
    from_ms: i64,
    to_ms: i64,
    series: Vec<HistorySeriesRequest>,
) -> AppResult<HistoryQueryResponse> {
    query_monitoring_history_at(database, from_ms, to_ms, series, current_unix_ms()).await
}

/// Deterministic clock-injectable version of [`query_monitoring_history`].
pub async fn query_monitoring_history_at(
    database: &Arc<Database>,
    from_ms: i64,
    to_ms: i64,
    series: Vec<HistorySeriesRequest>,
    now_ms: i64,
) -> AppResult<HistoryQueryResponse> {
    validate_time_range(from_ms, to_ms, now_ms)?;
    validate_series_list(&series)?;

    let cutoff_24h_ms = now_ms.saturating_sub(ROLLUP_AGE_MS);
    let db = Arc::clone(database);

    let resolved_series = tokio::task::spawn_blocking(move || {
        db.with_connection(|conn| {
            let mut out = Vec::with_capacity(series.len());
            for req in &series {
                let raw = query_split_history(
                    conn,
                    &req.metric_key,
                    &req.source,
                    from_ms,
                    to_ms,
                    cutoff_24h_ms,
                )?;
                let (points, downsampled, unit) = downsample_points(&raw, MAX_POINTS_PER_SERIES);
                out.push(HistorySeriesResponse {
                    metric_key: req.metric_key.clone(),
                    source: req.source.clone(),
                    unit,
                    downsampled,
                    points,
                });
            }
            Ok(out)
        })
    })
    .await
    .map_err(|err| AppError::Runtime(format!("history query task join error: {err}")))??;

    Ok(HistoryQueryResponse {
        from_ms,
        to_ms,
        max_points_per_series: MAX_POINTS_PER_SERIES,
        series: resolved_series,
    })
}

/// Lists distinct `(metric_key, source, unit)` series available within
/// `[from_ms, to_ms]` across all 14 allowed metrics.
pub async fn list_monitoring_history_sources(
    database: &Arc<Database>,
    from_ms: i64,
    to_ms: i64,
) -> AppResult<HistorySourcesResponse> {
    list_monitoring_history_sources_at(database, from_ms, to_ms, current_unix_ms()).await
}

/// Deterministic clock-injectable version of [`list_monitoring_history_sources`].
pub async fn list_monitoring_history_sources_at(
    database: &Arc<Database>,
    from_ms: i64,
    to_ms: i64,
    now_ms: i64,
) -> AppResult<HistorySourcesResponse> {
    validate_time_range(from_ms, to_ms, now_ms)?;
    let db = Arc::clone(database);

    let sources = tokio::task::spawn_blocking(move || {
        db.with_connection(|conn| {
            let mut out = Vec::new();
            for metric_key in ALLOWED_HISTORY_METRICS {
                let discovered = discover_sources(conn, metric_key, from_ms, to_ms)?;
                for item in discovered {
                    out.push(HistorySourceDto {
                        metric_key: item.metric_key,
                        source: item.source,
                        unit: item.unit,
                    });
                }
            }
            Ok(out)
        })
    })
    .await
    .map_err(|err| AppError::Runtime(format!("source discovery task join error: {err}")))??;

    Ok(HistorySourcesResponse {
        from_ms,
        to_ms,
        sources,
    })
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
    use crate::database::repositories::monitoring_history_repository::HistoryBucketStatus;

    #[test]
    fn validates_allowlist_source_time_range_and_series_limit() {
        let now_ms = 1_800_000_000_000i64;
        assert!(validate_metric_key("cpu.usage").is_ok());
        assert!(validate_metric_key("process.cpu").is_err());

        assert!(validate_source("").is_ok());
        assert!(validate_source("disk:total").is_ok());
        assert!(validate_source("net:total").is_ok());
        assert!(validate_source("net:eth0").is_ok());
        assert!(validate_source("gpu:0000:01:00.0").is_ok());
        assert!(validate_source("bad:source").is_err());

        assert!(validate_time_range(now_ms - 60_000, now_ms, now_ms).is_ok());
        assert!(validate_time_range(now_ms, now_ms, now_ms).is_err());
        assert!(validate_time_range(now_ms + 1_000, now_ms + 2_000, now_ms).is_err());
        assert!(validate_time_range(now_ms - 10_000, now_ms + 120_000, now_ms).is_err());
        assert!(validate_time_range(now_ms - MAX_HISTORY_RANGE_MS - 1, now_ms, now_ms).is_err());

        let too_many: Vec<HistorySeriesRequest> = (0..9)
            .map(|_| HistorySeriesRequest {
                metric_key: "cpu.usage".to_string(),
                source: String::new(),
            })
            .collect();
        assert!(validate_series_list(&[]).is_err());
        assert!(validate_series_list(&too_many).is_err());
    }

    #[test]
    fn downsamples_over_500_points_preserving_weighted_avg_min_max() {
        let mut points = Vec::with_capacity(1_000);
        for i in 0..1_000 {
            let val = (i as f64) + 1.0;
            points.push(HistoryPoint {
                metric_key: "cpu.usage".to_string(),
                source: String::new(),
                avg_value: Some(val),
                min_value: Some(val - 0.5),
                max_value: Some(val + 0.5),
                sample_count: if i % 2 == 0 { 10 } else { 5 },
                error_count: 0,
                bucket_secs: 10,
                unit: Some("%".to_string()),
                status: HistoryBucketStatus::Ok,
                recorded_at: 1_000_000 + (i as i64) * 10_000,
            });
        }

        let (downsampled, flag, unit) = downsample_points(&points, MAX_POINTS_PER_SERIES);
        assert!(flag);
        assert_eq!(unit.as_deref(), Some("%"));
        assert_eq!(downsampled.len(), MAX_POINTS_PER_SERIES);

        // First bucket combines index 0 (avg=1.0, min=0.5, count=10) and index 1 (avg=2.0, max=2.5, count=5)
        let first = &downsampled[0];
        assert_eq!(first.min_value, Some(0.5));
        assert_eq!(first.max_value, Some(2.5));
        assert_eq!(first.sample_count, 15);
        let expected_avg = (1.0 * 10.0 + 2.0 * 5.0) / 15.0;
        assert!((first.avg_value.unwrap() - expected_avg).abs() < 1e-9);
    }
}
