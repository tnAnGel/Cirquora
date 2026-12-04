//! Events (not coalesced: every state change is delivered) and the statistics hook.

use cirquora_core::{SystemState, SystemStatus};

#[derive(Clone, Debug, PartialEq)]
pub enum SystemEvent {
    /// Every transition of [`SystemState`], in order. Transitions are always legal (see `state::is_legal`).
    StateChanged {
        from: SystemState,
        to: SystemState,
    },
    /// Tor became unusable. `network_blocked == true`: the helper stopped permitting the tunnel (no traffic
    /// can leave). `false`: protection is off, traffic is NOT blocked, the UI shows a warning.
    Blocked {
        since_ms: i64,
        reason: String,
        network_blocked: bool,
    },
    /// Tor is usable again and the tunnel is permitted.
    Unblocked,
    /// `restore()` finished. `errors` is non-empty when parts could not be removed.
    Restored {
        removed: Vec<String>,
        errors: Vec<String>,
    },
    /// The helper cannot be reached (code `helper_missing`).
    HelperMissing {
        message: String,
    },
    ProtectionChanged {
        enabled: bool,
    },
    /// The measured rules deviated from what the controller expects and were repaired (fail closed).
    ProtectionRepaired {
        detail: String,
    },
    /// A leak finding of `netd.verify()`; the tunnel was closed.
    LeakFinding {
        detail: String,
    },
    /// Any other error, with a stable code (see `SystemError::code`).
    Error {
        code: String,
        message: String,
    },
    /// Protection is off and Tor is down: the tunnel was torn down so that direct traffic works.
    TunnelPaused,
    TunnelResumed,
    SettingsApplied {
        live: Vec<String>,
        pending_reconnect: Vec<String>,
    },
    /// The kill switch's relay allow-list could not be updated to `generation`; the engine's dial for it stays
    /// blocked (never acknowledged) and the update is retried with backoff.
    RelayAllowlistFailed {
        generation: u64,
        message: String,
    },
    /// The allow-list now covers `generation` (`count` endpoints); the engine was acknowledged afterwards.
    RelayAllowlistApplied {
        generation: u64,
        count: usize,
    },
    /// The engine cannot promise that every address it dials is announced (C Tor, truncated or unavailable
    /// list). `accepted`: the caller allowed this (`accept_incomplete_relay_list`); otherwise the tunnel is not
    /// permitted while protection is on.
    RelayListIncomplete {
        reason: String,
        accepted: bool,
    },
    /// Routes, DNS, TUN or the kill switch had been changed by someone else and the helper repaired them
    /// (always to the safe side first). `errors` are things that could not be repaired.
    DriftDetected {
        reason: String,
        rearmed: bool,
        reprepared: bool,
        tun_recreated: bool,
        errors: Vec<String>,
    },
    /// The machine slept (wall clock ran ahead of the monotonic clock); everything was re-verified.
    WakeDetected {
        slept_ms: i64,
    },
    /// A network feature (for example the GeoIP updater on the direct path) would leave the machine outside
    /// Tor. `refused`: whole-system mode with protection on refused to connect because of it.
    DirectEgressFeature {
        features: Vec<String>,
        refused: bool,
    },
    /// Graceful shutdown. `rules_left_in_place`: the kill switch stays in the kernel.
    Shutdown {
        rules_left_in_place: bool,
    },
}

/// Optional recorder interface so that the statistics project can attach without this crate depending on it.
/// Called from the publisher task (never from the state machine), must be quick and must not call back into the
/// controller.
pub trait StatsHook: Send + Sync + 'static {
    /// A coalesced status (at most 4 per second).
    fn on_status(&self, _status: &SystemStatus) {}
    /// Every event, in order.
    fn on_event(&self, _event: &SystemEvent) {}
}
