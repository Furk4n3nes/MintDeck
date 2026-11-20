//! Shared data models for Phase 5 live system monitoring.
//!
//! Unavailable hardware metrics or sensors are represented explicitly as `None`
//! (JSON `null`) — never fabricated.

use serde::{Deserialize, Serialize};

/// Quality classification for a single sampled history metric.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SampleQuality {
    Ok(f64),
    PendingBaseline,
    Unsupported,
    ReadError,
}

impl SampleQuality {
    /// Returns `Ok(v)` when `v.is_finite()`, otherwise `ReadError`.
    pub fn from_finite(v: f64) -> Self {
        if v.is_finite() {
            Self::Ok(v)
        } else {
            Self::ReadError
        }
    }
}

/// Internal per-tick metric sample with source, unit, and quality metadata
/// for Phase 6.2+ history aggregation (never serialized to REST/WS snapshots).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryMetricSample {
    pub metric_key: &'static str,
    pub source: String,
    pub unit: &'static str,
    pub quality: SampleQuality,
}

/// Internal tick bundle carrying a timestamp and its `HistoryMetricSample` list.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryTick {
    pub timestamp_ms: i64,
    pub samples: Vec<HistoryMetricSample>,
}

/// Subscribable monitoring data categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MonitoringCategory {
    Cpu,
    Memory,
    Disk,
    Network,
    Processes,
    Gpu,
    Sensors,
}

impl MonitoringCategory {
    pub const ALL: &'static [MonitoringCategory] = &[
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Processes,
        Self::Gpu,
        Self::Sensors,
    ];

    pub fn parse_strict(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cpu" => Some(Self::Cpu),
            "memory" => Some(Self::Memory),
            "disk" => Some(Self::Disk),
            "network" => Some(Self::Network),
            "processes" => Some(Self::Processes),
            "gpu" => Some(Self::Gpu),
            "sensors" => Some(Self::Sensors),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CpuMetrics {
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub total_usage_percent: Option<f32>,
    pub logical_cores: usize,
    pub frequency_ghz: Option<f32>,
    pub temperature_celsius: Option<f32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub usage_percent: f32,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiskMountMetrics {
    pub device: String,
    pub mount_point: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub usage_percent: f32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiskMetrics {
    pub mounts: Vec<DiskMountMetrics>,
    pub read_bytes_per_sec: Option<u64>,
    pub write_bytes_per_sec: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NetworkInterfaceMetrics {
    pub name: String,
    pub link_state: String,
    pub rx_bytes_total: u64,
    pub tx_bytes_total: u64,
    pub rx_bytes_per_sec: Option<u64>,
    pub tx_bytes_per_sec: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub user: String,
    pub cpu_percent: Option<f32>,
    pub memory_bytes: u64,
    pub memory_mb: f32,
    pub memory_percent: Option<f32>,
    pub state: String,
    pub start_time_ticks: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GpuMetrics {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_celsius: Option<f32>,
    pub clock_mhz: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SensorReading {
    pub chip: String,
    pub label: String,
    pub category: String,
    pub kind: String,
    pub value: f32,
    pub unit: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MonitoringSnapshot {
    pub timestamp_ms: i64,
    pub collector_running: bool,
    pub cpu: CpuMetrics,
    pub memory: MemoryMetrics,
    pub disk: DiskMetrics,
    pub network: Vec<NetworkInterfaceMetrics>,
    pub processes: Vec<ProcessInfo>,
    pub gpus: Vec<GpuMetrics>,
    pub sensors: Vec<SensorReading>,
}

/// Filtered payload containing only the categories subscribed by a client.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FilteredMonitoringPayload {
    pub timestamp_ms: i64,
    pub collector_running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<CpuMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<DiskMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Vec<NetworkInterfaceMetrics>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processes: Option<Vec<ProcessInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpus: Option<Vec<GpuMetrics>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensors: Option<Vec<SensorReading>>,
}

impl MonitoringSnapshot {
    pub fn filter_categories(
        &self,
        categories: &[MonitoringCategory],
    ) -> FilteredMonitoringPayload {
        let has = |c: MonitoringCategory| categories.contains(&c);
        FilteredMonitoringPayload {
            timestamp_ms: self.timestamp_ms,
            collector_running: self.collector_running,
            cpu: if has(MonitoringCategory::Cpu) {
                Some(self.cpu.clone())
            } else {
                None
            },
            memory: if has(MonitoringCategory::Memory) {
                Some(self.memory.clone())
            } else {
                None
            },
            disk: if has(MonitoringCategory::Disk) {
                Some(self.disk.clone())
            } else {
                None
            },
            network: if has(MonitoringCategory::Network) {
                Some(self.network.clone())
            } else {
                None
            },
            processes: if has(MonitoringCategory::Processes) {
                Some(self.processes.clone())
            } else {
                None
            },
            gpus: if has(MonitoringCategory::Gpu) {
                Some(self.gpus.clone())
            } else {
                None
            },
            sensors: if has(MonitoringCategory::Sensors) {
                Some(self.sensors.clone())
            } else {
                None
            },
        }
    }
}

impl FilteredMonitoringPayload {
    /// Returns a delta payload containing only the subscribed categories whose
    /// values changed compared to `prev`, or `None` if nothing changed.
    pub fn diff_from(&self, prev: &Self) -> Option<Self> {
        let cpu = if self.cpu != prev.cpu {
            self.cpu.clone()
        } else {
            None
        };
        let memory = if self.memory != prev.memory {
            self.memory.clone()
        } else {
            None
        };
        let disk = if self.disk != prev.disk {
            self.disk.clone()
        } else {
            None
        };
        let network = if self.network != prev.network {
            self.network.clone()
        } else {
            None
        };
        let processes = if self.processes != prev.processes {
            self.processes.clone()
        } else {
            None
        };
        let gpus = if self.gpus != prev.gpus {
            self.gpus.clone()
        } else {
            None
        };
        let sensors = if self.sensors != prev.sensors {
            self.sensors.clone()
        } else {
            None
        };

        let any_changed = self.collector_running != prev.collector_running
            || cpu.is_some()
            || memory.is_some()
            || disk.is_some()
            || network.is_some()
            || processes.is_some()
            || gpus.is_some()
            || sensors.is_some();

        if !any_changed {
            return None;
        }

        Some(Self {
            timestamp_ms: self.timestamp_ms,
            collector_running: self.collector_running,
            cpu,
            memory,
            disk,
            network,
            processes,
            gpus,
            sensors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payload(ts: i64, cpu_usage: f32, used_mem: u64) -> FilteredMonitoringPayload {
        FilteredMonitoringPayload {
            timestamp_ms: ts,
            collector_running: true,
            cpu: Some(CpuMetrics {
                vendor: Some("Test".to_string()),
                model: Some("CPU".to_string()),
                total_usage_percent: Some(cpu_usage),
                logical_cores: 4,
                frequency_ghz: Some(2.5),
                temperature_celsius: Some(50.0),
            }),
            memory: Some(MemoryMetrics {
                total_bytes: 16_000,
                used_bytes: used_mem,
                available_bytes: 16_000 - used_mem,
                usage_percent: (used_mem as f32 / 16_000.0) * 100.0,
                swap_total_bytes: 0,
                swap_used_bytes: 0,
            }),
            disk: None,
            network: None,
            processes: None,
            gpus: None,
            sensors: None,
        }
    }

    #[test]
    fn diff_from_returns_none_when_identical_except_timestamp() {
        let prev = sample_payload(1_000, 20.0, 4_000);
        let curr = sample_payload(2_000, 20.0, 4_000);
        assert!(curr.diff_from(&prev).is_none());
    }

    #[test]
    fn diff_from_includes_only_changed_categories() {
        let prev = sample_payload(1_000, 20.0, 4_000);
        let curr = sample_payload(2_000, 35.0, 4_000);
        let delta = curr.diff_from(&prev).expect("cpu changed");
        assert!(delta.cpu.is_some());
        assert!(delta.memory.is_none());
        assert_eq!(delta.timestamp_ms, 2_000);
    }
}
