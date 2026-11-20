//! Shared Linux system and hardware monitoring engine (Phase 5).

pub mod collector;
pub mod cpu;
pub mod disk;
pub mod gpu;
pub mod history;
pub mod memory;
pub mod models;
pub mod network;
pub mod processes;
pub mod sensors;

pub use collector::{MonitoringService, DEFAULT_SAMPLE_INTERVAL};
pub use history::MonitoringHistoryService;
pub use models::{
    FilteredMonitoringPayload, HistoryMetricSample, HistoryTick, MonitoringCategory,
    MonitoringSnapshot, SampleQuality,
};
