//! Linux process list collector (`/proc/<pid>/{stat,status}`).
//!
//! Read-only monitoring only (no root/sudo, no process termination):
//! - Computes per-process `cpu_percent` from `/proc/<pid>/stat` (`utime + stime`)
//!   deltas against total `/proc/stat` CPU jiffies (first sample -> `None`).
//! - Computes `memory_mb` and `memory_percent` against total system RAM.
//! - Silently skips unreadable or exited PIDs and prunes dead PIDs from cache.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::monitoring::models::ProcessInfo;

const MAX_REPORTED_PROCESSES: usize = 35;
const TOP_PER_AXIS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSortBy {
    Cpu,
    Memory,
}

#[derive(Default)]
pub struct ProcessCollector {
    prev_proc_ticks: HashMap<u32, u64>,
    prev_total_cpu_jiffies: Option<u64>,
}

impl ProcessCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self, total_ram_bytes: u64) -> Vec<ProcessInfo> {
        let total_jiffies = read_total_cpu_jiffies(Path::new("/proc/stat"));
        self.sample_from_paths(Path::new("/proc"), total_jiffies, total_ram_bytes)
    }

    /// Testable process sampler reading from explicit `/proc` root and CPU jiffies.
    pub fn sample_from_paths(
        &mut self,
        proc_root: &Path,
        total_cpu_jiffies: Option<u64>,
        total_ram_bytes: u64,
    ) -> Vec<ProcessInfo> {
        let Ok(entries) = fs::read_dir(proc_root) else {
            return Vec::new();
        };

        let total_delta = match (self.prev_total_cpu_jiffies, total_cpu_jiffies) {
            (Some(prev), Some(curr)) if curr > prev => Some(curr - prev),
            _ => None,
        };

        let mut next_ticks = HashMap::new();
        let mut all = Vec::new();

        for entry in entries.flatten() {
            let name_os = entry.file_name();
            let Some(name_str) = name_os.to_str() else {
                continue;
            };
            let Ok(pid) = name_str.parse::<u32>() else {
                continue;
            };
            if let Some((mut info, proc_ticks)) =
                read_process_info(pid, &entry.path(), total_ram_bytes)
            {
                if let Some(ticks) = proc_ticks {
                    if let (Some(prev_t), Some(tot_d)) =
                        (self.prev_proc_ticks.get(&pid).copied(), total_delta)
                    {
                        if ticks >= prev_t && tot_d > 0 {
                            let pct = ((ticks - prev_t) as f64 / tot_d as f64) * 100.0;
                            info.cpu_percent =
                                Some((pct.clamp(0.0, 100.0) * 10.0).round() as f32 / 10.0);
                        }
                    }
                    next_ticks.insert(pid, ticks);
                }
                all.push(info);
            }
        }

        self.prev_proc_ticks = next_ticks;
        if total_cpu_jiffies.is_some() {
            self.prev_total_cpu_jiffies = total_cpu_jiffies;
        }

        select_top_processes(all)
    }
}

/// Selects top processes by CPU (primary default) plus top processes by RAM
/// (deduped) so clients can toggle between CPU and RAM sorting seamlessly.
pub fn select_top_processes(mut all: Vec<ProcessInfo>) -> Vec<ProcessInfo> {
    sort_processes(&mut all, ProcessSortBy::Cpu);
    let mut selected = Vec::with_capacity(MAX_REPORTED_PROCESSES);
    let mut seen = HashSet::new();

    for p in all.iter().take(TOP_PER_AXIS) {
        if seen.insert(p.pid) {
            selected.push(p.clone());
        }
    }

    sort_processes(&mut all, ProcessSortBy::Memory);
    for p in all.into_iter().take(TOP_PER_AXIS) {
        if selected.len() >= MAX_REPORTED_PROCESSES {
            break;
        }
        if seen.insert(p.pid) {
            selected.push(p);
        }
    }

    sort_processes(&mut selected, ProcessSortBy::Cpu);
    selected
}

pub fn sort_processes(list: &mut [ProcessInfo], sort_by: ProcessSortBy) {
    match sort_by {
        ProcessSortBy::Cpu => {
            list.sort_by(|a, b| {
                let ac = a.cpu_percent.unwrap_or(-1.0);
                let bc = b.cpu_percent.unwrap_or(-1.0);
                bc.total_cmp(&ac)
                    .then_with(|| b.memory_bytes.cmp(&a.memory_bytes))
            });
        }
        ProcessSortBy::Memory => {
            list.sort_by(|a, b| {
                b.memory_bytes.cmp(&a.memory_bytes).then_with(|| {
                    b.cpu_percent
                        .unwrap_or(-1.0)
                        .total_cmp(&a.cpu_percent.unwrap_or(-1.0))
                })
            });
        }
    }
}

fn read_total_cpu_jiffies(proc_stat_path: &Path) -> Option<u64> {
    let content = fs::read_to_string(proc_stat_path).ok()?;
    let line = content.lines().find(|l| l.starts_with("cpu "))?;
    let sum: u64 = line
        .strip_prefix("cpu ")?
        .split_whitespace()
        .filter_map(|s| s.parse::<u64>().ok())
        .sum();
    Some(sum)
}

fn read_process_info(
    pid: u32,
    proc_dir: &Path,
    total_ram_bytes: u64,
) -> Option<(ProcessInfo, Option<u64>)> {
    let status = fs::read_to_string(proc_dir.join("status")).ok()?;
    let mut name = String::new();
    let mut state = "unknown".to_string();
    let mut uid_str = "unknown".to_string();
    let mut vm_rss_kb = 0u64;

    for line in status.lines() {
        if let Some(v) = line.strip_prefix("Name:") {
            name = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("State:") {
            state = v.split_whitespace().next().unwrap_or("unknown").to_string();
        } else if let Some(v) = line.strip_prefix("Uid:") {
            uid_str = v
                .split_whitespace()
                .next()
                .map(|u| format!("uid:{u}"))
                .unwrap_or_else(|| "unknown".to_string());
        } else if let Some(v) = line.strip_prefix("VmRSS:") {
            vm_rss_kb = v
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }

    if name.is_empty() {
        return None;
    }

    let (proc_ticks, start_time_ticks) = fs::read_to_string(proc_dir.join("stat"))
        .ok()
        .and_then(|stat| {
            let after_comm = stat.rsplit_once(')')?.1;
            let fields: Vec<&str> = after_comm.split_whitespace().collect();
            // After ')': index 0=state, 11=utime, 12=stime, 19=starttime
            let utime = fields.get(11)?.parse::<u64>().ok()?;
            let stime = fields.get(12)?.parse::<u64>().ok()?;
            let start = fields.get(19).and_then(|s| s.parse::<u64>().ok());
            Some((Some(utime.saturating_add(stime)), start))
        })
        .unwrap_or((None, None));

    let memory_bytes = vm_rss_kb.saturating_mul(1024);
    let memory_mb = ((memory_bytes as f64 / 1_048_576.0) * 10.0).round() as f32 / 10.0;
    let memory_percent = if total_ram_bytes > 0 {
        Some(((memory_bytes as f64 / total_ram_bytes as f64) * 1000.0).round() as f32 / 10.0)
    } else {
        None
    };

    Some((
        ProcessInfo {
            pid,
            name,
            user: uid_str,
            cpu_percent: None,
            memory_bytes,
            memory_mb,
            memory_percent,
            state,
            start_time_ticks,
        },
        proc_ticks,
    ))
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
            "mintdeck-proc-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn write_mock_proc(root: &Path, pid: u32, name: &str, rss_kb: u64, utime: u64, stime: u64) {
        let pdir = root.join(pid.to_string());
        fs::create_dir_all(&pdir).unwrap();
        fs::write(
            pdir.join("status"),
            format!("Name:\t{name}\nState:\tR (running)\nUid:\t1000\t1000\nVmRSS:\t{rss_kb} kB\n"),
        )
        .unwrap();
        // 20 fields after ')': state(0) .. utime(11) stime(12) .. starttime(19)
        let mut fields = vec!["R".to_string()];
        for i in 1..=20 {
            match i {
                11 => fields.push(utime.to_string()),
                12 => fields.push(stime.to_string()),
                19 => fields.push("12345".to_string()),
                _ => fields.push("0".to_string()),
            }
        }
        fs::write(
            pdir.join("stat"),
            format!("{pid} ({name}) {}", fields.join(" ")),
        )
        .unwrap();
    }

    #[test]
    fn process_collector_computes_cpu_ram_percent_sorts_and_skips_unreadable() {
        let dir = unique_temp_dir("mock");
        write_mock_proc(&dir, 100, "high-ram", 512 * 1024, 10, 0);
        write_mock_proc(&dir, 200, "high-cpu", 64 * 1024, 10, 0);
        // Unreadable/broken pid dir with no status file -> must be skipped silently.
        fs::create_dir_all(dir.join("300")).unwrap();

        let total_ram = 1024 * 1024 * 1024; // 1 GiB
        let mut pc = ProcessCollector::new();

        // First sample -> cpu_percent is None (never fabricates initial CPU%).
        let s1 = pc.sample_from_paths(&dir, Some(1000), total_ram);
        assert_eq!(s1.len(), 2);
        assert!(s1.iter().all(|p| p.cpu_percent.is_none()));

        // Second sample: total jiffies +1000; high-cpu +250 (25%), high-ram +50 (5%).
        write_mock_proc(&dir, 100, "high-ram", 512 * 1024, 60, 0);
        write_mock_proc(&dir, 200, "high-cpu", 64 * 1024, 210, 50);

        let mut s2 = pc.sample_from_paths(&dir, Some(2000), total_ram);
        assert_eq!(s2[0].name, "high-cpu");
        assert_eq!(s2[0].cpu_percent, Some(25.0));
        assert_eq!(s2[0].memory_mb, 64.0);
        assert_eq!(s2[0].memory_percent, Some(6.3));

        // Sort by memory -> high-ram (512 MB, 50%) moves first.
        sort_processes(&mut s2, ProcessSortBy::Memory);
        assert_eq!(s2[0].name, "high-ram");
        assert_eq!(s2[0].memory_mb, 512.0);
        assert_eq!(s2[0].memory_percent, Some(50.0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_process_sampler_handles_permissions_gracefully() {
        let mut pc = ProcessCollector::new();
        let procs = pc.sample(1024 * 1024 * 1024);
        assert!(!procs.is_empty());
        assert!(procs.len() <= MAX_REPORTED_PROCESSES);
    }
}
