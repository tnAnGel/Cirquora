//! # cirquora-system: the whole-system mode orchestrator
//!
//! [`SystemController`] implements whole-system mode: it owns the `SystemState` machine, drives the
//! privileged helper through the order-enforcing `cirquora_netd::Engine`, runs the userspace stack
//! (`cirquora-tunstack`) on the TUN, maps every TCP flow to a Tor lane (`cirquora-lanes`) and every DNS question to
//! `TorEngine::resolve` (`cirquora-dns`), and publishes a coalesced `SystemStatus`.
//!
//! The design, the state diagram and the sequences are in `docs/system-mode-architecture.md`. Short version:
//!
//! * **Connect**: `Preparing` (helper: arm -> prepare -> verify, rules measured) -> `Connecting{n/N}` (stack
//!   and lanes start; the network stays `Blocking`) -> first live lane -> helper `unblock` (+ measured `Armed`) ->
//!   `Connected` / `Degraded`. Failure anywhere: the kill switch stays armed (I8), state `Failed`/`Blocked`.
//! * **Tor down** (all lanes dead, engine failed/stopped, probe failing): flow gate closed at once, helper `block`,
//!   state `Blocked`, protection `Blocking{since}`. **Recovery**: >= 1 live lane for `recovery_stable` AND a probe
//!   that succeeded after that -> `unblock` (hysteresis, no flapping).
//! * **Protection off** (user-confirmed): never blocks; Tor down shows `Blocked` with a warning and, after a grace,
//!   the tunnel is torn down so direct traffic works; it is rebuilt on recovery.
//! * **Protection state is measured** (`status`/`verify` of the helper), never assumed (I7).
//! * `disconnect` = block -> teardown -> disarm; `restore` = stateless emergency removal; `shutdown` leaves the
//!   rules in place when protection is on.
//!
//! `#![forbid(unsafe_code)]`: the TUN descriptor comes from the helper as an `OwnedFd` (see [`tun::FdTunProvider`]).

#![forbid(unsafe_code)]

pub mod config;
mod controller;
mod core;
pub mod dns;
pub mod error;
pub mod events;
pub mod flows;
pub mod gateway;
pub mod names;
mod relay;
pub mod service;
pub mod state;
pub mod tun;

mod supervisor;

pub use crate::core::{EngineProber, Prober};
pub use config::{
    wake_detected, EngineRelays, RelaySource, StaticRelays, SystemConfig, SystemWallClock, Timing,
    WallClock,
};
pub use controller::{
    AdoptReport, AppliedSettings, ControllerBuilder, ProtectionOpts, ShutdownReport,
    SystemController,
};
pub use dns::LanForwarder;
pub use error::SystemError;
pub use events::{StatsHook, SystemEvent};
pub use flows::FlowStats;
pub use names::NameMap;
pub use relay::RelayStatus;
pub use tun::{AnyTun, MemTunProvider, TunProvider};
#[cfg(unix)]
pub use tun::{FdSource, FdTunProvider};
