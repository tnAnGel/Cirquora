//! Whole-system ("direct connect") mode: shared contract types.
//!
//! Terminology: a **lane** is one always-on Tor identity used by system mode: its own isolation key, its own
//! circuit(s) and therefore (best effort) its own exit IP. System mode keeps `SystemSettings::lanes` lanes
//! alive and dispatches the machine's TCP flows across them. A lane is NOT a proxy endpoint.
//!
//!

use crate::{CirquoraError, CountryCode, ExitInfo, HealthState, Result};
use serde::{Deserialize, Serialize};

/// Minimum and maximum number of simultaneous Tor lanes.
pub const LANES_MIN: u8 = 8;
pub const LANES_MAX: u8 = 22;
pub const LANES_DEFAULT: u8 = 12;
/// Minimum automatic lane rotation interval.
pub const LANE_ROTATION_MIN_SECS: u64 = 60;

/// What the Connect button on the home screen connects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectMode {
    /// Local proxy endpoints (the pool); applications opt in by using the proxy.
    #[default]
    ProxyPool,
    /// The whole machine: all TCP traffic through Tor via a TUN device.
    WholeSystem,
}

/// How new TCP flows are assigned to lanes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchPolicy {
    /// Same destination host (and source app where known) keeps the same lane for the session:
    /// fewer logged-out/blocked sessions on sites that dislike changing IPs.
    #[default]
    Sticky,
    /// Spread new flows evenly over the live lanes.
    RoundRobin,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ipv6Policy {
    /// Drop all IPv6 (default: Tor path for IPv6 is not guaranteed end to end).
    #[default]
    Block,
    /// Route IPv6 TCP through the lanes.
    Route,
}

/// UDP cannot be carried by Tor. The only supported policy is to block it (DNS is answered by Cirquora itself).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UdpPolicy {
    #[default]
    Block,
}

/// User settings for whole-system mode. All fields have safe defaults; `ip_protection` is ON by default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemSettings {
    /// Last chosen mode (home screen).
    pub mode: ConnectMode,
    /// "IP exposure protection" (kill switch): while system mode is on, if Tor is not usable the machine's
    /// network is blocked instead of falling back to a direct connection. DEFAULT: true.
    pub ip_protection: bool,
    /// Number of simultaneous Tor lanes, `LANES_MIN..=LANES_MAX`.
    pub lanes: u8,
    pub dispatch: DispatchPolicy,
    /// Automatically replace each lane's identity this often (None = only when a lane dies or on request).
    pub lane_rotation_secs: Option<u64>,
    /// Let private LAN ranges (RFC1918, link-local, loopback) bypass Tor and the block.
    pub lan_exempt: bool,
    pub ipv6: Ipv6Policy,
    pub udp: UdpPolicy,
    /// Optional exit-country allow list applied to every lane (empty = any).
    pub exit_countries: Vec<CountryCode>,
    /// Restore the previous mode automatically when the app starts.
    pub auto_connect: bool,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            mode: ConnectMode::ProxyPool,
            ip_protection: true,
            lanes: LANES_DEFAULT,
            dispatch: DispatchPolicy::Sticky,
            lane_rotation_secs: None,
            lan_exempt: true,
            ipv6: Ipv6Policy::Block,
            udp: UdpPolicy::Block,
            exit_countries: vec![],
            auto_connect: false,
        }
    }
}

impl SystemSettings {
    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| {
            Err(CirquoraError::InvalidConfig(format!(
                "system settings: {m}"
            )))
        };
        if !(LANES_MIN..=LANES_MAX).contains(&self.lanes) {
            return bad(&format!("lanes must be {LANES_MIN}-{LANES_MAX}"));
        }
        if let Some(s) = self.lane_rotation_secs {
            if s < LANE_ROTATION_MIN_SECS {
                return bad(&format!(
                    "lane_rotation_secs must be at least {LANE_ROTATION_MIN_SECS}"
                ));
            }
        }
        if self.exit_countries.len() > 64 {
            return bad("too many exit countries");
        }
        Ok(())
    }
}

/// State of the network protection (kill switch) as measured from the firewall helper, never assumed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProtectionState {
    /// Protection is switched off by the user (or system mode is off).
    Off,
    /// Rules are installed and traffic is flowing through Tor.
    Armed,
    /// Tor is not usable: the machine's traffic is being blocked by the rules (no leak).
    Blocking { since_ms: i64 },
    /// The helper could not install/verify the rules; system mode must not be connected in this state.
    Unavailable { reason: String },
}

/// Lifecycle of whole-system mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SystemState {
    Disconnected,
    /// Installing the firewall rules and the TUN device (privileged helper).
    Preparing,
    /// Tor bootstrapping / lanes coming up.
    Connecting {
        lanes_up: u8,
        lanes_total: u8,
    },
    /// Enough lanes are alive and traffic flows.
    Connected,
    /// Fewer than all lanes are alive but at least the minimum; traffic flows.
    Degraded {
        lanes_up: u8,
        lanes_total: u8,
    },
    /// No live lane: with protection on, the network is blocked (see `ProtectionState::Blocking`).
    Blocked,
    Disconnecting,
    Failed {
        reason: String,
    },
}

impl SystemState {
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::Disconnected | Self::Failed { .. })
    }
}

/// One lane as seen by the UI / CLI. Every field is measured.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneStatus {
    pub id: u8,
    pub state: HealthState,
    pub exit: Option<ExitInfo>,
    pub latency_ms: Option<u32>,
    pub active_flows: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub last_error: Option<String>,
    /// Unix seconds of the last identity change.
    pub ip_changed_at: Option<i64>,
    /// Unix seconds of the last successful liveness probe.
    pub last_ok: Option<i64>,
    /// True when another live lane currently has the same exit IP (measured).
    pub duplicate_exit: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SystemStatus {
    pub mode: ConnectMode,
    pub state: SystemState,
    pub protection: ProtectionState,
    pub ip_protection_enabled: bool,
    pub lanes_total: u8,
    pub lanes_alive: u8,
    pub lanes: Vec<LaneStatus>,
    /// Distinct exit countries among live lanes.
    pub exit_countries: Vec<CountryCode>,
    pub median_latency_ms: Option<u32>,
    pub active_flows: u32,
    pub blocked_udp_packets: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub last_error: Option<String>,
}

impl SystemStatus {
    pub fn disconnected(settings: &SystemSettings) -> Self {
        Self {
            mode: settings.mode,
            state: SystemState::Disconnected,
            protection: ProtectionState::Off,
            ip_protection_enabled: settings.ip_protection,
            lanes_total: settings.lanes,
            lanes_alive: 0,
            lanes: vec![],
            exit_countries: vec![],
            median_latency_ms: None,
            active_flows: 0,
            blocked_udp_packets: 0,
            bytes_in: 0,
            bytes_out: 0,
            last_error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_protective_and_valid() {
        let s = SystemSettings::default();
        assert!(s.ip_protection, "IP protection must be ON by default");
        assert_eq!(s.lanes, 12);
        assert!(s.validate().is_ok());
        assert_eq!(s.udp, UdpPolicy::Block);
        assert_eq!(s.ipv6, Ipv6Policy::Block);
    }

    #[test]
    fn lanes_range_is_8_to_22() {
        for n in [0u8, 7, 23, 255] {
            let s = SystemSettings {
                lanes: n,
                ..Default::default()
            };
            assert!(s.validate().is_err(), "{n} must be rejected");
        }
        for n in 8u8..=22 {
            let s = SystemSettings {
                lanes: n,
                ..Default::default()
            };
            assert!(s.validate().is_ok(), "{n} must be accepted");
        }
    }

    #[test]
    fn rotation_has_a_floor() {
        let s = SystemSettings {
            lane_rotation_secs: Some(10),
            ..Default::default()
        };
        assert!(s.validate().is_err());
        let s = SystemSettings {
            lane_rotation_secs: Some(60),
            ..Default::default()
        };
        assert!(s.validate().is_ok());
    }

    #[test]
    fn old_settings_without_system_block_still_parse() {
        let s: SystemSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, SystemSettings::default());
    }
}
