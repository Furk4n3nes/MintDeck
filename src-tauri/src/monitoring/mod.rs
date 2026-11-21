//! Shared Linux system and hardware monitoring engine (Phase 5).

pub mod collector;
pub mod cpu;
pub mod disk;
pub mod gpu;
pub mod history;
pub mod history_query;
pub mod memory;
pub mod models;
pub mod network;
pub mod processes;
pub mod sensors;

pub use collector::{MonitoringService, DEFAULT_SAMPLE_INTERVAL};
pub use history::MonitoringHistoryService;
pub use history_query::{
    list_monitoring_history_sources, query_monitoring_history, HistoryQueryResponse,
    HistorySeriesRequest, HistorySourcesResponse,
};
pub use models::{
    FilteredMonitoringPayload, HistoryMetricSample, HistoryTick, MonitoringCategory,
    MonitoringSnapshot, SampleQuality,
};
