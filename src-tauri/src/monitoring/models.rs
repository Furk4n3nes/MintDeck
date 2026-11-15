//! Shared data models for Phase 5 live system monitoring.
//!
//! Unavailable hardware metrics or sensors are represented explicitly as `None`
//! (JSON `null`) — never fabricated.

use serde::{Deserialize, Serialize};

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
    pub per_core_usage_percent: Vec<f32>,
    pub frequency_ghz: Option<f32>,
    pub per_core_frequency_ghz: Vec<Option<f32>>,
    pub temperature_celsius: Option<f32>,
    pub per_core_temperature_celsius: Vec<Option<f32>>,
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
