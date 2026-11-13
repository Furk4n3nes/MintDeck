//! Linux CPU utilization, logical core count, and frequency collector (`/proc/stat` + sysfs).

use std::fs;

use crate::monitoring::models::CpuMetrics;

#[derive(Debug, Clone, Copy, Default)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

#[derive(Default)]
pub struct CpuCollector {
    prev_total: Option<CpuTimes>,
    prev_cores: Vec<CpuTimes>,
}

impl CpuCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Samples `/proc/stat`. On the first sample, records baseline counters and
    /// returns `total_usage_percent = None` (never fabricates a fake initial spike).
    pub fn sample(&mut self, cpu_temp_c: Option<f32>) -> CpuMetrics {
        let Ok(content) = fs::read_to_string("/proc/stat") else {
            return CpuMetrics {
                total_usage_percent: None,
                logical_cores: 0,
                per_core_usage_percent: Vec::new(),
                frequency_mhz: read_cpu_frequency_mhz(),
                temperature_celsius: cpu_temp_c,
            };
        };

        let (curr_total, curr_cores) = parse_proc_stat(&content);
        let logical_cores = curr_cores.len();

        let total_usage_percent = match (self.prev_total, curr_total) {
            (Some(prev), Some(curr)) => compute_usage_percent(prev, curr),
            _ => None,
        };

        let mut per_core_usage_percent = Vec::with_capacity(logical_cores);
        if self.prev_cores.len() == curr_cores.len() {
            for (prev, curr) in self.prev_cores.iter().zip(curr_cores.iter()) {
                per_core_usage_percent.push(compute_usage_percent(*prev, *curr).unwrap_or(0.0));
            }
        }

        self.prev_total = curr_total;
        self.prev_cores = curr_cores;

        CpuMetrics {
            total_usage_percent,
            logical_cores,
            per_core_usage_percent,
            frequency_mhz: read_cpu_frequency_mhz(),
            temperature_celsius: cpu_temp_c,
        }
    }
}

fn parse_proc_stat(content: &str) -> (Option<CpuTimes>, Vec<CpuTimes>) {
    let mut total = None;
    let mut cores = Vec::new();

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            total = parse_cpu_line(rest);
        } else if line.starts_with("cpu") {
            let mut parts = line.split_whitespace();
            let Some(label) = parts.next() else { continue };
            if label[3..].chars().all(|c| c.is_ascii_digit()) {
                if let Some(t) = parse_cpu_fields(parts) {
                    cores.push(t);
                }
            }
        }
    }

    (total, cores)
}

fn parse_cpu_line(rest: &str) -> Option<CpuTimes> {
    parse_cpu_fields(rest.split_whitespace())
}

fn parse_cpu_fields<'a>(fields: impl Iterator<Item = &'a str>) -> Option<CpuTimes> {
    let vals: Vec<u64> = fields.filter_map(|s| s.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let idle = vals[3].saturating_add(*vals.get(4).unwrap_or(&0));
    let total: u64 = vals.iter().copied().sum();
    Some(CpuTimes { total, idle })
}

fn compute_usage_percent(prev: CpuTimes, curr: CpuTimes) -> Option<f32> {
    if curr.total <= prev.total {
        return None;
    }
    let total_delta = curr.total.saturating_sub(prev.total);
    let idle_delta = curr.idle.saturating_sub(prev.idle);
    if total_delta == 0 {
        return None;
    }
    let busy = total_delta.saturating_sub(idle_delta);
    let pct = (busy as f64 / total_delta as f64) * 100.0;
    Some((pct.clamp(0.0, 100.0) * 10.0).round() as f32 / 10.0)
}

fn read_cpu_frequency_mhz() -> Option<f32> {
    let raw = fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").ok()?;
    let khz = raw.trim().parse::<u64>().ok()?;
    Some((khz as f32 / 1000.0).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_collector_first_sample_is_none_and_second_sample_computes_usage() {
        let mut collector = CpuCollector::new();
        let first = collector.sample(None);
        assert!(first.total_usage_percent.is_none());
        assert!(first.logical_cores >= 1);

        std::thread::sleep(std::time::Duration::from_millis(25));
        let second = collector.sample(Some(48.5));
        assert!(second.total_usage_percent.is_some());
        let pct = second.total_usage_percent.unwrap();
        assert!((0.0..=100.0).contains(&pct));
        assert_eq!(second.temperature_celsius, Some(48.5));
    }
}
