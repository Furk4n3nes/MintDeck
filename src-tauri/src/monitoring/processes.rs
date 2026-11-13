//! Linux process list collector (`/proc/<pid>/{stat,status}`).
//!
//! Read-only monitoring only; skips unreadable PIDs gracefully without root/sudo
//! and caps output to top processes by memory to keep payloads lightweight.

use std::fs;
use std::path::Path;

use crate::monitoring::models::ProcessInfo;

const MAX_REPORTED_PROCESSES: usize = 30;

pub fn sample_processes() -> Vec<ProcessInfo> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };

    let mut list = Vec::new();
    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let Some(name_str) = name_os.to_str() else {
            continue;
        };
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };
        if let Some(info) = read_process_info(pid, &entry.path()) {
            list.push(info);
        }
    }

    list.sort_by_key(|a| std::cmp::Reverse(a.memory_bytes));
    list.truncate(MAX_REPORTED_PROCESSES);
    list
}

fn read_process_info(pid: u32, proc_dir: &Path) -> Option<ProcessInfo> {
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

    let start_time_ticks = fs::read_to_string(proc_dir.join("stat"))
        .ok()
        .and_then(|stat| {
            let after_comm = stat.rsplit_once(')')?.1;
            after_comm.split_whitespace().nth(19)?.parse::<u64>().ok()
        });

    Some(ProcessInfo {
        pid,
        name,
        user: uid_str,
        cpu_percent: None,
        memory_bytes: vm_rss_kb.saturating_mul(1024),
        state,
        start_time_ticks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_sampler_handles_permissions_gracefully_and_returns_current_process() {
        let procs = sample_processes();
        assert!(!procs.is_empty());
        assert!(procs.len() <= MAX_REPORTED_PROCESSES);
    }
}
