//! Universal, adapter-based Linux GPU collector (`NVIDIA`, `AMD`, `Intel`, `DRM`).
//!
//! Design:
//! - Discovers GPUs from `/sys/class/drm/card*/device` (vendor PCI IDs) and
//!   optional `nvidia-smi` (fixed static args, zero user input, gracefully
//!   skipped if driver/tool is absent).
//! - Deduplicates by PCI bus/slot ID when both DRM and `nvidia-smi` report the
//!   same NVIDIA GPU.
//! - Never fabricates unavailable metrics (`None` -> JSON `null`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::monitoring::models::{GpuMetrics, HistoryMetricSample, SampleQuality};

pub struct GpuSampleResult {
    pub gpus: Vec<GpuMetrics>,
    pub history_samples: Vec<HistoryMetricSample>,
}

/// Samples all available GPUs on the host. Set `allow_nvidia_smi = false` on
/// intermediate ticks to avoid unnecessary subprocess spawns every second.
pub fn sample_gpus(allow_nvidia_smi: bool, cached_nvidia: &mut Vec<GpuMetrics>) -> Vec<GpuMetrics> {
    sample_gpus_with_quality(allow_nvidia_smi, cached_nvidia).gpus
}

/// Samples GPUs along with per-GPU `SampleQuality` history samples.
pub fn sample_gpus_with_quality(
    allow_nvidia_smi: bool,
    cached_nvidia: &mut Vec<GpuMetrics>,
) -> GpuSampleResult {
    let mut nvidia_read_error = false;
    if allow_nvidia_smi {
        let (list, err) = probe_nvidia_smi_with_status();
        *cached_nvidia = list;
        nvidia_read_error = err;
    }
    let (drm_gpus, drm_pci_slots) =
        sample_gpus_from_drm_dir_with_slots(Path::new("/sys/class/drm"));
    let gpus = merge_gpu_sources(cached_nvidia, drm_gpus);
    let history_samples = build_gpu_history_samples(&gpus, &drm_pci_slots, nvidia_read_error);
    GpuSampleResult {
        gpus,
        history_samples,
    }
}

fn normalize_gpu_identifier(raw: &str) -> String {
    let normalized: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if normalized.is_empty() {
        "unknown".to_string()
    } else {
        normalized
    }
}

fn gpu_history_source(gpu: &GpuMetrics, drm_pci_slots: &HashMap<String, String>) -> String {
    if let Some(slot) = drm_pci_slots.get(&gpu.id) {
        return format!("gpu:{}", normalize_gpu_identifier(slot));
    }
    let stable_id = if !gpu.id.trim().is_empty() {
        normalize_gpu_identifier(&gpu.id)
    } else {
        normalize_gpu_identifier(&gpu.name)
    };
    format!("gpu:{stable_id}")
}

fn build_gpu_history_samples(
    gpus: &[GpuMetrics],
    drm_pci_slots: &HashMap<String, String>,
    nvidia_read_error: bool,
) -> Vec<HistoryMetricSample> {
    let mut out = Vec::with_capacity(gpus.len() * 4);
    for g in gpus {
        let source = gpu_history_source(g, drm_pci_slots);
        let fallback_q = if nvidia_read_error && g.vendor == "NVIDIA" {
            SampleQuality::ReadError
        } else {
            SampleQuality::Unsupported
        };
        out.push(HistoryMetricSample {
            metric_key: "gpu.usage",
            source: source.clone(),
            unit: "%",
            quality: g
                .utilization_percent
                .map(|v| SampleQuality::from_finite(v as f64))
                .unwrap_or(fallback_q),
        });
        out.push(HistoryMetricSample {
            metric_key: "gpu.temperature",
            source: source.clone(),
            unit: "°C",
            quality: g
                .temperature_celsius
                .map(|v| SampleQuality::from_finite(v as f64))
                .unwrap_or(fallback_q),
        });
        out.push(HistoryMetricSample {
            metric_key: "gpu.vram_used",
            source: source.clone(),
            unit: "bytes",
            quality: g
                .memory_used_bytes
                .map(|v| SampleQuality::from_finite(v as f64))
                .unwrap_or(fallback_q),
        });
        out.push(HistoryMetricSample {
            metric_key: "gpu.vram_total",
            source,
            unit: "bytes",
            quality: g
                .memory_total_bytes
                .map(|v| SampleQuality::from_finite(v as f64))
                .unwrap_or(fallback_q),
        });
    }
    if gpus.is_empty() && nvidia_read_error {
        out.push(HistoryMetricSample {
            metric_key: "gpu.usage",
            source: "gpu:nvidia-smi".to_string(),
            unit: "%",
            quality: SampleQuality::ReadError,
        });
    }
    out
}

/// Merges `nvidia-smi` results with DRM sysfs probes without duplicating the
/// same physical NVIDIA GPU.
pub fn merge_gpu_sources(nvidia_smi: &[GpuMetrics], drm_gpus: Vec<GpuMetrics>) -> Vec<GpuMetrics> {
    if nvidia_smi.is_empty() {
        return drm_gpus;
    }

    let mut out = nvidia_smi.to_vec();
    let has_nvidia_smi = !nvidia_smi.is_empty();
    for gpu in drm_gpus {
        // When nvidia-smi succeeded, skip bare DRM entries for vendor NVIDIA so
        // the same GPU is not shown twice (multi-GPU iGPU + dGPU like Intel + NVIDIA
        // keeps Intel from DRM and NVIDIA from nvidia-smi).
        if has_nvidia_smi && gpu.vendor == "NVIDIA" {
            continue;
        }
        out.push(gpu);
    }
    out
}

/// Probes `/sys/class/drm/card*/device` using vendor-specific adapters.
pub fn sample_gpus_from_drm_dir(drm_dir: &Path) -> Vec<GpuMetrics> {
    sample_gpus_from_drm_dir_with_slots(drm_dir).0
}

fn sample_gpus_from_drm_dir_with_slots(
    drm_dir: &Path,
) -> (Vec<GpuMetrics>, HashMap<String, String>) {
    let Ok(entries) = fs::read_dir(drm_dir) else {
        return (Vec::new(), HashMap::new());
    };

    let mut card_dirs: Vec<(String, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let fname = entry.file_name();
            let card_name = fname.to_str()?.to_string();
            if !card_name.starts_with("card") || card_name.contains('-') {
                return None;
            }
            let dev_dir = entry.path().join("device");
            if !dev_dir.exists() {
                return None;
            }
            Some((card_name, entry.path()))
        })
        .collect();

    card_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut seen_slots = HashSet::new();
    let mut pci_slots = HashMap::new();
    let mut out = Vec::new();
    for (card_name, card_path) in card_dirs {
        let dev_dir = card_path.join("device");
        let slot_opt = read_pci_slot(&dev_dir);
        if let Some(ref slot) = slot_opt {
            if !seen_slots.insert(slot.clone()) {
                continue;
            }
        }
        if let Some(gpu) = probe_drm_adapter(&card_name, &card_path, &dev_dir) {
            if let Some(slot) = slot_opt {
                pci_slots.insert(gpu.id.clone(), slot);
            }
            out.push(gpu);
        }
    }
    (out, pci_slots)
}

fn probe_drm_adapter(card_name: &str, card_path: &Path, dev_dir: &Path) -> Option<GpuMetrics> {
    let vendor_hex = fs::read_to_string(dev_dir.join("vendor"))
        .ok()?
        .trim()
        .to_ascii_lowercase();

    match vendor_hex.as_str() {
        "0x1002" => Some(probe_amd_drm(card_name, dev_dir)),
        "0x8086" => Some(probe_intel_drm(card_name, card_path, dev_dir)),
        "0x10de" => Some(probe_generic_drm(card_name, "NVIDIA", dev_dir)),
        _ => Some(probe_generic_drm(card_name, "Other", dev_dir)),
    }
}

fn probe_amd_drm(card_name: &str, dev_dir: &Path) -> GpuMetrics {
    let utilization_percent = read_f32_file(&dev_dir.join("gpu_busy_percent"));
    let memory_used_bytes = read_u64_file(&dev_dir.join("mem_info_vram_used"));
    let memory_total_bytes = read_u64_file(&dev_dir.join("mem_info_vram_total"));
    let temperature_celsius = read_device_hwmon_temp(dev_dir);
    let clock_mhz = read_amd_sclk_mhz(dev_dir);
    let name = read_drm_display_name(dev_dir, "AMD", card_name);

    GpuMetrics {
        id: card_name.to_string(),
        name,
        vendor: "AMD".to_string(),
        utilization_percent,
        memory_used_bytes,
        memory_total_bytes,
        temperature_celsius,
        clock_mhz,
    }
}

fn probe_intel_drm(card_name: &str, card_path: &Path, dev_dir: &Path) -> GpuMetrics {
    let utilization_percent = read_f32_file(&dev_dir.join("gt_busy_percent"))
        .or_else(|| read_f32_file(&card_path.join("gt_busy_percent")))
        .or_else(|| read_f32_file(&card_path.join("gt/gt0/gt_busy_percent")))
        .or_else(|| read_f32_file(&dev_dir.join("gpu_busy_percent")));

    let clock_mhz = read_u32_file(&card_path.join("gt_cur_freq_mhz"))
        .or_else(|| read_u32_file(&card_path.join("gt/gt0/rps_act_freq_mhz")));

    let memory_used_bytes = read_u64_file(&dev_dir.join("mem_info_vram_used"));
    let memory_total_bytes = read_u64_file(&dev_dir.join("mem_info_vram_total"));
    let temperature_celsius = read_device_hwmon_temp(dev_dir);
    let name = read_drm_display_name(dev_dir, "Intel", card_name);

    GpuMetrics {
        id: card_name.to_string(),
        name,
        vendor: "Intel".to_string(),
        utilization_percent,
        memory_used_bytes,
        memory_total_bytes,
        temperature_celsius,
        clock_mhz,
    }
}

fn probe_generic_drm(card_name: &str, vendor: &str, dev_dir: &Path) -> GpuMetrics {
    let utilization_percent = read_f32_file(&dev_dir.join("gpu_busy_percent"));
    let memory_used_bytes = read_u64_file(&dev_dir.join("mem_info_vram_used"));
    let memory_total_bytes = read_u64_file(&dev_dir.join("mem_info_vram_total"));
    let temperature_celsius = read_device_hwmon_temp(dev_dir);
    let name = read_drm_display_name(dev_dir, vendor, card_name);

    GpuMetrics {
        id: card_name.to_string(),
        name,
        vendor: vendor.to_string(),
        utilization_percent,
        memory_used_bytes,
        memory_total_bytes,
        temperature_celsius,
        clock_mhz: None,
    }
}

/// Runs `nvidia-smi` with fixed static arguments (no user input).
/// Distinguishes missing binary (`Unsupported` -> `false` error) from execution
/// failure (`ReadError` -> `true` error).
fn probe_nvidia_smi_with_status() -> (Vec<GpuMetrics>, bool) {
    let output = match Command::new("nvidia-smi")
        .args([
            "--query-gpu=pci.bus_id,name,utilization.gpu,temperature.gpu,memory.used,memory.total,clocks.current.graphics",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            return (Vec::new(), err.kind() != ErrorKind::NotFound);
        }
    };

    if !output.status.success() {
        return (Vec::new(), true);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    (parse_nvidia_smi_csv(&stdout), false)
}

/// Parses `nvidia-smi --query-gpu=... --format=csv,noheader,nounits` output.
pub fn parse_nvidia_smi_csv(csv: &str) -> Vec<GpuMetrics> {
    let mut out = Vec::new();

    for (idx, line) in csv.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if cols.len() < 7 {
            continue;
        }

        let bus_id = cols[0];
        let name = if cols[1].is_empty() {
            format!("NVIDIA GPU {idx}")
        } else {
            cols[1].to_string()
        };
        let utilization_percent = parse_opt_f32(cols[2]);
        let temperature_celsius = parse_opt_f32(cols[3]);
        let memory_used_bytes = parse_opt_u64(cols[4]).map(|mib| mib.saturating_mul(1024 * 1024));
        let memory_total_bytes = parse_opt_u64(cols[5]).map(|mib| mib.saturating_mul(1024 * 1024));
        let clock_mhz = parse_opt_u32(cols[6]);

        out.push(GpuMetrics {
            id: if bus_id.is_empty() {
                format!("nvidia-{}", normalize_gpu_identifier(&name))
            } else {
                bus_id.to_string()
            },
            name,
            vendor: "NVIDIA".to_string(),
            utilization_percent,
            memory_used_bytes,
            memory_total_bytes,
            temperature_celsius,
            clock_mhz,
        });
    }

    out
}

fn read_drm_display_name(dev_dir: &Path, vendor: &str, card_name: &str) -> String {
    if let Ok(product) = fs::read_to_string(dev_dir.join("product_name")) {
        let p = product.trim();
        if !p.is_empty() {
            return p.to_string();
        }
    }
    if let Ok(dev_id) = fs::read_to_string(dev_dir.join("device")) {
        let id = dev_id.trim();
        if !id.is_empty() {
            return format!("{vendor} Graphics ({card_name}, {id})");
        }
    }
    format!("{vendor} ({card_name})")
}

fn read_pci_slot(dev_dir: &Path) -> Option<String> {
    let uevent = fs::read_to_string(dev_dir.join("uevent")).ok()?;
    for line in uevent.lines() {
        if let Some(slot) = line.strip_prefix("PCI_SLOT_NAME=") {
            return Some(slot.trim().to_string());
        }
    }
    None
}

fn read_device_hwmon_temp(dev_dir: &Path) -> Option<f32> {
    let hwmon_dir = dev_dir.join("hwmon");
    let entries = fs::read_dir(hwmon_dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path().join("temp1_input");
        if let Ok(raw) = fs::read_to_string(p) {
            if let Ok(millideg) = raw.trim().parse::<i64>() {
                return Some((millideg as f32 / 100.0).round() / 10.0);
            }
        }
    }
    None
}

fn read_amd_sclk_mhz(dev_dir: &Path) -> Option<u32> {
    let raw = fs::read_to_string(dev_dir.join("pp_dpm_sclk")).ok()?;
    for line in raw.lines() {
        if line.contains('*') {
            for token in line.split_whitespace() {
                if let Some(mhz_str) = token
                    .strip_suffix("Mhz")
                    .or_else(|| token.strip_suffix("MHz"))
                {
                    if let Ok(mhz) = mhz_str.parse::<u32>() {
                        return Some(mhz);
                    }
                }
            }
        }
    }
    None
}

fn read_f32_file(path: &Path) -> Option<f32> {
    fs::read_to_string(path).ok()?.trim().parse::<f32>().ok()
}

fn read_u64_file(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

fn read_u32_file(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()
}

fn parse_opt_f32(raw: &str) -> Option<f32> {
    if raw.is_empty() || raw.starts_with('[') {
        return None;
    }
    raw.parse::<f32>().ok()
}

fn parse_opt_u64(raw: &str) -> Option<u64> {
    if raw.is_empty() || raw.starts_with('[') {
        return None;
    }
    raw.parse::<u64>().ok()
}

fn parse_opt_u32(raw: &str) -> Option<u32> {
    if raw.is_empty() || raw.starts_with('[') {
        return None;
    }
    raw.parse::<u32>().ok()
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
            "mintdeck-gpu-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn parses_nvidia_smi_csv_including_na_values() {
        let csv = "00000000:01:00.0, NVIDIA GeForce GTX 1650 Ti, 12, 41, 256, 4096, 1350\n\
                   00000000:02:00.0, NVIDIA Tesla T4, [N/A], 50, [Not Supported], 15360, 585\n";
        let gpus = parse_nvidia_smi_csv(csv);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].vendor, "NVIDIA");
        assert_eq!(gpus[0].utilization_percent, Some(12.0));
        assert_eq!(gpus[0].temperature_celsius, Some(41.0));
        assert_eq!(gpus[0].memory_used_bytes, Some(256 * 1024 * 1024));
        assert_eq!(gpus[0].memory_total_bytes, Some(4096 * 1024 * 1024));
        assert_eq!(gpus[0].clock_mhz, Some(1350));

        assert!(gpus[1].utilization_percent.is_none());
        assert!(gpus[1].memory_used_bytes.is_none());
        assert_eq!(gpus[1].temperature_celsius, Some(50.0));
    }

    #[test]
    fn probes_amd_and_intel_multi_gpu_mock_drm_and_merges_without_duplicate_nvidia() {
        let dir = unique_temp_dir("drm");
        let card0_dev = dir.join("card0/device");
        let card0_hw = card0_dev.join("hwmon/hwmon0");
        let card1_dev = dir.join("card1/device");
        let card2_dev = dir.join("card2/device");
        fs::create_dir_all(&card0_hw).unwrap();
        fs::create_dir_all(&card1_dev).unwrap();
        fs::create_dir_all(&card2_dev).unwrap();

        // AMD card0
        fs::write(card0_dev.join("vendor"), "0x1002\n").unwrap();
        fs::write(card0_dev.join("gpu_busy_percent"), "64\n").unwrap();
        fs::write(card0_dev.join("mem_info_vram_used"), "1073741824\n").unwrap();
        fs::write(card0_dev.join("mem_info_vram_total"), "8589934592\n").unwrap();
        fs::write(card0_hw.join("temp1_input"), "62500\n").unwrap();

        // Intel card1
        fs::write(card1_dev.join("vendor"), "0x8086\n").unwrap();
        fs::write(card1_dev.join("gt_busy_percent"), "18\n").unwrap();
        fs::write(dir.join("card1/gt_cur_freq_mhz"), "950\n").unwrap();

        // NVIDIA card2 (bare DRM without busy/vram)
        fs::write(card2_dev.join("vendor"), "0x10de\n").unwrap();

        let drm_gpus = sample_gpus_from_drm_dir(&dir);
        assert_eq!(drm_gpus.len(), 3);
        assert_eq!(drm_gpus[0].vendor, "AMD");
        assert_eq!(drm_gpus[0].utilization_percent, Some(64.0));
        assert_eq!(drm_gpus[0].temperature_celsius, Some(62.5));
        assert_eq!(drm_gpus[1].vendor, "Intel");
        assert_eq!(drm_gpus[1].utilization_percent, Some(18.0));
        assert_eq!(drm_gpus[1].clock_mhz, Some(950));

        // Merge with nvidia-smi -> deduplicates NVIDIA while preserving AMD and Intel.
        let nv = parse_nvidia_smi_csv(
            "0000:01:00.0, NVIDIA GeForce GTX 1650 Ti, 25, 44, 512, 4096, 1500\n",
        );
        let merged = merge_gpu_sources(&nv, drm_gpus);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged.iter().filter(|g| g.vendor == "NVIDIA").count(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_drm_dir_returns_empty_without_error() {
        let dir = unique_temp_dir("missing-drm");
        assert!(sample_gpus_from_drm_dir(&dir).is_empty());
    }

    #[test]
    fn gpu_history_samples_classify_ok_unsupported_and_nvidia_read_error() {
        let gpus = vec![GpuMetrics {
            id: "0000:01:00.0".to_string(),
            name: "GPU".to_string(),
            vendor: "NVIDIA".to_string(),
            utilization_percent: Some(30.0),
            memory_used_bytes: None,
            memory_total_bytes: Some(4_096),
            temperature_celsius: Some(52.0),
            clock_mhz: None,
        }];
        let samples = build_gpu_history_samples(&gpus, &HashMap::new(), false);
        assert_eq!(samples.len(), 4);
        assert_eq!(samples[0].metric_key, "gpu.usage");
        assert_eq!(samples[0].source, "gpu:0000:01:00.0");
        assert_eq!(samples[0].unit, "%");
        assert_eq!(samples[0].quality, SampleQuality::Ok(30.0));
        assert_eq!(samples[1].metric_key, "gpu.temperature");
        assert_eq!(samples[1].unit, "°C");
        assert_eq!(samples[2].metric_key, "gpu.vram_used");
        assert_eq!(samples[2].unit, "bytes");
        assert_eq!(samples[2].quality, SampleQuality::Unsupported);

        // Non-finite float must map to ReadError.
        assert_eq!(
            SampleQuality::from_finite(f64::NAN),
            SampleQuality::ReadError
        );
        assert_eq!(
            SampleQuality::from_finite(f64::INFINITY),
            SampleQuality::ReadError
        );

        let err_samples = build_gpu_history_samples(&[], &HashMap::new(), true);
        assert_eq!(err_samples.len(), 1);
        assert_eq!(err_samples[0].quality, SampleQuality::ReadError);
    }
}
