//! Linux CPU utilization, vendor/model detection, per-core frequencies (GHz),
//! and per-core temperature mapping (`/proc/stat`, `/proc/cpuinfo`, sysfs).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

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
    cached_identity: Option<(Option<String>, Option<String>)>,
}

impl CpuCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Samples host `/proc/stat`, `/proc/cpuinfo`, and `/sys/devices/system/cpu`.
    pub fn sample(
        &mut self,
        cpu_temp_c: Option<f32>,
        per_core_temps: &BTreeMap<usize, f32>,
    ) -> CpuMetrics {
        self.sample_from_paths(
            Path::new("/proc/stat"),
            Path::new("/sys/devices/system/cpu"),
            Path::new("/proc/cpuinfo"),
            cpu_temp_c,
            per_core_temps,
        )
    }

    /// Testable sampler reading from explicit paths (supports mock sysfs/proc).
    pub fn sample_from_paths(
        &mut self,
        proc_stat_path: &Path,
        cpu_sys_root: &Path,
        proc_cpuinfo_path: &Path,
        cpu_temp_c: Option<f32>,
        per_core_temps: &BTreeMap<usize, f32>,
    ) -> CpuMetrics {
        let (vendor, model) = self.load_identity(proc_cpuinfo_path);

        let Ok(content) = fs::read_to_string(proc_stat_path) else {
            return CpuMetrics {
                vendor,
                model,
                total_usage_percent: None,
                logical_cores: 0,
                per_core_usage_percent: Vec::new(),
                frequency_ghz: None,
                per_core_frequency_ghz: Vec::new(),
                temperature_celsius: cpu_temp_c,
                per_core_temperature_celsius: Vec::new(),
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

        let (frequency_ghz, per_core_frequency_ghz) =
            read_cpu_frequencies_ghz(cpu_sys_root, proc_cpuinfo_path, logical_cores);

        let per_core_temperature_celsius = (0..logical_cores)
            .map(|idx| per_core_temps.get(&idx).copied())
            .collect();

        CpuMetrics {
            vendor,
            model,
            total_usage_percent,
            logical_cores,
            per_core_usage_percent,
            frequency_ghz,
            per_core_frequency_ghz,
            temperature_celsius: cpu_temp_c,
            per_core_temperature_celsius,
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

fn read_cpu_frequencies_ghz(
    cpu_sys_root: &Path,
    proc_cpuinfo_path: &Path,
    logical_cores: usize,
) -> (Option<f32>, Vec<Option<f32>>) {
    let mut per_core = Vec::with_capacity(logical_cores);

    for core in 0..logical_cores {
        let cpufreq = cpu_sys_root.join(format!("cpu{core}")).join("cpufreq");
        let khz = read_u64_file(&cpufreq.join("scaling_cur_freq"))
            .or_else(|| read_u64_file(&cpufreq.join("cpuinfo_cur_freq")));
        per_core.push(khz.map(khz_to_ghz));
    }

    // Fallback to `/proc/cpuinfo` (`cpu MHz`) if sysfs cpufreq is unavailable.
    if per_core.iter().all(Option::is_none) {
        let cpuinfo_mhz = parse_cpuinfo_mhz(proc_cpuinfo_path);
        for (idx, slot) in per_core.iter_mut().enumerate() {
            if let Some(&mhz) = cpuinfo_mhz.get(idx) {
                *slot = Some(mhz_to_ghz(mhz));
            }
        }
    }

    let valid: Vec<f32> = per_core.iter().flatten().copied().collect();
    let avg_ghz = if valid.is_empty() {
        None
    } else {
        let sum: f32 = valid.iter().sum();
        Some(((sum / valid.len() as f32) * 100.0).round() / 100.0)
    };

    (avg_ghz, per_core)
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
        let mut core_temps = BTreeMap::new();
        core_temps.insert(0, 52.0);

        let first = collector.sample_from_paths(
            &proc_stat,
            &sys_cpu,
            &proc_cpuinfo,
            Some(55.0),
            &core_temps,
        );
        assert_eq!(first.vendor.as_deref(), Some("AMD"));
        assert_eq!(first.model.as_deref(), Some("AMD Ryzen 5 5600X"));
        assert!(first.total_usage_percent.is_none());
        assert_eq!(first.frequency_ghz, Some(3.7));
        assert_eq!(first.per_core_frequency_ghz, vec![Some(3.6), Some(3.8)]);
        assert_eq!(first.temperature_celsius, Some(55.0));
        assert_eq!(first.per_core_temperature_celsius, vec![Some(52.0), None]);

        // Missing frequency source returns None rather than 0.
        fs::remove_dir_all(&sys_cpu).unwrap();
        let second = collector.sample_from_paths(
            &proc_stat,
            &sys_cpu,
            &proc_cpuinfo,
            None,
            &BTreeMap::new(),
        );
        assert!(second.frequency_ghz.is_none());
        assert_eq!(second.per_core_frequency_ghz, vec![None, None]);

        let _ = fs::remove_dir_all(&dir);
    }
}
