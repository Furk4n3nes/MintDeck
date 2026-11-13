//! Linux network interface counter and throughput collector (`/proc/net/dev` + sysfs).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::monitoring::models::NetworkInterfaceMetrics;

#[derive(Default)]
pub struct NetworkCollector {
    prev_counters: HashMap<String, (u64, u64, Instant)>,
}

impl NetworkCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self) -> Vec<NetworkInterfaceMetrics> {
        let Ok(content) = fs::read_to_string("/proc/net/dev") else {
            return Vec::new();
        };
        let now = Instant::now();
        let parsed = parse_proc_net_dev(&content);
        self.compute_from_counters(parsed, now)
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
        let mut out = Vec::with_capacity(counters.len());

        for (name, rx_total, tx_total) in counters {
            if name == "lo" {
                continue;
            }
            let (rx_rate, tx_rate) = match self.prev_counters.get(&name) {
                Some(&(prev_rx, prev_tx, prev_t)) => {
                    let elapsed = now.saturating_duration_since(prev_t).as_secs_f64();
                    if elapsed > 0.01 && rx_total >= prev_rx && tx_total >= prev_tx {
                        let r = ((rx_total - prev_rx) as f64 / elapsed).round() as u64;
                        let t = ((tx_total - prev_tx) as f64 / elapsed).round() as u64;
                        (Some(r), Some(t))
                    } else {
                        (None, None)
                    }
                }
                None => (None, None),
            };

            self.prev_counters
                .insert(name.clone(), (rx_total, tx_total, now));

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

        out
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
    }
}
