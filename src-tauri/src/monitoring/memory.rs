//! Linux RAM and swap collector (`/proc/meminfo`).

use std::fs;

use crate::monitoring::models::{HistoryMetricSample, MemoryMetrics, SampleQuality};

pub struct MemorySampleResult {
    pub metrics: MemoryMetrics,
    pub history_samples: Vec<HistoryMetricSample>,
}

pub fn sample_memory() -> MemoryMetrics {
    sample_memory_with_quality().metrics
}

pub fn sample_memory_with_quality() -> MemorySampleResult {
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        let metrics = MemoryMetrics {
            total_bytes: 0,
            used_bytes: 0,
            available_bytes: 0,
            usage_percent: 0.0,
            swap_total_bytes: 0,
            swap_used_bytes: 0,
        };
        return MemorySampleResult {
            metrics,
            history_samples: vec![
                HistoryMetricSample {
                    metric_key: "memory.used",
                    source: String::new(),
                    unit: "bytes",
                    quality: SampleQuality::ReadError,
                },
                HistoryMetricSample {
                    metric_key: "memory.total",
                    source: String::new(),
                    unit: "bytes",
                    quality: SampleQuality::ReadError,
                },
                HistoryMetricSample {
                    metric_key: "memory.usage_percent",
                    source: String::new(),
                    unit: "%",
                    quality: SampleQuality::ReadError,
                },
            ],
        };
    };
    let metrics = parse_meminfo(&content);
    let history_samples = if metrics.total_bytes == 0 {
        vec![
            HistoryMetricSample {
                metric_key: "memory.used",
                source: String::new(),
                unit: "bytes",
                quality: SampleQuality::ReadError,
            },
            HistoryMetricSample {
                metric_key: "memory.total",
                source: String::new(),
                unit: "bytes",
                quality: SampleQuality::ReadError,
            },
            HistoryMetricSample {
                metric_key: "memory.usage_percent",
                source: String::new(),
                unit: "%",
                quality: SampleQuality::ReadError,
            },
        ]
    } else {
        vec![
            HistoryMetricSample {
                metric_key: "memory.used",
                source: String::new(),
                unit: "bytes",
                quality: SampleQuality::from_finite(metrics.used_bytes as f64),
            },
            HistoryMetricSample {
                metric_key: "memory.total",
                source: String::new(),
                unit: "bytes",
                quality: SampleQuality::from_finite(metrics.total_bytes as f64),
            },
            HistoryMetricSample {
                metric_key: "memory.usage_percent",
                source: String::new(),
                unit: "%",
                quality: SampleQuality::from_finite(metrics.usage_percent as f64),
            },
        ]
    };
    MemorySampleResult {
        metrics,
        history_samples,
    }
}

fn parse_meminfo(content: &str) -> MemoryMetrics {
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = 0u64;
    let mut mem_free_kb = 0u64;
    let mut swap_total_kb = 0u64;
    let mut swap_free_kb = 0u64;

    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        match key {
            "MemTotal:" => mem_total_kb = val,
            "MemAvailable:" => mem_avail_kb = val,
            "MemFree:" => mem_free_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            _ => {}
        }
    }

    let avail_kb = if mem_avail_kb > 0 {
        mem_avail_kb
    } else {
        mem_free_kb
    };
    let total_bytes = mem_total_kb.saturating_mul(1024);
    let available_bytes = avail_kb.saturating_mul(1024).min(total_bytes);
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    let usage_percent = if total_bytes > 0 {
        ((used_bytes as f64 / total_bytes as f64) * 1000.0).round() as f32 / 10.0
    } else {
        0.0
    };

    let swap_total_bytes = swap_total_kb.saturating_mul(1024);
    let swap_free_bytes = swap_free_kb.saturating_mul(1024).min(swap_total_bytes);
    let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);

    MemoryMetrics {
        total_bytes,
        used_bytes,
        available_bytes,
        usage_percent,
        swap_total_bytes,
        swap_used_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_metrics_are_consistent() {
        let m = sample_memory();
        assert!(m.total_bytes > 0);
        assert_eq!(m.used_bytes + m.available_bytes, m.total_bytes);
        assert!((0.0..=100.0).contains(&m.usage_percent));
        assert!(m.swap_used_bytes <= m.swap_total_bytes);
    }
}
