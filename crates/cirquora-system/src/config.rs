//! Non-user configuration of the orchestrator (what the daemon decides, not the user's `SystemSettings`).

use crate::error::SystemError;
use async_trait::async_trait;
use cirquora_core::SystemSettings;
use cirquora_lanes::LaneTuning;
use cirquora_netd::{Cidr, ProcessIdentity, RelayAddr};
use cirquora_tunstack::StackLimits;
use std::net::IpAddr;
use std::time::Duration;

/// Timers and thresholds. Production defaults; [`Timing::fast`] shrinks them for tests.
#[derive(Clone, Debug)]
pub struct Timing {
    /// Supervisor evaluation period. Also the worst-case reaction time of the "Tor down -> block" rule
    /// besides the pool's own signals.
    pub tick: Duration,
    /// Minimum spacing of published status snapshots (<= 4 Hz).
    pub publish_interval: Duration,
    /// Timeout of one ordinary helper request sequence (prepare, verify, ...).
    pub netd_op_timeout: Duration,
    /// Timeout of the safety-critical `block` (a hung helper must not stall the supervisor for long).
    pub block_timeout: Duration,
    /// How often the cheap measured status is read back.
    pub measure_interval: Duration,
    /// How often the deep verification (leak findings, kernel UDP counter) runs.
    pub verify_interval: Duration,
    /// Consecutive failed measurements after which the helper counts as unreachable.
    pub measure_fail_threshold: u32,
    /// Hysteresis: Tor must look usable this long before the tunnel is permitted again after a block.
    pub recovery_stable: Duration,
    /// Engine-level liveness probe: period, deadline, validity of a success, failures that mean "Tor down".
    pub probe_interval: Duration,
    pub probe_timeout: Duration,
    pub probe_fresh: Duration,
    pub probe_fail_threshold: u32,
    /// Protection off and Tor down for this long: tear the tunnel down so direct traffic works.
    pub off_fallback_grace: Duration,
    /// After `retry()` the state is `Connecting` for at most this long if no lane comes up.
    pub retry_window: Duration,
    /// Backoff of restarting the lane pool / the engine after a failure.
    pub restart_min: Duration,
    pub restart_max: Duration,
    /// How long a live lane-count change waits for the new pool to serve before it is abandoned.
    pub swap_timeout: Duration,
    /// Grace of stopping the stack task.
    pub stack_grace: Duration,
    /// Periodic `reconcile` of the helper (drift of routes/DNS/rules by other software), besides the
    /// event-driven ones (wake, `notify_network_change`).
    pub reconcile_interval: Duration,
    /// A wall-clock advance beyond the monotonic one by more than this is treated as "the machine slept".
    pub wake_jump: Duration,
    /// Deadline of one `update_relay_allowlist` call. Short on purpose: the engine's pending dial waits for it
    /// (Arti's own ack wait is 3 s) and the block reaction shares the helper lock.
    pub relay_apply_timeout: Duration,
    /// Fallback poll of the engine's relay snapshot (covers a closed change channel and a missed wake-up).
    pub relay_poll: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            tick: Duration::from_millis(100),
            publish_interval: Duration::from_millis(250),
            netd_op_timeout: Duration::from_secs(30),
            block_timeout: Duration::from_secs(10),
            measure_interval: Duration::from_secs(2),
            verify_interval: Duration::from_secs(15),
            measure_fail_threshold: 3,
            recovery_stable: Duration::from_secs(3),
            probe_interval: Duration::from_secs(5),
            probe_timeout: Duration::from_secs(15),
            probe_fresh: Duration::from_secs(20),
            probe_fail_threshold: 3,
            off_fallback_grace: Duration::from_secs(10),
            retry_window: Duration::from_secs(20),
            restart_min: Duration::from_secs(1),
            restart_max: Duration::from_secs(30),
            swap_timeout: Duration::from_secs(60),
            stack_grace: Duration::from_secs(3),
            reconcile_interval: Duration::from_secs(30),
            wake_jump: Duration::from_secs(5),
            relay_apply_timeout: Duration::from_secs(5),
            relay_poll: Duration::from_secs(5),
        }
    }
}

impl Timing {
    /// Tiny timers for tests.
    pub fn fast() -> Self {
        Self {
            tick: Duration::from_millis(10),
            publish_interval: Duration::from_millis(20),
            netd_op_timeout: Duration::from_secs(5),
            block_timeout: Duration::from_secs(2),
            measure_interval: Duration::from_millis(40),
            verify_interval: Duration::from_millis(120),
            measure_fail_threshold: 3,
            recovery_stable: Duration::from_millis(60),
            probe_interval: Duration::from_millis(40),
            probe_timeout: Duration::from_secs(2),
            probe_fresh: Duration::from_millis(400),
            probe_fail_threshold: 2,
            off_fallback_grace: Duration::from_millis(150),
            retry_window: Duration::from_millis(300),
            restart_min: Duration::from_millis(20),
            restart_max: Duration::from_millis(200),
            swap_timeout: Duration::from_secs(5),
            stack_grace: Duration::from_secs(1),
            reconcile_interval: Duration::from_millis(250),
            wake_jump: Duration::from_millis(500),
            relay_apply_timeout: Duration::from_secs(1),
            relay_poll: Duration::from_millis(100),
        }
    }
}

#[derive(Clone)]
pub struct SystemConfig {
    /// TUN interface name (also permitted by the kill switch before it exists).
    pub tun_name: String,
    /// Address of the TUN. Must equal `stack.local_v4` / `local_v6` (the stack answers as that address).
    pub tun_addr_v4: Cidr,
    pub tun_addr_v6: Cidr,
    /// Resolver address handed to the OS; inside the TUN subnet (the stack intercepts port 53 anyway).
    pub dns_server: IpAddr,
    pub mtu: u16,
    /// How the OS recognises the daemon's own egress (the only non-TUN, non-LAN traffic allowed).
    pub identity: ProcessIdentity,
    /// Ranges exempt from the block when `lan_exempt` (validated by the helper against the private ranges).
    pub lan_ranges: Vec<Cidr>,
    /// Stack limits (`mtu` and `ipv6` are overwritten from this config and the settings).
    pub stack: StackLimits,
    pub lanes: LaneTuning,
    pub timing: Timing,
    /// Reverse map `ip -> name` (bounded, no fake IPs). Capacity and entry lifetime.
    pub name_map_capacity: usize,
    pub name_ttl: Duration,
    /// DNS cache size.
    pub dns_cache_entries: usize,
}

impl SystemConfig {
    pub fn new(identity: ProcessIdentity) -> Self {
        let stack = StackLimits::default();
        Self {
            tun_name: "cirquora0".into(),
            tun_addr_v4: "198.18.0.1/24".parse().expect("static cidr"),
            tun_addr_v6: "fd00:c1c::1/64".parse().expect("static cidr"),
            dns_server: "198.18.0.2".parse().expect("static ip"),
            mtu: stack.mtu as u16,
            identity,
            lan_ranges: cirquora_netd::default_lan_ranges(),
            stack,
            lanes: LaneTuning::default(),
            timing: Timing::default(),
            name_map_capacity: 8192,
            name_ttl: Duration::from_secs(30 * 60),
            dns_cache_entries: 4096,
        }
    }

    /// Test configuration: fast timers, the mock-friendly identity (`uid 1000`).
    pub fn for_tests() -> Self {
        let mut c = Self::new(ProcessIdentity {
            uid: Some(1000),
            ..Default::default()
        });
        c.timing = Timing::fast();
        let l = &mut c.lanes;
        l.publish_interval = Duration::from_millis(20);
        l.shutdown_grace = Duration::from_millis(500);
        l.probe_timeout = Duration::from_secs(2);
        l.connect_timeout = Duration::from_secs(5);
        l.interval = cirquora_health::IntervalConfig {
            fast: Duration::from_millis(30),
            normal: Duration::from_millis(30),
            max: Duration::from_millis(30),
            growth: 1.0,
            jitter_ratio: 0.0,
        };
        l.dead_after_probes = 2;
        l.backoff = cirquora_health::Backoff {
            base: Duration::from_millis(20),
            max: Duration::from_millis(100),
            max_attempts: 50,
        };
        l.failed_retry = Duration::from_millis(300);
        l.breaker.failure_threshold = 100_000;
        l.breaker.cooldown = Duration::from_millis(20);
        l.unique_delay_min = Duration::from_millis(2);
        l.unique_delay_max = Duration::from_millis(5);
        c
    }

    pub fn validate(&self) -> Result<(), SystemError> {
        let bad = |m: &str| Err(SystemError::InvalidConfig(format!("system config: {m}")));
        if self.timing.tick.is_zero() {
            return bad("tick must be > 0");
        }
        if self.timing.publish_interval < Duration::from_millis(1) {
            return bad("publish_interval must be >= 1 ms");
        }
        if self.name_map_capacity == 0 {
            return bad("name_map_capacity must be > 0");
        }
        if self.mtu as usize != self.stack.mtu {
            return bad("mtu must equal stack.mtu");
        }
        if self.tun_addr_v4.addr() != IpAddr::V4(self.stack.local_v4) {
            return bad("tun_addr_v4 must equal stack.local_v4");
        }
        if self.tun_addr_v6.addr() != IpAddr::V6(self.stack.local_v6) {
            return bad("tun_addr_v6 must equal stack.local_v6");
        }
        self.stack
            .validate()
            .map_err(|e| SystemError::InvalidConfig(format!("system config: stack limits: {e}")))
    }
}

/// Source of the Tor relay endpoints that the kill switch permits (in addition to the daemon's own identity).
/// The engine crates provide the real implementation from the consensus; the default is an empty/static list
/// (identity-based matching is then the only egress permit).
#[async_trait]
pub trait RelaySource: Send + Sync {
    async fn relays(&self) -> Vec<RelayAddr>;
}

/// A fixed relay list (also the default, empty).
#[derive(Default, Clone)]
pub struct StaticRelays(pub Vec<RelayAddr>);

#[async_trait]
impl RelaySource for StaticRelays {
    async fn relays(&self) -> Vec<RelayAddr> {
        self.0.clone()
    }
}

/// Relay source backed by the engine itself ([`cirquora_engine::TorEngine::relay_endpoints`]).
/// Only the initial list: live updates (engine change notification -> `update_relay_allowlist` ->
/// acknowledge) are the orchestrator's job, see `docs/relay-allowlist.md`.
pub struct EngineRelays(pub std::sync::Arc<dyn cirquora_engine::TorEngine>);

#[async_trait]
impl RelaySource for EngineRelays {
    async fn relays(&self) -> Vec<RelayAddr> {
        match self.0.relay_endpoints().await {
            Ok(r) => r
                .endpoints
                .into_iter()
                .map(|a| RelayAddr::new(a.ip(), a.port()))
                .collect(),
            Err(e) => {
                tracing::warn!("engine relay endpoints unavailable: {e}");
                Vec::new()
            }
        }
    }
}

/// Wall clock, injectable so that tests can simulate "the machine slept" without sleeping.
pub trait WallClock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

/// The real wall clock.
#[derive(Default, Clone, Copy)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
    fn now_ms(&self) -> i64 {
        crate::core::now_ms()
    }
}

/// Did the machine sleep? `wall_delta` is how far the wall clock advanced since the previous tick, `mono_delta`
/// how far the monotonic clock did (which does not count suspend on macOS and Linux). A wall clock that ran
/// ahead by more than `jump` means a suspend (or a forward clock step; both justify a re-verification).
pub fn wake_detected(wall_delta_ms: i64, mono_delta: Duration, jump: Duration) -> bool {
    let ahead = wall_delta_ms.saturating_sub(mono_delta.as_millis() as i64);
    ahead > jump.as_millis() as i64
}

/// Applies user settings to the pieces that are fixed per session.
pub(crate) fn needs_reconnect_fields(old: &SystemSettings, new: &SystemSettings) -> Vec<String> {
    let mut v = vec![];
    if old.ipv6 != new.ipv6 {
        v.push("ipv6".to_string());
    }
    if old.udp != new.udp {
        v.push("udp".to_string());
    }
    if old.lan_exempt != new.lan_exempt {
        v.push("lan_exempt".to_string());
    }
    if old.exit_countries != new.exit_countries {
        v.push("exit_countries".to_string());
    }
    v
}

pub(crate) fn live_fields(old: &SystemSettings, new: &SystemSettings) -> Vec<String> {
    let mut v = vec![];
    if old.lanes != new.lanes {
        v.push("lanes".to_string());
    }
    if old.dispatch != new.dispatch {
        v.push("dispatch".to_string());
    }
    if old.lane_rotation_secs != new.lane_rotation_secs {
        v.push("lane_rotation_secs".to_string());
    }
    v
}

#[cfg(test)]
mod wake_tests {
    use super::*;

    #[test]
    fn wake_is_a_forward_wall_clock_jump_only() {
        let j = Duration::from_secs(5);
        assert!(!wake_detected(100, Duration::from_millis(100), j));
        assert!(
            !wake_detected(5_000, Duration::from_millis(100), j),
            "4.9 s ahead is jitter"
        );
        assert!(wake_detected(60_000, Duration::from_millis(100), j));
        assert!(
            !wake_detected(-60_000, Duration::from_millis(100), j),
            "a backward step is not a sleep"
        );
        assert!(!wake_detected(i64::MIN, Duration::from_secs(1), j));
    }
}

#[cfg(test)]
mod engine_relays_tests {
    use super::*;
    use cirquora_engine::{MockBehavior, MockEngine};

    #[tokio::test]
    async fn engine_endpoints_become_relay_addrs() {
        let e = MockEngine::new(MockBehavior::default());
        let src = EngineRelays(e.clone());
        assert!(src.relays().await.is_empty());
        e.set_relay_endpoints(
            vec![
                "198.51.100.7:9001".parse().unwrap(),
                "[2001:db8::1]:443".parse().unwrap(),
            ],
            true,
        );
        let v = src.relays().await;
        assert_eq!(v.len(), 2);
        assert!(v.contains(&RelayAddr::new("198.51.100.7".parse().unwrap(), 9001)));
    }
}
