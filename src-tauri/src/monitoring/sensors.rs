//! Linux hwmon temperature and fan RPM sensor collector (`/sys/class/hwmon`).
//!
//! Never fabricates readings; returns empty/unavailable when sensors are absent.

use std::fs;
use std::path::Path;

use crate::monitoring::models::SensorReading;

/// Samples all readable Linux `hwmon` temperature and fan sensors, and returns
/// `(all_readings, best_cpu_temp_celsius)`.
pub fn sample_sensors() -> (Vec<SensorReading>, Option<f32>) {
    let hwmon_root = Path::new("/sys/class/hwmon");
    let Ok(entries) = fs::read_dir(hwmon_root) else {
        return (Vec::new(), None);
    };

    let mut readings = Vec::new();
    let mut cpu_temp_c: Option<f32> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        let chip = fs::read_to_string(path.join("name"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "hwmon".to_string());

        let is_cpu_chip = matches!(
            chip.as_str(),
            "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "acpitz"
        );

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

                        if is_cpu_chip && cpu_temp_c.is_none() {
                            cpu_temp_c = Some(temp_c);
                        }

                        readings.push(SensorReading {
                            chip: chip.clone(),
                            label,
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
                            kind: "fan".to_string(),
                            value: rpm,
                            unit: "RPM",
                        });
                    }
                }
            }
        }
    }

    (readings, cpu_temp_c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_sampler_handles_missing_or_present_sensors_safely() {
        let (_readings, _cpu_temp) = sample_sensors();
    }
}
