# MintDeck – Phase 5 Implementation & Verification Report

**Phase:** Phase 5 – Live System Monitoring Engine (+ Universal Hardware Improvements)
**Transport:** Private LAN HTTP + WebSocket (no TLS/HTTPS/WSS or certificates)
**Status:** Implemented & Verified (Physical Android, iPad, and iPhone 4S / iOS 9 Safari tests deferred as `NOT RUN`)

---

## 1. Summary of Changes

Phase 5 implements a modular, read-only Linux system monitoring engine built directly on `/proc`, `/sys`, POSIX `statvfs`, and optional vendor tools (`nvidia-smi`), requiring zero root/sudo privileges and zero per-client polling loops.

### Modules & Files
- `src-tauri/src/monitoring/models.rs` — Shared data models (`MonitoringCategory`, `MonitoringSnapshot`, `FilteredMonitoringPayload`, `CpuMetrics` with vendor/model/GHz/per-core freq & temp, `MemoryMetrics`, `DiskMetrics`, `NetworkInterfaceMetrics`, `ProcessInfo` with `cpu_percent`, `memory_mb`, `memory_percent`, `GpuMetrics`, `SensorReading` with `category`).
- `src-tauri/src/monitoring/cpu.rs` — `/proc/stat` total + per-core utilization (baseline first sample -> `None`), `/proc/cpuinfo` vendor/model detection, sysfs `cpufreq` (`scaling_cur_freq` / `cpuinfo_cur_freq`) + `/proc/cpuinfo` `cpu MHz` fallback converted accurately to GHz (`frequency_ghz`, `per_core_frequency_ghz`), and per-core temperature mapping.
- `src-tauri/src/monitoring/sensors.rs` — `/sys/class/hwmon` temperature and fan RPM probe with chip/label classification (`coretemp`, `k10temp`, `zenpower`, `cpu_thermal` distinguished from `acpitz`, `nvme`, `pch`, `gpu`, `battery`, `wifi`); never misclassifies ACPI ambient zones as verified CPU temperature.
- `src-tauri/src/monitoring/gpu.rs` — Modular, vendor-agnostic GPU discovery & adapters:
  - **NVIDIA:** `nvidia-smi` (fixed static arguments, throttled to every 2 ticks, graceful fallback if absent) + DRM `0x10de` fallback, deduplicated on multi-GPU hosts.
  - **AMD:** `/sys/class/drm/card*/device` (`0x1002`) `gpu_busy_percent`, `mem_info_vram_used`, `mem_info_vram_total`, `hwmon/temp*_input`, `pp_dpm_sclk`.
  - **Intel:** `/sys/class/drm/card*/device` (`0x8086`) `gt_busy_percent`, `gt_cur_freq_mhz` / `rps_act_freq_mhz`, `hwmon` temp.
  - Missing or unreadable metrics return `None` (`null`), never fabricated values.
- `src-tauri/src/monitoring/processes.rs` — Read-only `/proc/<pid>/{status,stat}` `ProcessCollector` computing per-process `cpu_percent` deltas (first sample -> `None`), `memory_mb`, and `memory_percent`, skipping unreadable PIDs, pruning exited PIDs, and selecting top CPU + top RAM candidates so UI sorting (`cpu` default / `ram`) is always responsive.
- `src-tauri/src/monitoring/memory.rs`, `disk.rs`, `network.rs` — RAM/swap, mount usage + disk I/O rates, and network interface throughput rates (first sample & counter reset -> `None`).
- `src-tauri/src/monitoring/collector.rs` — Central `MonitoringService` running blocking OS reads on `spawn_blocking` every 1s, caching latest snapshot, throttling `nvidia-smi` & process scans every 2 ticks, and broadcasting via bounded `tokio::sync::broadcast(16)` so slow clients never block sampling.
- `src-tauri/src/server/{http.rs,ws.rs,mod.rs}`, `src-tauri/src/app/{mod.rs,commands.rs}`, `src-tauri/src/lib.rs` — HTTP/WS endpoints and Tauri IPC (`get_monitoring_snapshot`).
- `frontend/desktop/{index.html,js/app.js}` & `frontend/dashboard/index.html` — Updated desktop and ES5-compatible mobile monitoring views (CPU GHz/°C/cores, RAM, Disk, Network, multi-GPU with `Unavailable` for missing metrics, and Top Processes with CPU/RAM sort toggle).

---

## 2. Hardware & Driver Dependencies

- **CPU Frequency:** Requires kernel `cpufreq` sysfs (`scaling_cur_freq` / `cpuinfo_cur_freq`) or `/proc/cpuinfo` `cpu MHz`; returns `null` if unavailable.
- **CPU Temperature:** Requires a kernel `hwmon` CPU thermal driver (`coretemp`, `k10temp`, `zenpower`, `cpu_thermal`); returns `null` if absent.
- **NVIDIA GPU:** Full metrics (utilization, temp, VRAM, clock) require the proprietary NVIDIA driver and `nvidia-smi` in `PATH`. Without `nvidia-smi`, falls back to basic DRM device detection with `null` metrics.
- **AMD / Intel GPU:** Uses Linux DRM sysfs (`amdgpu` / `i915` / `xe`). Availability of `gpu_busy_percent`, `gt_busy_percent`, VRAM counters, and `hwmon` sensors depends on kernel/driver version; AMD & Intel adapters are verified via mock sysfs tests in CI (Intel iGPU `card1` was also observed on the test host).

---

## 3. Verification Results

| Check / Test | Result | Notes |
|---|---|---|
| `cargo fmt --check` | **PASS** | Clean formatting |
| `cargo clippy --all-targets --locked --offline -- -D warnings` | **PASS** | Zero warnings |
| `cargo test --locked --offline` (Unit + Mock sysfs/proc tests) | **PASS** | All unit tests (CPU kHz/MHz->GHz & mock sysfs, sensor classification & missing hwmon, NVIDIA CSV & mock AMD/Intel/multi-GPU DRM, process CPU%/RAM%/sorting & unreadable PIDs, network, disk, memory, lifecycle, DB, PKI/QR/auth) |
| `cargo test --locked --offline` (Integration: `phase3_server`, `phase4_pairing`, `phase5_monitoring`) | **PASS** | All integration tests passed |
| `cargo build --locked --offline` | **PASS** | Clean debug build |
| Host Linux Mint 22.3 verification (i5-10200H + Intel iGPU + GTX 1650 Ti) | **PASS** | Verified live `/proc/stat`, `cpufreq`, `coretemp`, `card1` (Intel) + `nvidia-smi` (GTX 1650 Ti) detection and clean `SIGTERM` shutdown |
| Non-tested vendor combinations (e.g. physical AMD Radeon, ARM SBC) | **NOT RUN** | Logic covered by mock sysfs unit tests; not tested on physical AMD/ARM hardware |
| Physical Android / iPad LAN device test | **NOT RUN** | No physical mobile devices attached |
| Physical iPhone 4S / iOS 9 Safari test | **NOT RUN** | No physical iPhone 4S attached |
