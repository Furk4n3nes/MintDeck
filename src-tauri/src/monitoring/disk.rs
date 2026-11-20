//! Linux disk mount usage (`statvfs` + `/proc/mounts`) and I/O throughput (`/proc/diskstats`).

use std::collections::HashSet;
use std::ffi::CString;
use std::fs;
use std::time::Instant;

use crate::monitoring::models::{
    DiskMetrics, DiskMountMetrics, HistoryMetricSample, SampleQuality,
};

pub struct DiskSampleResult {
    pub metrics: DiskMetrics,
    pub history_samples: Vec<HistoryMetricSample>,
}

const IGNORED_FS_TYPES: &[&str] = &[
    "proc",
    "sysfs",
    "tmpfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "pstore",
    "securityfs",
    "debugfs",
    "tracefs",
    "fusectl",
    "configfs",
    "hugetlbfs",
    "mqueue",
    "autofs",
    "overlay",
    "squashfs",
    "nsfs",
    "efivarfs",
    "ramfs",
    "rpc_pipefs",
];

#[derive(Default)]
pub struct DiskCollector {
    prev_io: Option<(u64, u64, Instant)>,
}

impl DiskCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self) -> DiskMetrics {
        self.sample_with_quality().metrics
    }

    pub fn sample_with_quality(&mut self) -> DiskSampleResult {
        let mounts = collect_mounts();
        let (read_bytes_per_sec, write_bytes_per_sec, read_q, write_q) = self.sample_io_rates();
        DiskSampleResult {
            metrics: DiskMetrics {
                mounts,
                read_bytes_per_sec,
                write_bytes_per_sec,
            },
            history_samples: vec![
                HistoryMetricSample {
                    metric_key: "disk.read_speed",
                    source: "disk:total".to_string(),
                    unit: "bytes/sec",
                    quality: read_q,
                },
                HistoryMetricSample {
                    metric_key: "disk.write_speed",
                    source: "disk:total".to_string(),
                    unit: "bytes/sec",
                    quality: write_q,
                },
            ],
        }
    }

    fn sample_io_rates(&mut self) -> (Option<u64>, Option<u64>, SampleQuality, SampleQuality) {
        let Some((read_bytes, write_bytes)) = read_total_disk_io_bytes() else {
            return (
                None,
                None,
                SampleQuality::ReadError,
                SampleQuality::ReadError,
            );
        };
        let now = Instant::now();
        let res = match self.prev_io {
            Some((prev_r, prev_w, prev_t)) => {
                let elapsed = now.saturating_duration_since(prev_t).as_secs_f64();
                if elapsed > 0.05 && read_bytes >= prev_r && write_bytes >= prev_w {
                    let r = ((read_bytes - prev_r) as f64 / elapsed).round() as u64;
                    let w = ((write_bytes - prev_w) as f64 / elapsed).round() as u64;
                    (
                        Some(r),
                        Some(w),
                        SampleQuality::from_finite(r as f64),
                        SampleQuality::from_finite(w as f64),
                    )
                } else {
                    (
                        None,
                        None,
                        SampleQuality::PendingBaseline,
                        SampleQuality::PendingBaseline,
                    )
                }
            }
            None => (
                None,
                None,
                SampleQuality::PendingBaseline,
                SampleQuality::PendingBaseline,
            ),
        };
        self.prev_io = Some((read_bytes, write_bytes, now));
        res
    }
}

fn collect_mounts() -> Vec<DiskMountMetrics> {
    let Ok(content) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut seen_mounts = HashSet::new();
    let mut out = Vec::new();

    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let (Some(device), Some(mount_point), Some(fs_type)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !device.starts_with('/') || IGNORED_FS_TYPES.contains(&fs_type) {
            continue;
        }
        if !seen_mounts.insert(mount_point.to_string()) {
            continue;
        }
        if let Some((total, available)) = statvfs_bytes(mount_point) {
            if total == 0 {
                continue;
            }
            let used = total.saturating_sub(available);
            let usage_percent = ((used as f64 / total as f64) * 1000.0).round() as f32 / 10.0;
            out.push(DiskMountMetrics {
                device: device.to_string(),
                mount_point: mount_point.to_string(),
                fs_type: fs_type.to_string(),
                total_bytes: total,
                used_bytes: used,
                available_bytes: available,
                usage_percent,
            });
        }
    }

    out
}

#[cfg(unix)]
fn statvfs_bytes(path: &str) -> Option<(u64, u64)> {
    let c_path = CString::new(path).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    let frsize = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    let total = stat.f_blocks.saturating_mul(frsize);
    let available = stat.f_bavail.saturating_mul(frsize);
    Some((total, available))
}

#[cfg(not(unix))]
fn statvfs_bytes(_path: &str) -> Option<(u64, u64)> {
    None
}

fn read_total_disk_io_bytes() -> Option<(u64, u64)> {
    let content = fs::read_to_string("/proc/diskstats").ok()?;
    let mut read_sectors = 0u64;
    let mut write_sectors = 0u64;

    for line in content.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 10 {
            continue;
        }
        let dev = fields[2];
        // Aggregate whole block devices (sd*, nvme*n*, vd*, mmcblk*) without double-counting partitions.
        let is_whole_disk = (dev.starts_with("sd") && dev.len() == 3)
            || (dev.starts_with("vd") && dev.len() == 3)
            || (dev.starts_with("nvme") && !dev.contains('p'));
        if !is_whole_disk {
            continue;
        }
        if let (Ok(r), Ok(w)) = (fields[5].parse::<u64>(), fields[9].parse::<u64>()) {
            read_sectors = read_sectors.saturating_add(r);
            write_sectors = write_sectors.saturating_add(w);
        }
    }

    Some((
        read_sectors.saturating_mul(512),
        write_sectors.saturating_mul(512),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_collector_reports_consistent_mounts_and_no_fake_initial_io() {
        let mut collector = DiskCollector::new();
        let first = collector.sample_with_quality();
        assert!(first.metrics.read_bytes_per_sec.is_none());
        assert!(first.metrics.write_bytes_per_sec.is_none());
        assert_eq!(first.history_samples.len(), 2);
        assert_eq!(first.history_samples[0].source, "disk:total");
        assert_eq!(first.history_samples[0].unit, "bytes/sec");
        assert_eq!(first.history_samples[1].source, "disk:total");
        assert_eq!(first.history_samples[1].unit, "bytes/sec");
        for m in &first.metrics.mounts {
            assert_eq!(m.used_bytes + m.available_bytes, m.total_bytes);
            assert!((0.0..=100.0).contains(&m.usage_percent));
        }
    }
}
