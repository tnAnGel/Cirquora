//! Lane events for the orchestrator / logs (bounded channel, lossy when nobody listens).

use cirquora_core::CountryCode;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneEvent {
    pub lane: u8,
    pub kind: LaneEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaneEventKind {
    /// A lane (re)started serving with a measured exit.
    Up {
        ip: IpAddr,
        country: Option<CountryCode>,
        latency_ms: u32,
        /// True when this is a replacement of a dead lane, false for the first start.
        replacement: bool,
    },
    /// The lane was declared dead by the explicit rules; its flows are being closed.
    Died { reason: String },
    /// Replacement attempts are exhausted; the lane rests in `Failed` for a while.
    Failed { reason: String },
    /// Identity changed on request or by the rotation timer (new circuits, usually new exit).
    Rotated {
        old: Option<IpAddr>,
        new: IpAddr,
        automatic: bool,
    },
    /// No other exit could be found: this lane shares its exit IP with another live lane.
    DuplicateExit { ip: IpAddr },
    /// Zero serving lanes after the initial start (the orchestrator blocks the network).
    AllDead,
    /// At least one lane serves again after `AllDead`.
    Recovered,
}
