//! Tuning of the lane pool. Defaults are production values; tests shorten them.

use cirquora_health::{Backoff, BreakerConfig, IntervalConfig, PassiveConfig};
use std::time::Duration;

/// Whether flows of different applications may share a lane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppIsolation {
    /// Default. The application is only part of the sticky key `(src_app, host)` under
    /// `DispatchPolicy::Sticky`; two applications that talk to different hosts may share a lane and
    /// therefore an exit IP. `RoundRobin` ignores the application altogether.
    #[default]
    Off,
    /// Best-effort per-application isolation, for flows whose [`crate::FlowKey::src_app`] is known:
    /// *all* flows of one application ride one lane (key = application, any host, any policy), and a new
    /// application is given the live lane that currently serves the fewest other applications, so
    /// applications share a lane only when there are more active applications than live lanes.
    /// Flows without a known application keep the policy's normal behaviour. Costs: an application
    /// no longer spreads over several exits, and it is only as good as the OS's attribution
    /// (`src_app` is `None` where the platform cannot name the process, see the crate docs).
    PerApp,
}

#[derive(Clone, Debug)]
pub struct LaneTuning {
    /// Application isolation of the dispatcher (default `Off`).
    pub app_isolation: AppIsolation,
    /// Lanes establishing (first start, replacement, rotation) at the same time.
    pub startup_parallel: usize,
    /// Liveness probes of established lanes running at the same time.
    pub probe_parallel: usize,
    /// Deadline of one exit probe.
    pub probe_timeout: Duration,
    /// Deadline of establishing one flow through a lane.
    pub connect_timeout: Duration,
    /// Adaptive liveness probe interval (fast while unhealthy, slower while healthy, jittered).
    pub interval: IntervalConfig,
    /// Rule R1: this many consecutive failed liveness probes kill a lane.
    pub dead_after_probes: u32,
    /// Rule R2: this many consecutive failed flow connects make a lane *suspect*: it is probed
    /// at once and dies if that confirming probe fails too.
    pub dead_after_flow_errors: u32,
    /// Passive flow-error window (time + count bounded).
    pub passive: PassiveConfig,
    /// Per-lane replacement backoff (exponential, full jitter). Exhausting `max_attempts` puts
    /// the lane in `Failed` until `failed_retry` elapses or it is refreshed.
    pub backoff: Backoff,
    /// How long a `Failed` lane rests before it is tried again.
    pub failed_retry: Duration,
    /// Global circuit breaker over all establish attempts: consecutive failures across lanes
    /// open it and every lane then waits for the cool-down (no restart storms).
    pub breaker: BreakerConfig,
    /// Extra identities tried to get an exit IP no other lane has.
    pub unique_attempts: u32,
    /// Jittered pause between those attempts.
    pub unique_delay_min: Duration,
    pub unique_delay_max: Duration,
    /// A lane that ended up sharing an exit IP retries to move away this often.
    pub duplicate_retry: Duration,
    /// Overrides `SystemSettings::lane_rotation_secs` (tests; the 60 s floor is enforced by
    /// `SystemSettings::validate`, not here).
    pub rotation_period: Option<Duration>,
    /// Minimum spacing of published status snapshots (<= 4 per second).
    pub publish_interval: Duration,
    /// Capacity of the events channel; events are dropped (and counted) when it is full.
    pub events_capacity: usize,
    /// Sticky mapping table: maximum entries and idle TTL.
    pub sticky_capacity: usize,
    pub sticky_ttl: Duration,
    /// How long `shutdown` waits for lane tasks before aborting them.
    pub shutdown_grace: Duration,
}

impl Default for LaneTuning {
    fn default() -> Self {
        Self {
            app_isolation: AppIsolation::Off,
            startup_parallel: 6,
            probe_parallel: 4,
            probe_timeout: Duration::from_secs(60),
            connect_timeout: Duration::from_secs(60),
            interval: IntervalConfig::default(),
            dead_after_probes: 3,
            dead_after_flow_errors: 6,
            passive: PassiveConfig::default(),
            backoff: Backoff {
                base: Duration::from_secs(1),
                max: Duration::from_secs(60),
                max_attempts: 8,
            },
            failed_retry: Duration::from_secs(120),
            breaker: BreakerConfig {
                failure_threshold: 16,
                cooldown: Duration::from_secs(30),
                max_attempts: u32::MAX,
                healthy_reset_after: Duration::from_secs(60),
            },
            unique_attempts: 4,
            unique_delay_min: Duration::from_millis(200),
            unique_delay_max: Duration::from_millis(800),
            duplicate_retry: Duration::from_secs(300),
            rotation_period: None,
            publish_interval: Duration::from_millis(250),
            events_capacity: 256,
            sticky_capacity: 4096,
            sticky_ttl: Duration::from_secs(600),
            shutdown_grace: Duration::from_secs(5),
        }
    }
}
