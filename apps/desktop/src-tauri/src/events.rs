//! Backend events -> UI events.
//!
//! * `cirquora://status-batch`: `ProxyStatus[]`, coalesced per proxy id, at most [`FLUSH`] apart
//!   (4 Hz) no matter how fast the backend publishes.
//! * `cirquora://engine`: `EngineState`; `cirquora://activity`: `ActivityEvent`.
//! * Lag (a lagged receiver, or `Event::Lagged` after a daemon reconnect) triggers a full
//!   re-sync: all current statuses plus the engine state are re-emitted.
//! * `cirquora://geoip` / `cirquora://geoip-updated`: GeoIP database lifecycle (docs/design-notes.md); the
//!   update also raises a native notification (when `settings.notifications` is on).
//! * `cirquora://stats-updated`: statistics changed (re-query what is on screen; <= 1 per 5 s).
//! * `cirquora://system`: the full `SystemStatus` (whole-system mode), latest wins, at most [`FLUSH`]
//!   apart (4 Hz). `cirquora://system-blocked`: `{ since_ms, reason, network_blocked }`, never coalesced
//!   (emitted only when the network really is blocked). A re-sync also re-emits the status.
//! * Native notifications (opt-in via `settings.notifications`) for engine failure, endpoints
//!   entering `failed`, and (system mode) "Network blocked", "Reconnected", "Lane pool degraded".

use crate::backend::Backend;
use crate::sysmode::state_tag;
use cirquora_core::{EngineState, HealthState, ProxyStatus, SystemStatus};
use cirquora_ipc::{Command, Event};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

pub const EV_STATUS: &str = "cirquora://status-batch";
pub const EV_ENGINE: &str = "cirquora://engine";
pub const EV_ACTIVITY: &str = "cirquora://activity";
/// `GeoipStatus` of the local GeoIP database (every lifecycle change).
pub const EV_GEOIP: &str = "cirquora://geoip";
/// `{ version, build_epoch }`: a newer GeoIP database was installed automatically.
pub const EV_GEOIP_UPDATED: &str = "cirquora://geoip-updated";
/// Statistics changed (the daemon coalesces to at most one per 5 s); the payload is `null`.
pub const EV_STATS: &str = "cirquora://stats-updated";
/// `SystemStatus` (coalesced to <= 4 Hz).
pub const EV_SYSTEM: &str = "cirquora://system";
/// `{ since_ms, reason, network_blocked }`: the machine's traffic is being blocked.
pub const EV_SYSTEM_BLOCKED: &str = "cirquora://system-blocked";
pub const FLUSH: Duration = Duration::from_millis(250);

/// Where events go (the Tauri `AppHandle` in the app, a recorder in tests).
pub trait Sink: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: Value);
    fn notify(&self, title: &str, body: &str);
}

#[derive(Default)]
pub struct Flags {
    pub notifications: AtomicBool,
}

impl Flags {
    pub fn set_notifications(&self, on: bool) {
        self.notifications.store(on, Ordering::Relaxed);
    }
}

/// Latest whole-system status, for the tray (and anything else in the shell that follows it).
pub type SysWatch = watch::Sender<Option<SystemStatus>>;

struct Forwarder {
    sink: Arc<dyn Sink>,
    flags: Arc<Flags>,
    pending: BTreeMap<String, ProxyStatus>,
    known: HashMap<String, HealthState>,
    sys_pending: Option<SystemStatus>,
    /// State tag of the last status that was flushed (`None` until seeded): transitions notify.
    sys_prev: Option<&'static str>,
    sys_tx: Option<SysWatch>,
}

impl Forwarder {
    fn track(&mut self, s: &ProxyStatus, newly_failed: &mut u32) {
        let prev = self.known.insert(s.id.to_string(), s.state);
        if s.state == HealthState::Failed && prev.is_some_and(|p| p != HealthState::Failed) {
            *newly_failed += 1;
        }
    }

    /// Emit the latest system status and notify on transitions (never on the seeding re-sync).
    fn flush_system(&mut self, notify: bool) {
        let Some(st) = self.sys_pending.take() else {
            return;
        };
        let tag = state_tag(&st.state);
        if let Ok(v) = serde_json::to_value(&st) {
            self.sink.emit(EV_SYSTEM, v);
        }
        if notify && self.flags.notifications.load(Ordering::Relaxed) {
            match (self.sys_prev, tag) {
                (Some("blocked"), "connected" | "degraded") => {
                    self.sink
                        .notify("Cirquora", "Reconnected: traffic flows through Tor again.");
                }
                (Some("connected"), "degraded") => {
                    self.sink.notify(
                        "Cirquora: lane pool degraded",
                        &format!(
                            "{} of {} lanes are alive. Lanes are rebuilt automatically.",
                            st.lanes_alive, st.lanes_total
                        ),
                    );
                }
                _ => {}
            }
        }
        self.sys_prev = Some(tag);
        if let Some(tx) = &self.sys_tx {
            tx.send_replace(Some(st));
        }
    }

    fn system_blocked(&mut self, since_ms: i64, reason: &str, network_blocked: bool) {
        if network_blocked {
            self.sink.emit(
                EV_SYSTEM_BLOCKED,
                serde_json::json!({
                    "since_ms": since_ms, "reason": reason, "network_blocked": true
                }),
            );
        }
        if self.flags.notifications.load(Ordering::Relaxed) {
            if network_blocked {
                self.sink.notify(
                    "Cirquora: network blocked",
                    "Network blocked \u{2013} Tor unavailable. Open Cirquora to retry or restore the network.",
                );
            } else {
                self.sink.notify(
                    "Cirquora: Tor unavailable",
                    "Tor is unavailable and protection is off: traffic is NOT blocked and shows your real IP address.",
                );
            }
        }
    }

    fn flush(&mut self) {
        self.flush_system(true);
        if self.pending.is_empty() {
            return;
        }
        let batch: Vec<ProxyStatus> = std::mem::take(&mut self.pending).into_values().collect();
        let mut failed = 0;
        for s in &batch {
            self.track(s, &mut failed);
        }
        if let Ok(v) = serde_json::to_value(&batch) {
            self.sink.emit(EV_STATUS, v);
        }
        if failed > 0 && self.flags.notifications.load(Ordering::Relaxed) {
            let body = if failed == 1 {
                "A proxy endpoint failed. Open Cirquora for details.".to_owned()
            } else {
                format!("{failed} proxy endpoints failed. Open Cirquora for details.")
            };
            self.sink.notify("Cirquora", &body);
        }
    }

    fn engine(&mut self, state: &EngineState) {
        if let Ok(v) = serde_json::to_value(state) {
            self.sink.emit(EV_ENGINE, v);
        }
        if let EngineState::Failed { reason } = state {
            if self.flags.notifications.load(Ordering::Relaxed) {
                self.sink
                    .notify("Cirquora: Tor engine failed", &truncate(reason, 160));
            }
        }
    }

    /// Re-emit everything after missed events. Never notifies (it is not news).
    async fn resync(&mut self, backend: &dyn Backend) {
        self.pending.clear();
        if let Ok(v) = backend.call(Command::ListProxies).await {
            if let Ok(views) = serde_json::from_value::<Vec<cirquora_ipc::ProxyView>>(v) {
                let all: Vec<ProxyStatus> = views.into_iter().map(|p| p.status).collect();
                self.known = all.iter().map(|s| (s.id.to_string(), s.state)).collect();
                if let Ok(v) = serde_json::to_value(&all) {
                    self.sink.emit(EV_STATUS, v);
                }
            }
        }
        if let Ok(v) = backend.call(Command::GeoipStatus).await {
            // Older daemons do not know the command: ignore silently.
            if let Ok(d) = serde_json::from_value::<cirquora_core::GeoipStatus>(v) {
                if let Ok(v) = serde_json::to_value(&d) {
                    self.sink.emit(EV_GEOIP, v);
                }
            }
        }
        if let Ok(v) = backend.call(Command::EngineStatus).await {
            if let Ok(d) = serde_json::from_value::<cirquora_ipc::EngineStatusDto>(v) {
                if let Ok(v) = serde_json::to_value(&d.state) {
                    self.sink.emit(EV_ENGINE, v);
                }
            }
        }
        // Whole-system status: measured, re-emitted at once (not news, so no notification).
        if let Ok(v) = backend.call(Command::SystemStatus).await {
            if let Ok(st) = serde_json::from_value::<SystemStatus>(v) {
                self.sys_pending = Some(st);
                self.flush_system(false);
            }
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        s.chars().take(max).collect::<String>() + "..."
    }
}

/// Runs until the backend's event channel closes (or the task is aborted).
pub async fn run(backend: Arc<dyn Backend>, sink: Arc<dyn Sink>, flags: Arc<Flags>) {
    run_with(backend, sink, flags, None).await
}

/// Like [`run`], also publishing the latest system status to `sys` (the tray follows it).
pub async fn run_with(
    backend: Arc<dyn Backend>,
    sink: Arc<dyn Sink>,
    flags: Arc<Flags>,
    sys: Option<SysWatch>,
) {
    let mut rx = backend.events();
    let mut f = Forwarder {
        sink,
        flags,
        pending: BTreeMap::new(),
        known: HashMap::new(),
        sys_pending: None,
        sys_prev: None,
        sys_tx: sys,
    };
    // Seed `known` so the first failure transition is detected correctly.
    f.resync(backend.as_ref()).await;
    let mut tick = tokio::time::interval(FLUSH);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(Event::StatusBatch { batch }) => {
                    for s in batch.changed {
                        f.pending.insert(s.id.to_string(), s);
                    }
                }
                Ok(Event::Engine { state }) => f.engine(&state),
                Ok(Event::Activity { event }) => {
                    if let Ok(v) = serde_json::to_value(&event) {
                        f.sink.emit(EV_ACTIVITY, v);
                    }
                }
                Ok(Event::ConfigChanged) => {}
                Ok(Event::System { status }) => f.sys_pending = Some(*status),
                Ok(Event::SystemBlocked { since_ms, reason, network_blocked }) => {
                    f.system_blocked(since_ms, &reason, network_blocked);
                }
                Ok(Event::StatsUpdated) => f.sink.emit(EV_STATS, Value::Null),
                Ok(Event::GeoipStatus { status }) => {
                    if let Ok(v) = serde_json::to_value(&status) {
                        f.sink.emit(EV_GEOIP, v);
                    }
                }
                Ok(Event::GeoipUpdated { version, build_epoch }) => {
                    f.sink.emit(
                        EV_GEOIP_UPDATED,
                        serde_json::json!({ "version": version, "build_epoch": build_epoch }),
                    );
                    if f.flags.notifications.load(Ordering::Relaxed) {
                        f.sink.notify(
                            "Cirquora",
                            &format!("GeoIP database updated automatically \u{b7} build {version}"),
                        );
                    }
                }
                Ok(Event::Lagged { .. }) | Err(RecvError::Lagged(_)) => {
                    f.resync(backend.as_ref()).await;
                }
                Err(RecvError::Closed) => break,
            },
            _ = tick.tick() => f.flush(),
        }
    }
    f.flush();
}
