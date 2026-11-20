//! Linux hwmon temperature and fan RPM sensor collector (`/sys/class/hwmon`).
//!
//! Classifies sensors by chip and label so only verified CPU sensors are
//! reported as CPU package/core temperatures. Never fabricates readings.

use std::fs;
use std::path::Path;

use crate::monitoring::models::SensorReading;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SensorSummary {
    pub readings: Vec<SensorReading>,
    pub cpu_package_temp_c: Option<f32>,
    pub hwmon_available: bool,
    pub hwmon_read_error: bool,
}

/// Samples all readable Linux `hwmon` temperature and fan sensors.
pub fn sample_sensors() -> SensorSummary {
    sample_sensors_at(Path::new("/sys/class/hwmon"))
}

/// Samples `hwmon` sensors from a custom root directory (used by unit tests).
pub fn sample_sensors_at(hwmon_root: &Path) -> SensorSummary {
    if !hwmon_root.exists() {
        return SensorSummary {
            readings: Vec::new(),
            cpu_package_temp_c: None,
            hwmon_available: false,
            hwmon_read_error: false,
        };
    }
    let Ok(entries) = fs::read_dir(hwmon_root) else {
        return SensorSummary {
            readings: Vec::new(),
            cpu_package_temp_c: None,
            hwmon_available: true,
            hwmon_read_error: true,
        };
    };

    let mut readings = Vec::new();
    let mut cpu_package_candidates: Vec<(u8, String, f32)> = Vec::new();
    let mut cpu_fallback_core_temps: Vec<f32> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let chip = fs::read_to_string(path.join("name"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "hwmon".to_string());

        let Ok(files) = fs::read_dir(&path) else {
            continue;
        };

        for file in files.flatten() {
            let fname = file.file_name();
            let Some(name) = fname.to_str() else { continue };

            if name.starts_with("temp") && name.ends_with("_input") {
                if let Ok(raw) = fs::read_to_string(file.path()) {
                    if let Ok(millideg) = raw.trim().parse::<i64>() {
                        let temp_c = (millideg as f32 / 100.0).round() / 10.0;
                        let prefix = name.trim_end_matches("_input");
                        let label = fs::read_to_string(path.join(format!("{prefix}_label")))
                            .map(|s| s.trim().to_string())
                            .unwrap_or_else(|_| prefix.to_string());

                        let category = classify_temp_sensor(&chip, &label);
                        match category {
                            "cpu_package" => {
                                let priority = cpu_package_priority(&label);
                                cpu_package_candidates.push((priority, label.clone(), temp_c));
                            }
                            "cpu_core" => {
                                cpu_fallback_core_temps.push(temp_c);
                            }
                            _ => {}
                        }

                        readings.push(SensorReading {
                            chip: chip.clone(),
                            label,
                            category: category.to_string(),
                            kind: "temperature".to_string(),
                            value: temp_c,
                            unit: "C",
                        });
                    }
                }
            } else if name.starts_with("fan") && name.ends_with("_input") {
                if let Ok(raw) = fs::read_to_string(file.path()) {
                    if let Ok(rpm) = raw.trim().parse::<f32>() {
                        let prefix = name.trim_end_matches("_input");
                        let label = fs::read_to_string(path.join(format!("{prefix}_label")))
                            .map(|s| s.trim().to_string())
                            .unwrap_or_else(|_| prefix.to_string());

                        readings.push(SensorReading {
                            chip: chip.clone(),
                            label,
                            category: "fan".to_string(),
                            kind: "fan".to_string(),
                            value: rpm,
                            unit: "RPM",
                        });
                    }
                }
            }
        }
    }

    // Deterministic selection: sort by priority (Package id 0 / Tdie first),
    // then label name so multiple sensors never produce non-deterministic results.
    cpu_package_candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut cpu_package_temp_c = cpu_package_candidates.first().map(|c| c.2);

    // If a verified CPU sensor (e.g. coretemp/k10temp) only exposed core temps
    // without a dedicated package label, use the max core temperature.
    if cpu_package_temp_c.is_none() && !cpu_fallback_core_temps.is_empty() {
        cpu_package_temp_c = cpu_fallback_core_temps.into_iter().reduce(f32::max);
    }

    SensorSummary {
        readings,
        cpu_package_temp_c,
        hwmon_available: true,
        hwmon_read_error: false,
    }
}

fn cpu_package_priority(label: &str) -> u8 {
    let lc = label.to_ascii_lowercase();
    if lc.contains("package id 0") || lc == "tdie" {
        0
    } else if lc.contains("package") || lc == "tctl" {
        1
    } else if lc.contains("tccd") || lc.contains("cpu") {
        2
    } else {
        3
    }
}

fn classify_temp_sensor(chip: &str, label: &str) -> &'static str {
    let chip_lc = chip.to_ascii_lowercase();
    let label_lc = label.to_ascii_lowercase();

    let is_verified_cpu_chip = matches!(
        chip_lc.as_str(),
        "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "k8temp"
    );

    if is_verified_cpu_chip {
        if label_lc.starts_with("core ") {
            return "cpu_core";
        }
        if label_lc.contains("package")
            || label_lc.contains("tdie")
            || label_lc.contains("tctl")
            || label_lc.contains("tccd")
            || label_lc.contains("cpu")
            || label_lc.starts_with("temp")
        {
            return "cpu_package";
        }
        return "cpu_package";
    }

    if chip_lc.starts_with("pch_") {
        return "pch";
    }
    if chip_lc.contains("nvme") {
        return "nvme";
    }
    if chip_lc.contains("amdgpu") || chip_lc.contains("nouveau") || chip_lc.contains("i915") {
        return "gpu";
    }
    if chip_lc.starts_with("bat") || chip_lc.contains("battery") {
        return "battery";
    }
    if chip_lc.starts_with("iwlwifi") {
        return "wifi";
    }
    if chip_lc.starts_with("acpitz") {
        return "ambient";
    }
    "other"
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
            "mintdeck-sensors-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn classifies_cpu_package_core_nvme_and_acpi_sensors_correctly() {
        let dir = unique_temp_dir("classify");
        let hw0 = dir.join("hwmon0"); // acpitz (must NOT be misclassified as CPU)
        let hw1 = dir.join("hwmon1"); // nvme
        let hw2 = dir.join("hwmon2"); // coretemp
        fs::create_dir_all(&hw0).unwrap();
        fs::create_dir_all(&hw1).unwrap();
        fs::create_dir_all(&hw2).unwrap();

        fs::write(hw0.join("name"), "acpitz_0\n").unwrap();
        fs::write(hw0.join("temp1_input"), "27800\n").unwrap();

        fs::write(hw1.join("name"), "nvme\n").unwrap();
        fs::write(hw1.join("temp1_input"), "36000\n").unwrap();
        fs::write(hw1.join("temp1_label"), "Composite\n").unwrap();

        fs::write(hw2.join("name"), "coretemp\n").unwrap();
        fs::write(hw2.join("temp1_input"), "54500\n").unwrap();
        fs::write(hw2.join("temp1_label"), "Package id 0\n").unwrap();
        fs::write(hw2.join("temp2_input"), "51000\n").unwrap();
        fs::write(hw2.join("temp2_label"), "Core 0\n").unwrap();
        fs::write(hw2.join("temp3_input"), "53000\n").unwrap();
        fs::write(hw2.join("temp3_label"), "Core 1\n").unwrap();

        let summary = sample_sensors_at(&dir);
        assert_eq!(summary.cpu_package_temp_c, Some(54.5));
        assert!(summary
            .readings
            .iter()
            .any(|r| r.chip == "nvme" && r.category == "nvme"));
        assert!(summary
            .readings
            .iter()
            .any(|r| r.chip == "acpitz_0" && r.category == "ambient"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_hwmon_returns_empty_and_none_cpu_temp() {
        let dir = unique_temp_dir("missing");
        let summary = sample_sensors_at(&dir);
        assert!(summary.readings.is_empty());
        assert!(summary.cpu_package_temp_c.is_none());
    }
}
