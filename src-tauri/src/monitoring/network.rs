//! Linux network interface counter and throughput collector (`/proc/net/dev` + sysfs).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::monitoring::models::{HistoryMetricSample, NetworkInterfaceMetrics, SampleQuality};

pub struct NetworkSampleResult {
    pub interfaces: Vec<NetworkInterfaceMetrics>,
    pub history_samples: Vec<HistoryMetricSample>,
}

#[derive(Default)]
pub struct NetworkCollector {
    prev_counters: HashMap<String, (u64, u64, Instant)>,
}

impl NetworkCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self) -> Vec<NetworkInterfaceMetrics> {
        self.sample_with_quality().interfaces
    }

    pub fn sample_with_quality(&mut self) -> NetworkSampleResult {
        let Ok(content) = fs::read_to_string("/proc/net/dev") else {
            return NetworkSampleResult {
                interfaces: Vec::new(),
                history_samples: vec![
                    HistoryMetricSample {
                        metric_key: "network.download_speed",
                        source: "net:total".to_string(),
                        unit: "bytes/sec",
                        quality: SampleQuality::ReadError,
                    },
                    HistoryMetricSample {
                        metric_key: "network.upload_speed",
                        source: "net:total".to_string(),
                        unit: "bytes/sec",
                        quality: SampleQuality::ReadError,
                    },
                ],
            };
        };
        let now = Instant::now();
        let parsed = parse_proc_net_dev(&content);
        self.compute_from_counters_with_quality(parsed, now)
    }

    /// Deterministic rate calculation from `(name, rx_total, tx_total)` counters.
    ///
    /// - First sample yields `None` for speeds (never reports cumulative total as rate).
    /// - Counter reset (`curr < prev`) yields `None` cleanly without underflow.
    pub fn compute_from_counters(
        &mut self,
        counters: Vec<(String, u64, u64)>,
        now: Instant,
    ) -> Vec<NetworkInterfaceMetrics> {
        self.compute_from_counters_with_quality(counters, now)
            .interfaces
    }

    pub fn compute_from_counters_with_quality(
        &mut self,
        counters: Vec<(String, u64, u64)>,
        now: Instant,
    ) -> NetworkSampleResult {
        let mut out = Vec::with_capacity(counters.len());
        let mut history_samples = Vec::with_capacity(counters.len() * 2 + 2);
        let mut total_rx: u64 = 0;
        let mut total_tx: u64 = 0;
        let mut any_ok_rx = false;
        let mut any_ok_tx = false;
        let mut any_iface = false;

        for (name, rx_total, tx_total) in counters {
            if name == "lo" {
                continue;
            }
            any_iface = true;
            let (rx_rate, tx_rate, rx_q, tx_q) = match self.prev_counters.get(&name) {
                Some(&(prev_rx, prev_tx, prev_t)) => {
                    let elapsed = now.saturating_duration_since(prev_t).as_secs_f64();
                    if elapsed > 0.01 && rx_total >= prev_rx && tx_total >= prev_tx {
                        let r = ((rx_total - prev_rx) as f64 / elapsed).round() as u64;
                        let t = ((tx_total - prev_tx) as f64 / elapsed).round() as u64;
                        total_rx = total_rx.saturating_add(r);
                        total_tx = total_tx.saturating_add(t);
                        any_ok_rx = true;
                        any_ok_tx = true;
                        (
                            Some(r),
                            Some(t),
                            SampleQuality::from_finite(r as f64),
                            SampleQuality::from_finite(t as f64),
                        )
                    } else {
                        (
                            None,
                            None,
                            SampleQuality::PendingBaseline,
                            SampleQuality::PendingBaseline,
                        )
                    }
                }
                None => (
                    None,
                    None,
                    SampleQuality::PendingBaseline,
                    SampleQuality::PendingBaseline,
                ),
            };

            self.prev_counters
                .insert(name.clone(), (rx_total, tx_total, now));

            let iface_source = format!("net:{name}");
            history_samples.push(HistoryMetricSample {
                metric_key: "network.download_speed",
                source: iface_source.clone(),
                unit: "bytes/sec",
                quality: rx_q,
            });
            history_samples.push(HistoryMetricSample {
                metric_key: "network.upload_speed",
                source: iface_source,
                unit: "bytes/sec",
                quality: tx_q,
            });

            let link_state = read_operstate(&name);
            out.push(NetworkInterfaceMetrics {
                name,
                link_state,
                rx_bytes_total: rx_total,
                tx_bytes_total: tx_total,
                rx_bytes_per_sec: rx_rate,
                tx_bytes_per_sec: tx_rate,
            });
        }

        let total_rx_quality = if any_ok_rx {
            SampleQuality::from_finite(total_rx as f64)
        } else if any_iface {
            SampleQuality::PendingBaseline
        } else {
            SampleQuality::Unsupported
        };
        let total_tx_quality = if any_ok_tx {
            SampleQuality::from_finite(total_tx as f64)
        } else if any_iface {
            SampleQuality::PendingBaseline
        } else {
            SampleQuality::Unsupported
        };
        history_samples.push(HistoryMetricSample {
            metric_key: "network.download_speed",
            source: "net:total".to_string(),
            unit: "bytes/sec",
            quality: total_rx_quality,
        });
        history_samples.push(HistoryMetricSample {
            metric_key: "network.upload_speed",
            source: "net:total".to_string(),
            unit: "bytes/sec",
            quality: total_tx_quality,
        });

        NetworkSampleResult {
            interfaces: out,
            history_samples,
        }
    }
}

fn parse_proc_net_dev(content: &str) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for line in content.lines().skip(2) {
        let Some((name_part, stats_part)) = line.split_once(':') else {
            continue;
        };
        let name = name_part.trim().to_string();
        let fields: Vec<&str> = stats_part.split_whitespace().collect();
        if fields.len() < 9 {
            continue;
        }
        if let (Ok(rx), Ok(tx)) = (fields[0].parse::<u64>(), fields[8].parse::<u64>()) {
            out.push((name, rx, tx));
        }
    }
    out
}

fn read_operstate(name: &str) -> String {
    let p = Path::new("/sys/class/net").join(name).join("operstate");
    fs::read_to_string(p)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn network_rates_ignore_first_sample_compute_deltas_and_handle_counter_reset() {
        let mut nc = NetworkCollector::new();
        let t0 = Instant::now();

        // First sample -> speeds MUST be None (no fake spike).
        let s1 = nc.compute_from_counters(vec![("eth0".to_string(), 10_000, 5_000)], t0);
        assert_eq!(s1.len(), 1);
        assert!(s1[0].rx_bytes_per_sec.is_none());
        assert!(s1[0].tx_bytes_per_sec.is_none());

        // Second sample after 1s -> exact delta.
        let t1 = t0 + Duration::from_secs(1);
        let s2 = nc.compute_from_counters(vec![("eth0".to_string(), 12_500, 6_000)], t1);
        assert_eq!(s2[0].rx_bytes_per_sec, Some(2_500));
        assert_eq!(s2[0].tx_bytes_per_sec, Some(1_000));

        // Counter reset (curr < prev) -> safely returns None without underflow.
        let t2 = t1 + Duration::from_secs(1);
        let s3 = nc.compute_from_counters(vec![("eth0".to_string(), 100, 50)], t2);
        assert!(s3[0].rx_bytes_per_sec.is_none());
        assert!(s3[0].tx_bytes_per_sec.is_none());

        // Verify SampleQuality classification on baseline, ok, and counter reset,
        // including `net:<if_name>`, `net:total`, and `bytes/sec`.
        let mut nc2 = NetworkCollector::new();
        let r1 = nc2.compute_from_counters_with_quality(
            vec![
                ("eth0".to_string(), 10_000, 5_000),
                ("wlan0".to_string(), 2_000, 1_000),
            ],
            t0,
        );
        assert_eq!(r1.history_samples[0].source, "net:eth0");
        assert_eq!(r1.history_samples[0].unit, "bytes/sec");
        assert_eq!(
            r1.history_samples[0].quality,
            SampleQuality::PendingBaseline
        );
        let total_dl_1 = r1
            .history_samples
            .iter()
            .find(|s| s.metric_key == "network.download_speed" && s.source == "net:total")
            .expect("net:total dl");
        assert_eq!(total_dl_1.quality, SampleQuality::PendingBaseline);

        let r2 = nc2.compute_from_counters_with_quality(
            vec![
                ("eth0".to_string(), 12_500, 6_000),
                ("wlan0".to_string(), 2_500, 1_200),
            ],
            t1,
        );
        assert_eq!(r2.history_samples[0].quality, SampleQuality::Ok(2_500.0));
        assert_eq!(r2.history_samples[1].quality, SampleQuality::Ok(1_000.0));
        let total_dl_2 = r2
            .history_samples
            .iter()
            .find(|s| s.metric_key == "network.download_speed" && s.source == "net:total")
            .expect("net:total dl");
        assert_eq!(total_dl_2.quality, SampleQuality::Ok(3_000.0));
        let total_ul_2 = r2
            .history_samples
            .iter()
            .find(|s| s.metric_key == "network.upload_speed" && s.source == "net:total")
            .expect("net:total ul");
        assert_eq!(total_ul_2.quality, SampleQuality::Ok(1_200.0));

        let r3 = nc2.compute_from_counters_with_quality(
            vec![("eth0".to_string(), 100, 50), ("wlan0".to_string(), 10, 5)],
            t2,
        );
        assert_eq!(
            r3.history_samples[0].quality,
            SampleQuality::PendingBaseline
        );
        let total_dl_3 = r3
            .history_samples
            .iter()
            .find(|s| s.metric_key == "network.download_speed" && s.source == "net:total")
            .expect("net:total dl");
        assert_eq!(total_dl_3.quality, SampleQuality::PendingBaseline);
    }
}
