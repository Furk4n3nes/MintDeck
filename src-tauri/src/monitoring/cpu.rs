//! Linux CPU utilization, vendor/model detection, per-core frequencies (GHz),
//! and per-core temperature mapping (`/proc/stat`, `/proc/cpuinfo`, sysfs).

use std::fs;
use std::path::Path;

use crate::monitoring::models::{CpuMetrics, HistoryMetricSample, SampleQuality};
use crate::monitoring::sensors::SensorSummary;

pub struct CpuSampleResult {
    pub metrics: CpuMetrics,
    pub history_samples: Vec<HistoryMetricSample>,
}

#[derive(Debug, Clone, Copy, Default)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

#[derive(Default)]
pub struct CpuCollector {
    prev_total: Option<CpuTimes>,
    cached_identity: Option<(Option<String>, Option<String>)>,
}

impl CpuCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Samples host `/proc/stat`, `/proc/cpuinfo`, and `/sys/devices/system/cpu`.
    pub fn sample(&mut self, cpu_temp_c: Option<f32>) -> CpuMetrics {
        self.sample_from_paths(
            Path::new("/proc/stat"),
            Path::new("/sys/devices/system/cpu"),
            Path::new("/proc/cpuinfo"),
            cpu_temp_c,
        )
    }

    /// Samples host CPU metrics along with `SampleQuality` metadata for history.
    pub fn sample_with_quality(&mut self, sensor_summary: &SensorSummary) -> CpuSampleResult {
        self.sample_from_paths_with_quality(
            Path::new("/proc/stat"),
            Path::new("/sys/devices/system/cpu"),
            Path::new("/proc/cpuinfo"),
            sensor_summary,
        )
    }

    /// Testable sampler reading from explicit paths (supports mock sysfs/proc).
    pub fn sample_from_paths(
        &mut self,
        proc_stat_path: &Path,
        cpu_sys_root: &Path,
        proc_cpuinfo_path: &Path,
        cpu_temp_c: Option<f32>,
    ) -> CpuMetrics {
        let summary = SensorSummary {
            readings: Vec::new(),
            cpu_package_temp_c: cpu_temp_c,
            hwmon_available: cpu_temp_c.is_some(),
            hwmon_read_error: false,
        };
        self.sample_from_paths_with_quality(
            proc_stat_path,
            cpu_sys_root,
            proc_cpuinfo_path,
            &summary,
        )
        .metrics
    }

    /// Testable sampler returning both `CpuMetrics` and `HistoryMetricSample`s.
    pub fn sample_from_paths_with_quality(
        &mut self,
        proc_stat_path: &Path,
        cpu_sys_root: &Path,
        proc_cpuinfo_path: &Path,
        sensor_summary: &SensorSummary,
    ) -> CpuSampleResult {
        let cpu_temp_c = sensor_summary.cpu_package_temp_c;
        let (vendor, model) = self.load_identity(proc_cpuinfo_path);

        let temp_quality = match cpu_temp_c {
            Some(t) => SampleQuality::from_finite(t as f64),
            None if sensor_summary.hwmon_read_error => SampleQuality::ReadError,
            None => SampleQuality::Unsupported,
        };

        let Ok(content) = fs::read_to_string(proc_stat_path) else {
            let metrics = CpuMetrics {
                vendor,
                model,
                total_usage_percent: None,
                logical_cores: 0,
                frequency_ghz: None,
                temperature_celsius: cpu_temp_c,
            };
            return CpuSampleResult {
                metrics,
                history_samples: vec![
                    HistoryMetricSample {
                        metric_key: "cpu.usage",
                        source: String::new(),
                        unit: "%",
                        quality: SampleQuality::ReadError,
                    },
                    HistoryMetricSample {
                        metric_key: "cpu.frequency",
                        source: String::new(),
                        unit: "GHz",
                        quality: SampleQuality::ReadError,
                    },
                    HistoryMetricSample {
                        metric_key: "cpu.temperature",
                        source: String::new(),
                        unit: "°C",
                        quality: temp_quality,
                    },
                ],
            };
        };

        let (curr_total, logical_cores) = parse_proc_stat_summary(&content);

        let (total_usage_percent, usage_quality) = match (self.prev_total, curr_total) {
            (Some(prev), Some(curr)) => match compute_usage_percent(prev, curr) {
                Some(u) => (Some(u), SampleQuality::from_finite(u as f64)),
                None => (None, SampleQuality::PendingBaseline),
            },
            (None, Some(_)) => (None, SampleQuality::PendingBaseline),
            (_, None) => (None, SampleQuality::ReadError),
        };

        self.prev_total = curr_total;

        let frequency_ghz =
            read_overall_cpu_frequency_ghz(cpu_sys_root, proc_cpuinfo_path, logical_cores);
        let freq_quality = match frequency_ghz {
            Some(f) => SampleQuality::from_finite(f as f64),
            None => SampleQuality::Unsupported,
        };

        let metrics = CpuMetrics {
            vendor,
            model,
            total_usage_percent,
            logical_cores,
            frequency_ghz,
            temperature_celsius: cpu_temp_c,
        };

        CpuSampleResult {
            metrics,
            history_samples: vec![
                HistoryMetricSample {
                    metric_key: "cpu.usage",
                    source: String::new(),
                    unit: "%",
                    quality: usage_quality,
                },
                HistoryMetricSample {
                    metric_key: "cpu.frequency",
                    source: String::new(),
                    unit: "GHz",
                    quality: freq_quality,
                },
                HistoryMetricSample {
                    metric_key: "cpu.temperature",
                    source: String::new(),
                    unit: "°C",
                    quality: temp_quality,
                },
            ],
        }
    }

    fn load_identity(&mut self, proc_cpuinfo_path: &Path) -> (Option<String>, Option<String>) {
        if let Some(ref cached) = self.cached_identity {
            return cached.clone();
        }
        let parsed = parse_cpu_identity(proc_cpuinfo_path);
        self.cached_identity = Some(parsed.clone());
        parsed
    }
}

fn parse_cpu_identity(proc_cpuinfo_path: &Path) -> (Option<String>, Option<String>) {
    let Ok(content) = fs::read_to_string(proc_cpuinfo_path) else {
        return (None, None);
    };
    let mut vendor: Option<String> = None;
    let mut model: Option<String> = None;

    for line in content.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        if vendor.is_none() && key == "vendor_id" {
            vendor = Some(normalize_cpu_vendor(val));
        } else if model.is_none() && (key == "model name" || key == "Model" || key == "Hardware") {
            model = Some(val.to_string());
        }
        if vendor.is_some() && model.is_some() {
            break;
        }
    }

    (vendor, model)
}

fn normalize_cpu_vendor(raw: &str) -> String {
    match raw {
        "GenuineIntel" => "Intel".to_string(),
        "AuthenticAMD" => "AMD".to_string(),
        other => other.to_string(),
    }
}

fn read_overall_cpu_frequency_ghz(
    cpu_sys_root: &Path,
    proc_cpuinfo_path: &Path,
    logical_cores: usize,
) -> Option<f32> {
    let mut freqs_ghz = Vec::with_capacity(logical_cores);

    for core in 0..logical_cores {
        let cpufreq = cpu_sys_root.join(format!("cpu{core}")).join("cpufreq");
        let khz = read_u64_file(&cpufreq.join("scaling_cur_freq"))
            .or_else(|| read_u64_file(&cpufreq.join("cpuinfo_cur_freq")));
        if let Some(k) = khz {
            freqs_ghz.push(khz_to_ghz(k));
        }
    }

    // Fallback to `/proc/cpuinfo` (`cpu MHz`) if sysfs cpufreq is unavailable.
    if freqs_ghz.is_empty() {
        for mhz in parse_cpuinfo_mhz(proc_cpuinfo_path) {
            freqs_ghz.push(mhz_to_ghz(mhz));
        }
    }

    if freqs_ghz.is_empty() {
        None
    } else {
        let sum: f32 = freqs_ghz.iter().sum();
        Some(((sum / freqs_ghz.len() as f32) * 100.0).round() / 100.0)
    }
}

pub fn khz_to_ghz(khz: u64) -> f32 {
    ((khz as f64 / 1_000_000.0) * 100.0).round() as f32 / 100.0
}

pub fn mhz_to_ghz(mhz: f64) -> f32 {
    ((mhz / 1_000.0) * 100.0).round() as f32 / 100.0
}

fn read_u64_file(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

fn parse_cpuinfo_mhz(path: &Path) -> Vec<f64> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    content
        .lines()
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim() == "cpu MHz" {
                v.trim().parse::<f64>().ok()
            } else {
                None
            }
        })
        .collect()
}

fn parse_proc_stat_summary(content: &str) -> (Option<CpuTimes>, usize) {
    let mut total = None;
    let mut cores = 0usize;

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            total = parse_cpu_line(rest);
        } else if line.starts_with("cpu") {
            let mut parts = line.split_whitespace();
            let Some(label) = parts.next() else { continue };
            if label[3..].chars().all(|c| c.is_ascii_digit()) {
                cores += 1;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-cpu-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn converts_khz_and_mhz_to_ghz_accurately() {
        assert_eq!(khz_to_ghz(2_400_000), 2.4);
        assert_eq!(khz_to_ghz(3_650_000), 3.65);
        assert_eq!(mhz_to_ghz(2400.0), 2.4);
        assert_eq!(mhz_to_ghz(4150.0), 4.15);
    }

    #[test]
    fn cpu_collector_handles_mock_sysfs_and_missing_freq_cleanly() {
        let dir = unique_temp_dir("mock");
        let proc_stat = dir.join("stat");
        let proc_cpuinfo = dir.join("cpuinfo");
        let sys_cpu = dir.join("sys_cpu");
        fs::create_dir_all(sys_cpu.join("cpu0/cpufreq")).unwrap();
        fs::create_dir_all(sys_cpu.join("cpu1/cpufreq")).unwrap();

        fs::write(
            &proc_stat,
            "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu1 50 0 50 400 0 0 0 0 0 0\n",
        )
        .unwrap();
        fs::write(
            &proc_cpuinfo,
            "vendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 5 5600X\n",
        )
        .unwrap();
        fs::write(sys_cpu.join("cpu0/cpufreq/scaling_cur_freq"), "3600000\n").unwrap();
        fs::write(sys_cpu.join("cpu1/cpufreq/scaling_cur_freq"), "3800000\n").unwrap();

        let mut collector = CpuCollector::new();

        let first = collector.sample_from_paths(&proc_stat, &sys_cpu, &proc_cpuinfo, Some(55.0));
        assert_eq!(first.vendor.as_deref(), Some("AMD"));
        assert_eq!(first.model.as_deref(), Some("AMD Ryzen 5 5600X"));
        assert!(first.total_usage_percent.is_none());
        assert_eq!(first.frequency_ghz, Some(3.7));
        assert_eq!(first.temperature_celsius, Some(55.0));

        // Missing frequency source returns None rather than 0.
        fs::remove_dir_all(&sys_cpu).unwrap();
        let second = collector.sample_from_paths(&proc_stat, &sys_cpu, &proc_cpuinfo, None);
        assert!(second.frequency_ghz.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cpu_sample_quality_distinguishes_pending_unsupported_and_read_error() {
        let dir = unique_temp_dir("quality");
        let missing_stat = dir.join("missing_stat");
        let missing_cpuinfo = dir.join("missing_cpuinfo");
        let missing_sys = dir.join("missing_sys");
        fs::create_dir_all(&dir).unwrap();

        let mut collector = CpuCollector::new();
        let err_sensor = SensorSummary {
            readings: Vec::new(),
            cpu_package_temp_c: None,
            hwmon_available: true,
            hwmon_read_error: true,
        };
        let r_err = collector.sample_from_paths_with_quality(
            &missing_stat,
            &missing_sys,
            &missing_cpuinfo,
            &err_sensor,
        );
        assert_eq!(r_err.history_samples[0].quality, SampleQuality::ReadError);
        assert_eq!(r_err.history_samples[2].quality, SampleQuality::ReadError);

        let proc_stat = dir.join("stat");
        fs::write(&proc_stat, "cpu  100 0 100 800 0 0 0 0 0 0\n").unwrap();
        let unsup_sensor = SensorSummary {
            readings: Vec::new(),
            cpu_package_temp_c: None,
            hwmon_available: false,
            hwmon_read_error: false,
        };
        let r_base = collector.sample_from_paths_with_quality(
            &proc_stat,
            &missing_sys,
            &missing_cpuinfo,
            &unsup_sensor,
        );
        assert_eq!(
            r_base.history_samples[0].quality,
            SampleQuality::PendingBaseline
        );
        assert_eq!(
            r_base.history_samples[1].quality,
            SampleQuality::Unsupported
        );
        assert_eq!(
            r_base.history_samples[2].quality,
            SampleQuality::Unsupported
        );

        fs::write(&proc_stat, "cpu  200 0 200 1600 0 0 0 0 0 0\n").unwrap();
        let ok_sensor = SensorSummary {
            readings: Vec::new(),
            cpu_package_temp_c: Some(48.5),
            hwmon_available: true,
            hwmon_read_error: false,
        };
        let r_ok = collector.sample_from_paths_with_quality(
            &proc_stat,
            &missing_sys,
            &missing_cpuinfo,
            &ok_sensor,
        );
        assert_eq!(r_ok.history_samples[0].quality, SampleQuality::Ok(20.0));
        assert_eq!(r_ok.history_samples[2].quality, SampleQuality::Ok(48.5));

        let _ = fs::remove_dir_all(&dir);
    }
}
