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
    CpuMetrics, DiskMetrics, GpuMetrics, MemoryMetrics, MonitoringSnapshot, ProcessInfo,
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

    fn collect_once(&mut self, running: bool) -> MonitoringSnapshot {
        let sensor_summary = sensors::sample_sensors();
        let cpu = self.cpu.sample(sensor_summary.cpu_package_temp_c);
        let mem = memory::sample_memory();
        let disk = self.disk.sample();
        let net = self.network.sample();

        let allow_nvidia_smi = self.tick % GPU_SUBPROCESS_TICKS == 0;
        let gpus = gpu::sample_gpus(allow_nvidia_smi, &mut self.cached_nvidia_gpus);

        if self.tick % PROCESS_REFRESH_TICKS == 0 || self.cached_processes.is_empty() {
            self.cached_processes = self.processes.sample(mem.total_bytes);
        }
        self.tick = self.tick.saturating_add(1);

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        MonitoringSnapshot {
            timestamp_ms,
            collector_running: running,
            cpu,
            memory: mem,
            disk,
            network: net,
            processes: self.cached_processes.clone(),
            gpus,
            sensors: sensor_summary.readings,
        }
    }
}

/// Shared monitoring service managed by `AppState` and reused by desktop IPC,
/// HTTP REST, and all WebSocket clients.
pub struct MonitoringService {
    inner: Arc<Mutex<CollectorInnerState>>,
    latest: Arc<RwLock<Arc<MonitoringSnapshot>>>,
    tx: broadcast::Sender<Arc<MonitoringSnapshot>>,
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
        let initial = Arc::new(inner.collect_once(false));
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);

        Self {
            inner: Arc::new(Mutex::new(inner)),
            latest: Arc::new(RwLock::new(initial)),
            tx,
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
        let tx = self.tx.clone();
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

                        if let Ok(Some(snap)) = sampled {
                            let arc_snap = Arc::new(snap);
                            if let Ok(mut w) = latest.write() {
                                *w = Arc::clone(&arc_snap);
                            }
                            sample_count.fetch_add(1, Ordering::Relaxed);
                            let _ = tx.send(arc_snap);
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
}
