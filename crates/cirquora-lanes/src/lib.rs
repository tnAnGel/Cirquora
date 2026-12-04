//! # cirquora-lanes
//!
//! System mode keeps `SystemSettings::lanes` (8..=22, default 12) **lanes** alive: persistent Tor
//! identities with their own isolation key, circuits and (best effort) exit IP. This crate is
//! the pool that creates, watches, replaces and rotates them, and the dispatcher that hands each
//! new TCP flow a live lane.
//!
//! ```ignore
//! let pool = LanePool::start(engine, &settings, LaneTuning::default()).await?;
//! pool.wait_alive(settings.lanes as usize, Duration::from_secs(120)).await;
//! let lane = pool.pick(&FlowKey::new("example.com", 443).with_app("firefox"))?; // Err(NoLane): reset the flow
//! let stream = lane.connect(&TargetAddr::Domain("example.com".into(), 443)).await?;
//! let mut snap = pool.subscribe();          // coalesced <= 4 Hz; `snap.borrow().apply_to(&mut system_status)`
//! let mut dead = pool.all_dead();           // true => orchestrator blocks the network
//! pool.refresh(&[3]).unwrap();              // "new IP" of lane 3
//! pool.shutdown().await;
//! ```
//!
//! ## Lifecycle of a lane
//! One tokio task per lane drives the 9-state `HealthState` machine of `cirquora-health`
//! (`transition` is the only way state changes):
//! `Stopped -> Starting` (establish: parallelism-bounded by `startup_parallel`, gated by the
//! global breaker) `-> Ready -> Healthy`; failed probe `-> Degraded`; dead `-> Recovering`
//! (backoff) `-> Starting` ...; attempts exhausted `-> Failed` (rests `failed_retry`, or a
//! `refresh`); shutdown `-> Stopping -> Stopped`. A lane *serves* in `Ready/Healthy/Degraded`
//! (`HealthState::is_serving`); `lanes_alive` counts those.
//!
//! ## When is a lane dead? (explicit rules, no timers)
//! * **R1** `dead_after_probes` (3) consecutive failed active HTTPS liveness probes
//!   (`TorEngine::probe_exit` through the lane's key; adaptive jittered interval, bounded
//!   by `probe_parallel` and `probe_timeout`).
//! * **R2** `dead_after_flow_errors` (6) consecutive failed flow connects mark the lane
//!   *suspect*; it is probed at once and dies if that confirming probe fails. A passive
//!   error-rate window (`PassiveMonitor`) only moves the lane to `Degraded` and triggers an
//!   immediate probe; it never kills a lane by itself.
//!
//! A dead lane: flows are closed (`ConnectionAborted`, not hung), its exit IP is released, its
//! isolation key is forgotten, and it is replaced with a **new identity** (new key generation
//! `lane:{len}:{n}:g{generation}` plus `rotate_isolation`) after an exponential, fully
//! jittered backoff. A **global circuit breaker** opens after consecutive establish failures
//! across lanes (restart storm / network down) and makes every lane wait for the cool-down;
//! there is no unbounded loop: attempts are rate limited and bounded per lane.
//!
//! ## Unique exits
//! Each (re)establish probes the exit and claims the IP in a registry with one slot per lane
//! (bounded by the lane count). If another lane holds it, up to `unique_attempts` further
//! identities are tried. If none is unique the lane serves anyway and is reported with
//! `duplicate_exit = true` (never hidden); it retries to move away every `duplicate_retry`.
//!
//! ## Rotation
//! `lane_rotation_secs` (>= 60) rotates every lane make-before-break (new identity is
//! established and probed first, then swapped; open flows keep their circuits). Lane `i` first
//! rotates after `period*(i+1)/N`, then every period +-5 %: no lockstep. `refresh(ids)` does
//! the same on request and forces a new IP (`avoid` the old one).
//!
//! ## Dispatcher
//! [`LanePool::pick`] returns a serving lane (healthy before degraded) or `Err(NoLane)`.
//! `Sticky` (default): mapping `(src_app, dst host)` -> lane in a bounded LRU with sliding TTL, dropped
//! and re-picked when the lane stopped serving. `RoundRobin`: even spread over serving lanes.
//! [`LaneHandle::connect`] uses the lane's current key and the strict geo policy built from
//! `exit_countries`, counts bytes and flows (RAII), and fails closed.
//!
//! ### Default policy and application isolation
//! **Default: `DispatchPolicy::Sticky` with `AppIsolation::Off`.** A flow is mapped by `(src_app, host)`
//! (host lower-cased, trailing dot and port ignored), the mapping lives in a bounded LRU
//! (`sticky_capacity` 4096, sliding `sticky_ttl` 600 s) and is dropped when the lane stops serving. New
//! mappings take the next healthy lane round robin. Consequences, stated plainly: **lanes do not isolate by
//! application by default.** Two applications reaching *different* hosts can share a lane and an exit IP,
//! and under `RoundRobin` the application is ignored entirely; threat-model asset A8 (per-application
//! separation) is therefore *not* provided unless the operator opts in.
//!
//! Opt in with `LaneTuning::app_isolation = AppIsolation::PerApp`: for flows whose [`FlowKey::src_app`] is
//! known, the key becomes the application alone (all its hosts, both policies), and a new application gets
//! the live lane serving the fewest other applications. Different applications then share a lane only when
//! there are more active applications than live lanes. `src_app` plumbing: [`FlowKey::with_app`] /
//! the public field, which the TUN adapter fills **only if the platform can attribute the flow to a process**
//! (a packet-level TUN does not carry the process; as of this writing the system-mode adapter does not
//! attribute flows, so `src_app` is `None` there and the default behaviour applies, see above). The
//! plumbing in this crate is complete and tested; the OS-specific attribution is the adapter's job.
//! behaviour. The name is truncated to 256 bytes and memory stays bounded by `sticky_capacity`.
//!
//! ## Status for the orchestrator
//! [`LanePool::status`] (fresh) and [`LanePool::subscribe`] (coalesced `watch`, one change per
//! `publish_interval`) yield [`LanesSnapshot`] (alive count, per-lane `LaneStatus`, median
//! latency, exit countries, totals, `all_dead`); `LanesSnapshot::apply_to` merges it into a
//! `SystemStatus`. [`LanePool::all_dead`] is the kill-switch signal. [`LanePool::take_events`]
//! is a bounded, lossy `LaneEvent` channel.
//!
//! Not in scope: the engine lifecycle (the pool calls `TorEngine::start`, never `stop`), the
//! firewall, TUN and DNS.

#![forbid(unsafe_code)]

mod config;
mod core;
mod dispatch;
mod events;
mod handle;
mod key;
mod lane;
mod lru;
mod pool;
mod registry;
mod snapshot;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
#[cfg(test)]
mod tests;

pub use config::{AppIsolation, LaneTuning};
pub use dispatch::{FlowKey, LaneAvail, NoLane};
pub use events::{LaneEvent, LaneEventKind};
pub use handle::LaneHandle;
pub use key::{lane_key, parse_lane_key};
pub use pool::LanePool;
pub use snapshot::LanesSnapshot;
