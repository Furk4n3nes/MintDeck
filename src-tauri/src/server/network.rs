//! IPv4-only LAN network interface discovery and deterministic selection.
//!
//! Uses `if-addrs` (POSIX `getifaddrs`) paired with Linux sysfs metadata
//! (`/sys/class/net/<name>/`) to distinguish physical hardware interfaces from
//! virtual/software interfaces without relying on interface name prefixes.
//!
//! Security & architecture rules:
//! - IPv4-only in Phase 3.
//! - Never binds to `0.0.0.0`.
//! - Never picks randomly when multiple eligible interfaces exist.

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use serde::Serialize;

use crate::error::{AppError, AppResult};

/// Operational state reported by Linux `/sys/class/net/<name>/operstate`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceOperState {
    Up,
    Unknown,
    Down,
}

/// Hardware/virtual classification derived from Linux sysfs (`/sys/class/net/<name>/device`).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceKind {
    /// Physical hardware NIC backed by a `/sys/class/net/<name>/device` symlink
    /// outside `/sys/devices/virtual/net/`.
    Physical,
    /// Software, bridge, container, tunnel, or VPN interface without a physical
    /// sysfs device backing (or under `/sys/devices/virtual/net/`).
    VirtualOrOther,
}

/// A discovered, routable IPv4 LAN interface candidate.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NetworkInterfaceInfo {
    pub name: String,
    pub ipv4: Ipv4Addr,
    pub oper_state: InterfaceOperState,
    pub kind: InterfaceKind,
    pub is_wireless: bool,
    /// True for physical interfaces recommended for automatic LAN selection.
    pub recommended: bool,
}

/// Deterministic outcome of resolving `configured_interface` against discovered candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterfaceSelection {
    Selected(NetworkInterfaceInfo),
    SelectionRequired {
        candidates: Vec<NetworkInterfaceInfo>,
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

/// Returns `true` if `ip` is a valid non-loopback, non-link-local, non-multicast,
/// non-unspecified, non-broadcast IPv4 address suitable for LAN binding.
pub fn is_eligible_lan_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
}

/// Parses Linux `/sys/class/net/<name>/operstate`.
///
/// Per Phase 3 requirements, `unknown` is NOT rejected on its own (many valid
/// Linux drivers/bridges report `unknown` even while carrying traffic).
pub fn parse_operstate(raw: &str) -> InterfaceOperState {
    match raw.trim().to_ascii_lowercase().as_str() {
        "up" => InterfaceOperState::Up,
        "unknown" | "" => InterfaceOperState::Unknown,
        _ => InterfaceOperState::Down,
    }
}

/// Inspects Linux `/sys/class/net/<name>` to determine operstate, physical vs.
/// virtual backing, and wireless capability without guessing from interface names.
fn inspect_linux_sysfs(if_name: &str) -> (InterfaceOperState, InterfaceKind, bool) {
    let sys_dir = Path::new("/sys/class/net").join(if_name);

    let oper_state = fs::read_to_string(sys_dir.join("operstate"))
        .map(|raw| parse_operstate(&raw))
        .unwrap_or(InterfaceOperState::Unknown);

    let has_device_symlink = sys_dir.join("device").exists();
    let is_virtual_path = fs::canonicalize(&sys_dir)
        .map(|p| p.starts_with("/sys/devices/virtual/"))
        .unwrap_or(false);

    let kind = if has_device_symlink && !is_virtual_path {
        InterfaceKind::Physical
    } else {
        InterfaceKind::VirtualOrOther
    };

    let is_wireless = sys_dir.join("wireless").exists();

    (oper_state, kind, is_wireless)
}

/// Discovers all eligible IPv4 LAN interfaces on the host.
pub fn discover_ipv4_interfaces() -> AppResult<Vec<NetworkInterfaceInfo>> {
    let raw_ifaces = if_addrs::get_if_addrs().map_err(|err| {
        AppError::Network(format!("failed to enumerate network interfaces: {err}"))
    })?;

    let mut result = Vec::new();
    for iface in raw_ifaces {
        if iface.is_loopback() {
            continue;
        }
        let IpAddr::V4(ipv4) = iface.ip() else {
            continue;
        };
        if !is_eligible_lan_ipv4(ipv4) {
            continue;
        }

        let (oper_state, kind, is_wireless) = inspect_linux_sysfs(&iface.name);
        if oper_state == InterfaceOperState::Down {
            continue;
        }

        let recommended = kind == InterfaceKind::Physical;
        result.push(NetworkInterfaceInfo {
            name: iface.name,
            ipv4,
            oper_state,
            kind,
            is_wireless,
            recommended,
        });
    }

    // Stable deterministic ordering: recommended physical interfaces first, then name + IP.
    result.sort_by(|a, b| {
        b.recommended
            .cmp(&a.recommended)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.ipv4.cmp(&b.ipv4))
    });

    Ok(result)
}

/// Deterministically selects a LAN interface given `configured_interface`
/// (`"auto"` or an explicit interface name) and the discovered candidate list.
pub fn select_interface(
    candidates: &[NetworkInterfaceInfo],
    configured_interface: &str,
) -> InterfaceSelection {
    let trimmed = configured_interface.trim();

    if candidates.is_empty() {
        return InterfaceSelection::Unavailable {
            reason: "No active IPv4 LAN network interface was detected.".to_string(),
        };
    }

    if !trimmed.eq_ignore_ascii_case("auto") {
        if let Some(matched) = candidates.iter().find(|c| c.name == trimmed) {
            return InterfaceSelection::Selected(matched.clone());
        }
        return InterfaceSelection::Unavailable {
            reason: format!(
                "Configured network interface '{trimmed}' is currently unavailable or has no valid IPv4 address."
            ),
        };
    }

    let physical: Vec<NetworkInterfaceInfo> = candidates
        .iter()
        .filter(|c| c.recommended)
        .cloned()
        .collect();

    match physical.len() {
        1 => InterfaceSelection::Selected(physical[0].clone()),
        n if n > 1 => InterfaceSelection::SelectionRequired {
            candidates: candidates.to_vec(),
            reason: format!(
                "Multiple active physical IPv4 interfaces detected ({n}). Please select the LAN interface to bind."
            ),
        },
        _ => InterfaceSelection::SelectionRequired {
            candidates: candidates.to_vec(),
            reason: "No single unambiguous physical LAN interface found; please manually select an available interface."
                .to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_iface(
        name: &str,
        ip: [u8; 4],
        kind: InterfaceKind,
        oper_state: InterfaceOperState,
    ) -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            name: name.to_string(),
            ipv4: Ipv4Addr::from(ip),
            oper_state,
            kind,
            is_wireless: false,
            recommended: kind == InterfaceKind::Physical,
        }
    }

    #[test]
    fn filters_out_loopback_unspecified_link_local_multicast_and_broadcast() {
        assert!(!is_eligible_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_eligible_lan_ipv4(Ipv4Addr::new(0, 0, 0, 0)));
        assert!(!is_eligible_lan_ipv4(Ipv4Addr::new(169, 254, 10, 5)));
        assert!(!is_eligible_lan_ipv4(Ipv4Addr::new(224, 0, 0, 251)));
        assert!(!is_eligible_lan_ipv4(Ipv4Addr::new(255, 255, 255, 255)));

        assert!(is_eligible_lan_ipv4(Ipv4Addr::new(192, 168, 1, 42)));
        assert!(is_eligible_lan_ipv4(Ipv4Addr::new(10, 0, 0, 15)));
    }

    #[test]
    fn operstate_unknown_is_not_treated_as_down() {
        assert_eq!(parse_operstate("up\n"), InterfaceOperState::Up);
        assert_eq!(parse_operstate("unknown\n"), InterfaceOperState::Unknown);
        assert_eq!(parse_operstate("down\n"), InterfaceOperState::Down);
        assert_eq!(parse_operstate("lowerlayerdown"), InterfaceOperState::Down);
    }

    #[test]
    fn auto_selects_single_physical_interface_even_when_virtual_exists() {
        let candidates = vec![
            sample_iface(
                "enp3s0",
                [192, 168, 1, 20],
                InterfaceKind::Physical,
                InterfaceOperState::Up,
            ),
            sample_iface(
                "virt0",
                [172, 17, 0, 1],
                InterfaceKind::VirtualOrOther,
                InterfaceOperState::Unknown,
            ),
        ];

        match select_interface(&candidates, "auto") {
            InterfaceSelection::Selected(info) => {
                assert_eq!(info.name, "enp3s0");
                assert_eq!(info.ipv4, Ipv4Addr::new(192, 168, 1, 20));
            }
            other => panic!("expected Selected, got {other:?}"),
        }
    }

    #[test]
    fn requires_user_selection_when_multiple_physical_interfaces_exist() {
        let candidates = vec![
            sample_iface(
                "enp3s0",
                [192, 168, 1, 20],
                InterfaceKind::Physical,
                InterfaceOperState::Up,
            ),
            sample_iface(
                "wlp4s0",
                [192, 168, 1, 25],
                InterfaceKind::Physical,
                InterfaceOperState::Up,
            ),
        ];

        match select_interface(&candidates, "auto") {
            InterfaceSelection::SelectionRequired { candidates, .. } => {
                assert_eq!(candidates.len(), 2);
            }
            other => panic!("expected SelectionRequired, got {other:?}"),
        }
    }

    #[test]
    fn allows_explicit_manual_selection_of_virtual_or_vpn_interface() {
        let candidates = vec![sample_iface(
            "wg0",
            [10, 8, 0, 2],
            InterfaceKind::VirtualOrOther,
            InterfaceOperState::Unknown,
        )];

        match select_interface(&candidates, "wg0") {
            InterfaceSelection::Selected(info) => {
                assert_eq!(info.name, "wg0");
                assert_eq!(info.ipv4, Ipv4Addr::new(10, 8, 0, 2));
            }
            other => panic!("expected Selected, got {other:?}"),
        }
    }

    #[test]
    fn reports_unavailable_when_empty_or_configured_interface_missing() {
        assert!(matches!(
            select_interface(&[], "auto"),
            InterfaceSelection::Unavailable { .. }
        ));

        let candidates = vec![sample_iface(
            "enp3s0",
            [192, 168, 1, 20],
            InterfaceKind::Physical,
            InterfaceOperState::Up,
        )];
        assert!(matches!(
            select_interface(&candidates, "wlp4s0"),
            InterfaceSelection::Unavailable { .. }
        ));
    }
}
