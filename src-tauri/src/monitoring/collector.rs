//! Central shared monitoring collector and bounded broadcast publisher.
//!
//! Architecture & performance guarantees:
//! - Single shared sampling loop for all connected clients and the desktop UI.
//! - Blocking `/proc` and `/sys` I/O runs inside `tokio::task::spawn_blocking`.
//! - Bounded `tokio::sync::broadcast` channel (`capacity = 16`) ensures slow
//!   clients can lag without ever blocking the central collector.
//! - Zero per-second SQLite writes (avoids unnecessary disk I/O / fsync).
//! - Clean shutdown via `CancellationToken`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};

use crate::monitoring::cpu::CpuCollector;
use crate::monitoring::disk::DiskCollector;
use crate::monitoring::gpu;
use crate::monitoring::memory;
use crate::monitoring::models::{
    CpuMetrics, DiskMetrics, GpuMetrics, HistoryMetricSample, HistoryTick, MemoryMetrics,
    MonitoringSnapshot, ProcessInfo,
};
use crate::monitoring::network::NetworkCollector;
use crate::monitoring::processes::ProcessCollector;
use crate::monitoring::sensors;

/// Default central monitoring sampling interval (1 second).
pub const DEFAULT_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// Bounded broadcast channel capacity so slow WS consumers never block sampling.
const BROADCAST_CAPACITY: usize = 16;

/// Refresh process list and `nvidia-smi` every N ticks to keep CPU overhead low.
const PROCESS_REFRESH_TICKS: u64 = 2;
const GPU_SUBPROCESS_TICKS: u64 = 2;

struct CollectorInnerState {
    cpu: CpuCollector,
    disk: DiskCollector,
    network: NetworkCollector,
    processes: ProcessCollector,
    cached_processes: Vec<ProcessInfo>,
    cached_nvidia_gpus: Vec<GpuMetrics>,
    tick: u64,
}

impl CollectorInnerState {
    fn new() -> Self {
        Self {
            cpu: CpuCollector::new(),
            disk: DiskCollector::new(),
            network: NetworkCollector::new(),
            processes: ProcessCollector::new(),
            cached_processes: Vec::new(),
            cached_nvidia_gpus: Vec::new(),
            tick: 0,
        }
    }

    fn collect_once(&mut self, running: bool) -> (MonitoringSnapshot, HistoryTick) {
        let sensor_summary = sensors::sample_sensors();
        let cpu_res = self.cpu.sample_with_quality(&sensor_summary);
        let mem_res = memory::sample_memory_with_quality();
        let disk_res = self.disk.sample_with_quality();
        let net_res = self.network.sample_with_quality();

        let allow_nvidia_smi = self.tick % GPU_SUBPROCESS_TICKS == 0;
        let gpu_res = gpu::sample_gpus_with_quality(allow_nvidia_smi, &mut self.cached_nvidia_gpus);

        if self.tick % PROCESS_REFRESH_TICKS == 0 || self.cached_processes.is_empty() {
            self.cached_processes = self.processes.sample(mem_res.metrics.total_bytes);
        }
        self.tick = self.tick.saturating_add(1);

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let mut history_samples: Vec<HistoryMetricSample> = Vec::with_capacity(
            cpu_res.history_samples.len()
                + mem_res.history_samples.len()
                + disk_res.history_samples.len()
                + net_res.history_samples.len()
                + gpu_res.history_samples.len(),
        );
        history_samples.extend(cpu_res.history_samples);
        history_samples.extend(mem_res.history_samples);
        history_samples.extend(disk_res.history_samples);
        history_samples.extend(net_res.history_samples);
        history_samples.extend(gpu_res.history_samples);

        let snapshot = MonitoringSnapshot {
            timestamp_ms,
            collector_running: running,
            cpu: cpu_res.metrics,
            memory: mem_res.metrics,
            disk: disk_res.metrics,
            network: net_res.interfaces,
            processes: self.cached_processes.clone(),
            gpus: gpu_res.gpus,
            sensors: sensor_summary.readings,
        };
        let history_tick = HistoryTick {
            timestamp_ms,
            samples: history_samples,
        };

        (snapshot, history_tick)
    }
}

/// Shared monitoring service managed by `AppState` and reused by desktop IPC,
/// HTTP REST, and all WebSocket clients.
pub struct MonitoringService {
    inner: Arc<Mutex<CollectorInnerState>>,
    latest: Arc<RwLock<Arc<MonitoringSnapshot>>>,
    latest_history: Arc<RwLock<Arc<HistoryTick>>>,
    tx: broadcast::Sender<Arc<MonitoringSnapshot>>,
    history_tx: broadcast::Sender<Arc<HistoryTick>>,
    running: Arc<AtomicBool>,
    sample_count: Arc<AtomicU64>,
    task_handle: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl Default for MonitoringService {
    fn default() -> Self {
        Self::new()
    }
}

impl MonitoringService {
    pub fn new() -> Self {
        let mut inner = CollectorInnerState::new();
        // Initial baseline sample (CPU usage and network/disk/process rates remain None).
        let (initial_snap, initial_history) = inner.collect_once(false);
        let initial = Arc::new(initial_snap);
        let initial_hist = Arc::new(initial_history);
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let (history_tx, _) = broadcast::channel(BROADCAST_CAPACITY);

        Self {
            inner: Arc::new(Mutex::new(inner)),
            latest: Arc::new(RwLock::new(initial)),
            latest_history: Arc::new(RwLock::new(initial_hist)),
            tx,
            history_tx,
            running: Arc::new(AtomicBool::new(false)),
            sample_count: Arc::new(AtomicU64::new(1)),
            task_handle: tokio::sync::Mutex::new(None),
        }
    }

    /// Starts the single background sampling loop only if `enabled` is true.
    pub async fn start_if_enabled(
        &self,
        enabled: bool,
        interval: Duration,
        shutdown_token: CancellationToken,
    ) -> bool {
        if !enabled {
            info!("Central system monitoring collector is disabled by monitoring_enabled setting");
            return false;
        }
        self.start(interval, shutdown_token).await;
        true
    }

    /// Starts the single background sampling loop (idempotent).
    pub async fn start(&self, interval: Duration, shutdown_token: CancellationToken) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }

        let inner = Arc::clone(&self.inner);
        let latest = Arc::clone(&self.latest);
        let latest_history = Arc::clone(&self.latest_history);
        let tx = self.tx.clone();
        let history_tx = self.history_tx.clone();
        let running = Arc::clone(&self.running);
        let sample_count = Arc::clone(&self.sample_count);

        info!(
            interval_ms = interval.as_millis() as u64,
            "Starting central system monitoring collector"
        );

        let handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    _ = shutdown_token.cancelled() => {
                        debug!("Monitoring collector cancelled by shutdown token");
                        break;
                    }
                    _ = ticker.tick() => {
                        let inner_clone = Arc::clone(&inner);
                        let sampled = tokio::task::spawn_blocking(move || {
                            let mut guard = inner_clone.lock().ok()?;
                            Some(guard.collect_once(true))
                        })
                        .await;

                        if let Ok(Some((snap, hist))) = sampled {
                            let arc_snap = Arc::new(snap);
                            let arc_hist = Arc::new(hist);
                            if let Ok(mut w) = latest.write() {
                                *w = Arc::clone(&arc_snap);
                            }
                            if let Ok(mut hw) = latest_history.write() {
                                *hw = Arc::clone(&arc_hist);
                            }
                            sample_count.fetch_add(1, Ordering::Relaxed);
                            let _ = tx.send(arc_snap);
                            let _ = history_tx.send(arc_hist);
                        }
                    }
                }
            }

            running.store(false, Ordering::Release);
            info!("Central system monitoring collector stopped");
        });

        let mut guard = self.task_handle.lock().await;
        *guard = Some(handle);
    }

    /// Waits for the background collector task to terminate cleanly.
    pub async fn wait_stopped(&self) {
        let handle = {
            let mut guard = self.task_handle.lock().await;
            guard.take()
        };
        if let Some(h) = handle {
            let _ = h.await;
        }
        self.running.store(false, Ordering::Release);
    }

    /// Returns the most recent cached monitoring snapshot without triggering a new OS scan.
    pub fn latest_snapshot(&self) -> Arc<MonitoringSnapshot> {
        self.latest
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::new(empty_snapshot()))
    }

    /// Subscribes to live monitoring snapshot broadcasts (bounded, non-blocking for collector).
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<MonitoringSnapshot>> {
        self.tx.subscribe()
    }

    /// Returns the most recent internal `HistoryTick` (with `SampleQuality` metadata).
    pub fn latest_history_samples(&self) -> Arc<HistoryTick> {
        self.latest_history
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| {
                Arc::new(HistoryTick {
                    timestamp_ms: 0,
                    samples: Vec::new(),
                })
            })
    }

    /// Subscribes to internal per-tick `HistoryTick` broadcasts for Phase 6.2 aggregation.
    pub fn subscribe_history(&self) -> broadcast::Receiver<Arc<HistoryTick>> {
        self.history_tx.subscribe()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn sample_count(&self) -> u64 {
        self.sample_count.load(Ordering::Relaxed)
    }
}

fn empty_snapshot() -> MonitoringSnapshot {
    MonitoringSnapshot {
        timestamp_ms: 0,
        collector_running: false,
        cpu: CpuMetrics {
            vendor: None,
            model: None,
            total_usage_percent: None,
            logical_cores: 0,
            frequency_ghz: None,
            temperature_celsius: None,
        },
        memory: MemoryMetrics {
            total_bytes: 0,
            used_bytes: 0,
            available_bytes: 0,
            usage_percent: 0.0,
            swap_total_bytes: 0,
            swap_used_bytes: 0,
        },
        disk: DiskMetrics {
            mounts: Vec::new(),
            read_bytes_per_sec: None,
            write_bytes_per_sec: None,
        },
        network: Vec::new(),
        processes: Vec::new(),
        gpus: Vec::new(),
        sensors: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitoring::models::SampleQuality;

    #[tokio::test]
    async fn start_if_enabled_respects_false_setting_and_stays_stopped() {
        let svc = MonitoringService::new();
        let token = CancellationToken::new();

        let started = svc
            .start_if_enabled(false, Duration::from_millis(50), token.clone())
            .await;
        assert!(!started);
        assert!(!svc.is_running());
        assert!(!svc.latest_snapshot().collector_running);

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(svc.sample_count(), 1);
        assert!(!svc.is_running());

        let started_true = svc
            .start_if_enabled(true, Duration::from_millis(50), token.clone())
            .await;
        assert!(started_true);
        assert!(svc.is_running());

        token.cancel();
        svc.wait_stopped().await;
        assert!(!svc.is_running());
    }

    #[test]
    fn initial_history_samples_classify_pending_baseline_and_exclude_processes() {
        let svc = MonitoringService::new();
        let tick = svc.latest_history_samples();
        assert!(!tick.samples.is_empty());

        let cpu_usage = tick
            .samples
            .iter()
            .find(|s| s.metric_key == "cpu.usage")
            .expect("cpu.usage sample");
        assert_eq!(cpu_usage.quality, SampleQuality::PendingBaseline);

        let disk_read = tick
            .samples
            .iter()
            .find(|s| s.metric_key == "disk.read_speed")
            .expect("disk.read_speed sample");
        assert_eq!(disk_read.quality, SampleQuality::PendingBaseline);

        let mem_used = tick
            .samples
            .iter()
            .find(|s| s.metric_key == "memory.used")
            .expect("memory.used sample");
        assert!(matches!(mem_used.quality, SampleQuality::Ok(_)));

        // Top Processes must NEVER be included in history_samples.
        assert!(!tick
            .samples
            .iter()
            .any(|s| s.metric_key.starts_with("process")));
    }
}
