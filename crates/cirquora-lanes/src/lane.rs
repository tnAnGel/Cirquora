//! Shared state of one lane. All mutation goes through the 9-state machine of `cirquora-health`;
//! an input that is illegal in the current state is ignored, never forced.

use crate::events::{LaneEvent, LaneEventKind};
use cirquora_core::{ExitInfo, HealthState, LaneStatus};
use cirquora_engine::IsolationKey;
use cirquora_health::{transition, Input, PassiveConfig, PassiveMonitor, PassiveVerdict};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Pool-wide change notification + bounded event channel.
pub(crate) struct Hub {
    pub changed: Notify,
    events: mpsc::Sender<LaneEvent>,
    dropped: AtomicU64,
    pub epoch: Instant,
}

impl Hub {
    pub fn new(events: mpsc::Sender<LaneEvent>) -> Self {
        Self {
            changed: Notify::new(),
            events,
            dropped: AtomicU64::new(0),
            epoch: Instant::now(),
        }
    }
    pub fn emit(&self, lane: u8, kind: LaneEventKind) {
        if self.events.try_send(LaneEvent { lane, kind }).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        self.changed.notify_one();
    }
    pub fn dropped_events(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
    pub fn now(&self) -> Duration {
        Instant::now().saturating_duration_since(self.epoch)
    }
}

pub(crate) struct LaneInner {
    pub state: HealthState,
    pub key: IsolationKey,
    pub next_gen: u64,
    pub exit: Option<ExitInfo>,
    pub latency_ms: Option<u32>,
    pub last_error: Option<String>,
    pub ip_changed_at: Option<i64>,
    pub last_ok: Option<i64>,
    pub token: CancellationToken,
    passive: PassiveMonitor,
    passive_cfg: PassiveConfig,
}

/// What a flow needs to know about its lane at connect time.
pub(crate) struct View {
    pub state: HealthState,
    pub key: IsolationKey,
    pub token: CancellationToken,
}

pub(crate) struct LaneShared {
    pub id: u8,
    pub hub: Arc<Hub>,
    inner: Mutex<LaneInner>,
    pub active_flows: AtomicU32,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
    pub flow_fail_streak: AtomicU32,
    /// Wakes the worker for an immediate probe (passive degradation, suspect lane).
    pub kick: Notify,
    /// A new identity was requested (user "new IP" / refresh).
    pub refresh: Notify,
    /// Cut a replacement backoff short (refresh of a dead lane).
    pub revive: Notify,
    /// The first establish attempt finished (successfully or not).
    pub initial_done: AtomicBool,
    dead_after_flow_errors: u32,
}

impl LaneShared {
    pub fn new(id: u8, hub: Arc<Hub>, passive: PassiveConfig, dead_after_flow_errors: u32) -> Self {
        Self {
            id,
            hub,
            inner: Mutex::new(LaneInner {
                state: HealthState::Stopped,
                key: crate::key::lane_key(id, 0),
                next_gen: 0,
                exit: None,
                latency_ms: None,
                last_error: None,
                ip_changed_at: None,
                last_ok: None,
                token: CancellationToken::new(),
                passive: PassiveMonitor::new(passive.clone()),
                passive_cfg: passive,
            }),
            active_flows: AtomicU32::new(0),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            flow_fail_streak: AtomicU32::new(0),
            kick: Notify::new(),
            refresh: Notify::new(),
            revive: Notify::new(),
            initial_done: AtomicBool::new(false),
            dead_after_flow_errors,
        }
    }

    pub fn state(&self) -> HealthState {
        lock(&self.inner).state
    }

    pub fn view(&self) -> View {
        let g = lock(&self.inner);
        View {
            state: g.state,
            key: g.key.clone(),
            token: g.token.clone(),
        }
    }

    pub fn ip(&self) -> Option<IpAddr> {
        lock(&self.inner).exit.as_ref().and_then(|e| e.ip)
    }

    /// Feed the state machine; illegal transitions are ignored.
    pub fn apply(&self, input: Input) -> bool {
        let mut g = lock(&self.inner);
        let ok = Self::apply_locked(&mut g, input);
        drop(g);
        if ok {
            self.hub.changed.notify_one();
        }
        ok
    }

    fn apply_locked(g: &mut LaneInner, input: Input) -> bool {
        match transition(g.state, input) {
            Some((next, _effects)) => {
                g.state = next;
                true
            }
            None => false,
        }
    }

    /// Reserve the next identity generation of this lane.
    pub fn take_gen(&self) -> u64 {
        let mut g = lock(&self.inner);
        let n = g.next_gen;
        g.next_gen += 1;
        n
    }

    /// The lane (re)starts serving with a freshly established identity. State must be `Starting`.
    pub fn install_fresh(&self, key: IsolationKey, exit: ExitInfo, latency: Duration) {
        {
            let mut g = lock(&self.inner);
            g.key = key;
            g.exit = Some(exit);
            g.latency_ms = Some(latency.as_millis().min(u32::MAX as u128) as u32);
            g.last_error = None;
            g.ip_changed_at = Some(now_unix());
            g.last_ok = Some(now_unix());
            if g.token.is_cancelled() {
                g.token = CancellationToken::new();
            }
            g.passive = PassiveMonitor::new(g.passive_cfg.clone());
            Self::apply_locked(&mut g, Input::EngineReady);
            Self::apply_locked(&mut g, Input::ProbeOk { latency });
        }
        self.flow_fail_streak.store(0, Ordering::Relaxed);
        self.hub.changed.notify_one();
    }

    /// Make-before-break identity swap: the lane keeps serving; flows already open continue on
    /// the old circuits, new flows use the new key. Returns the key that was replaced.
    pub fn install_rotation(
        &self,
        key: IsolationKey,
        exit: ExitInfo,
        latency: Duration,
    ) -> IsolationKey {
        let mut g = lock(&self.inner);
        let old = std::mem::replace(&mut g.key, key);
        let changed = g.exit.as_ref().and_then(|e| e.ip) != exit.ip;
        g.exit = Some(exit);
        g.latency_ms = Some(latency.as_millis().min(u32::MAX as u128) as u32);
        g.last_ok = Some(now_unix());
        g.last_error = None;
        if changed {
            g.ip_changed_at = Some(now_unix());
        }
        drop(g);
        self.hub.changed.notify_one();
        old
    }

    /// A successful liveness probe. Returns `(old_ip, new_ip)` when the measured exit moved
    /// (engine-wide circuit refresh, relay change).
    pub fn probe_ok(
        &self,
        latency: Duration,
        exit: ExitInfo,
    ) -> Option<(Option<IpAddr>, Option<IpAddr>)> {
        let mut g = lock(&self.inner);
        Self::apply_locked(&mut g, Input::ProbeOk { latency });
        g.latency_ms = Some(latency.as_millis().min(u32::MAX as u128) as u32);
        g.last_ok = Some(now_unix());
        g.last_error = None;
        let old = g.exit.as_ref().and_then(|e| e.ip);
        let moved = exit.ip.is_some() && old != exit.ip;
        let new = exit.ip;
        if moved {
            g.exit = Some(exit);
            g.ip_changed_at = Some(now_unix());
        } else if let Some(e) = g.exit.as_mut() {
            if e.country.is_none() {
                e.country = exit.country;
            }
        }
        drop(g);
        self.flow_fail_streak.store(0, Ordering::Relaxed);
        self.hub.changed.notify_one();
        moved.then_some((old, new))
    }

    pub fn probe_failed(&self, err: &str) {
        let mut g = lock(&self.inner);
        Self::apply_locked(&mut g, Input::ProbeFailed);
        g.last_error = Some(err.to_string());
        drop(g);
        self.hub.changed.notify_one();
    }

    pub fn set_error(&self, err: &str) {
        lock(&self.inner).last_error = Some(err.to_string());
        self.hub.changed.notify_one();
    }

    /// Establishing failed while `Starting`.
    pub fn establish_failed(&self, err: &str) {
        let mut g = lock(&self.inner);
        Self::apply_locked(&mut g, Input::EngineFailed);
        g.last_error = Some(err.to_string());
        drop(g);
        self.hub.changed.notify_one();
    }

    /// The lane is dead: leave the serving states, close every flow (cancel the token) and
    /// forget the measured exit. Returns the old key.
    pub fn bury(&self, reason: &str) -> IsolationKey {
        let mut g = lock(&self.inner);
        Self::apply_locked(&mut g, Input::BreakerTripped);
        g.token.cancel();
        g.exit = None;
        g.latency_ms = None;
        g.last_error = Some(reason.to_string());
        let key = g.key.clone();
        drop(g);
        self.hub.changed.notify_one();
        key
    }

    /// Shutdown: close every flow and walk to `Stopped`.
    pub fn stop(&self) -> IsolationKey {
        let mut g = lock(&self.inner);
        g.token.cancel();
        Self::apply_locked(&mut g, Input::StopRequested);
        Self::apply_locked(&mut g, Input::Stopped);
        g.exit = None;
        g.latency_ms = None;
        let key = g.key.clone();
        drop(g);
        self.hub.changed.notify_one();
        key
    }

    /// Passive observation of one flow outcome.
    pub fn record_flow(&self, ok: bool, err: Option<&str>) {
        let now = self.hub.now();
        let mut g = lock(&self.inner);
        let verdict = g.passive.record(now, ok);
        match verdict {
            Some(PassiveVerdict::Degraded) => {
                Self::apply_locked(&mut g, Input::PassiveError);
            }
            Some(PassiveVerdict::Healthy) => {
                Self::apply_locked(&mut g, Input::PassiveRecovered);
            }
            None => {}
        }
        if !ok {
            if let Some(e) = err {
                g.last_error = Some(e.to_string());
            }
        }
        drop(g);
        let kick = if ok {
            self.flow_fail_streak.store(0, Ordering::Relaxed);
            false
        } else {
            let n = self.flow_fail_streak.fetch_add(1, Ordering::Relaxed) + 1;
            n == self.dead_after_flow_errors
        };
        if kick || verdict == Some(PassiveVerdict::Degraded) {
            self.kick.notify_one();
        }
        if verdict.is_some() {
            self.hub.changed.notify_one();
        }
    }

    pub fn suspect(&self) -> bool {
        self.flow_fail_streak.load(Ordering::Relaxed) >= self.dead_after_flow_errors
    }

    pub fn status(&self, duplicate_exit: bool) -> LaneStatus {
        let g = lock(&self.inner);
        LaneStatus {
            id: self.id,
            state: g.state,
            exit: g.exit.clone(),
            latency_ms: g.latency_ms,
            active_flows: self.active_flows.load(Ordering::Relaxed),
            bytes_in: self.bytes_in.load(Ordering::Relaxed),
            bytes_out: self.bytes_out.load(Ordering::Relaxed),
            last_error: g.last_error.clone(),
            ip_changed_at: g.ip_changed_at,
            last_ok: g.last_ok,
            duplicate_exit: duplicate_exit && g.state.is_serving(),
        }
    }
}
