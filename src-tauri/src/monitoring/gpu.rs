//! Extensible Linux GPU collector using sysfs/DRM (`AMD`, `Intel`, `NVIDIA`).
//!
//! Never fabricates unavailable metrics; returns `None` for unsupported sensors
//! and an empty list when no DRM GPU is exposed.

use std::fs;
use std::path::Path;

use crate::monitoring::models::GpuMetrics;

pub fn sample_gpus() -> Vec<GpuMetrics> {
    let drm_dir = Path::new("/sys/class/drm");
    let Ok(entries) = fs::read_dir(drm_dir) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(card_name) = fname.to_str() else {
            continue;
        };
        if !card_name.starts_with("card") || card_name.contains('-') {
            continue;
        }
        let dev_dir = entry.path().join("device");
        if !dev_dir.exists() {
            continue;
        }
        if let Some(gpu) = probe_drm_device(card_name, &dev_dir) {
            out.push(gpu);
        }
    }

    out
}

fn probe_drm_device(card_name: &str, dev_dir: &Path) -> Option<GpuMetrics> {
    let vendor_hex = fs::read_to_string(dev_dir.join("vendor"))
        .ok()?
        .trim()
        .to_ascii_lowercase();

    let vendor = match vendor_hex.as_str() {
        "0x10de" => "NVIDIA",
        "0x1002" => "AMD",
        "0x8086" => "Intel",
        _ => "Other",
    };

    let utilization_percent = fs::read_to_string(dev_dir.join("gpu_busy_percent"))
        .ok()
        .and_then(|s| s.trim().parse::<f32>().ok());

    let memory_used_bytes = fs::read_to_string(dev_dir.join("mem_info_vram_used"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());

    let memory_total_bytes = fs::read_to_string(dev_dir.join("mem_info_vram_total"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());

    let temperature_celsius = read_device_hwmon_temp(dev_dir);

    Some(GpuMetrics {
        name: format!("{vendor} ({card_name})"),
        vendor: vendor.to_string(),
        utilization_percent,
        memory_used_bytes,
        memory_total_bytes,
        temperature_celsius,
        clock_mhz: None,
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_sampler_never_panics_when_no_gpu_present() {
        let _gpus = sample_gpus();
    }
}
