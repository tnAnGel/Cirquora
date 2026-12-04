//! Shared internals of the controller: runtime state `Rt`, the publisher, session plumbing.

use crate::config::{RelaySource, SystemConfig};
use crate::dns::{DnsCounters, LanForwarder, SystemDns};
use crate::error::SystemError;
use crate::events::{StatsHook, SystemEvent};
use crate::flows::{FlowCounters, Gate, PoolSlot, SystemFlowHandler};
use crate::names::NameMap;
use crate::state::{self, Inputs, Phase};
use crate::tun::{AnyTun, TunProvider};
use async_trait::async_trait;
use cirquora_core::{
    ConnectMode, GeoPolicy, Ipv6Policy, ProtectionState, SystemSettings, SystemState, SystemStatus,
};
use cirquora_dns::{DnsConfig, DnsService, FixedIsolation};
use cirquora_engine::{IsolationKey, StreamOptions, TorEngine};
use cirquora_netd::{Engine, NetPlan, Posture, RelayAddr};
use cirquora_tunstack::{Stack, StackStats};
use std::future::Future;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The engine-level liveness probe ("is Tor usable right now?"). Default: `TorEngine::probe_exit` through a
/// dedicated isolation key.
#[async_trait]
pub trait Prober: Send + Sync {
    async fn probe(&self) -> Result<(), String>;
}

pub struct EngineProber {
    engine: Arc<dyn TorEngine>,
}

impl EngineProber {
    pub fn new(engine: Arc<dyn TorEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Prober for EngineProber {
    async fn probe(&self) -> Result<(), String> {
        let opts = StreamOptions {
            isolation: IsolationKey("system:liveness".into()),
            geo: GeoPolicy::default(),
        };
        self.engine
            .probe_exit(&opts)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ErrInfo {
    pub code: String,
    pub message: String,
}

#[derive(Default, Clone)]
pub(crate) struct ProbeState {
    pub fails: u32,
    pub last_ok: Option<Instant>,
}

/// Everything the state derivation and the commands share (guarded by a std mutex, never held over `.await`).
pub(crate) struct Rt {
    /// Stored (desired) settings: what the next connect uses.
    pub settings: SystemSettings,
    /// Settings of the running session (live changes update it).
    pub active: Option<SystemSettings>,
    pub phase: Phase,
    pub protection_on: bool,
    pub plane_up: bool,
    pub tunnel_open: bool,
    pub ever_open: bool,
    pub posture: Option<Posture>,
    pub blocked_since_ms: i64,
    pub measure_failures: u32,
    pub helper_unreachable: bool,
    pub retrying_until: Option<Instant>,
    pub retry_requested: bool,
    pub pool_failed: bool,
    pub unknown_rules: bool,
    pub fail_reason: Option<String>,
    pub last_error: Option<ErrInfo>,
    pub state: SystemState,
    pub protection: ProtectionState,
    pub udp_base: u64,
    pub netd_udp: u64,
    pub stack_stats: Option<Arc<StackStats>>,
    pub plan: Option<NetPlan>,
    /// Last relay snapshot's completeness (`None`: not looked at yet in this session).
    /// `protection_on` as of the last `republish` (what the published state/protection were derived with).
    pub shown_protection_on: bool,
    pub relay_complete: Option<bool>,
    /// The `relay_list_incomplete` warning was surfaced for the current condition (re-armed when it ends).
    pub relay_warned: bool,
    /// The last allow-list update failed (cause); cleared by the next success. Degrades a permitted tunnel.
    pub relay_failed: Option<String>,
    /// Allow-list generation the firewall is known to permit (and the engine was acknowledged for).
    pub relay_gen: u64,
    pub relay_count: usize,
    /// A drift check was requested (wake, network change); the supervisor picks it up.
    pub reconcile_req: Option<String>,
}

impl Rt {
    pub fn new(settings: SystemSettings) -> Self {
        let settings_protection = settings.ip_protection;
        Self {
            protection_on: settings.ip_protection,
            settings,
            active: None,
            phase: Phase::Idle,
            plane_up: false,
            tunnel_open: false,
            ever_open: false,
            posture: None,
            blocked_since_ms: 0,
            measure_failures: 0,
            helper_unreachable: false,
            retrying_until: None,
            retry_requested: false,
            pool_failed: false,
            unknown_rules: false,
            fail_reason: None,
            last_error: None,
            state: SystemState::Disconnected,
            protection: ProtectionState::Off,
            udp_base: 0,
            netd_udp: 0,
            stack_stats: None,
            plan: None,
            shown_protection_on: settings_protection,
            relay_complete: None,
            relay_warned: false,
            relay_failed: None,
            relay_gen: 0,
            relay_count: 0,
            reconcile_req: None,
        }
    }

    pub fn reset_session(&mut self) {
        let settings = self.settings.clone();
        let (state, protection) = (self.state.clone(), self.protection.clone());
        *self = Rt::new(settings);
        self.state = state;
        self.protection = protection;
    }

    fn inputs(&self, alive: u8, total: u8, now: Instant) -> Inputs {
        Inputs {
            phase: self.phase,
            fail_reason: self.fail_reason.clone(),
            lanes_alive: alive,
            lanes_total: total,
            protection_on: self.protection_on,
            posture: self.posture,
            helper_unreachable: self.helper_unreachable,
            tunnel_open: self.tunnel_open,
            plane_up: self.plane_up,
            ever_open: self.ever_open,
            retrying: self.retrying_until.is_some_and(|t| now < t),
            pool_failed: self.pool_failed,
            blocked_since_ms: self.blocked_since_ms,
            unknown_rules: self.unknown_rules,
            relay_degraded: self.relay_failed.is_some(),
        }
    }
}

/// Handles of the running session.
#[derive(Default)]
pub(crate) struct Session {
    pub cancel: Option<CancellationToken>,
    pub stack: Option<StackRun>,
    pub supervisor: Option<JoinHandle<()>>,
    pub prober: Option<JoinHandle<()>>,
    pub relay: Option<JoinHandle<()>>,
}

pub(crate) struct StackRun {
    pub cancel: CancellationToken,
    pub handle: JoinHandle<std::io::Result<()>>,
    pub stats: Arc<StackStats>,
}

pub(crate) struct Inner {
    pub cfg: SystemConfig,
    pub netd: Arc<Engine>,
    pub tor: Arc<dyn TorEngine>,
    pub tun: Arc<dyn TunProvider>,
    pub relays: Arc<dyn RelaySource>,
    pub prober: Arc<dyn Prober>,
    pub lan: Option<Arc<dyn LanForwarder>>,
    /// Serialises user commands (may be held for a long time, e.g. a live lane swap).
    pub cmd: tokio::sync::Mutex<()>,
    /// Serialises sequences of helper calls (short). The supervisor takes only this one, so the "Tor down ->
    /// block" reaction never waits for a long command.
    pub net: tokio::sync::Mutex<()>,
    pub rt: Mutex<Rt>,
    pub session: Mutex<Session>,
    pub slot: Arc<PoolSlot>,
    pub gate: Arc<Gate>,
    pub names: Arc<NameMap>,
    pub fcounters: Arc<FlowCounters>,
    pub dcounters: Arc<DnsCounters>,
    pub status_tx: watch::Sender<SystemStatus>,
    pub events: broadcast::Sender<SystemEvent>,
    pub hooks: Mutex<Vec<Arc<dyn StatsHook>>>,
    pub publish: Arc<Notify>,
    pub wake: Notify,
    pub probe_now: Notify,
    /// Wakes the relay allow-list loop for a forced re-push (rules were re-installed from the plan).
    pub relay_kick: Notify,
    /// Runtime flag, never persisted: the caller accepts an engine relay list that is not `complete`.
    pub accept_incomplete: AtomicBool,
    /// Network features that would use the direct path (I2); see `SystemController::set_direct_egress_features`.
    pub direct_features: Mutex<Vec<String>>,
    pub clock: Arc<dyn crate::config::WallClock>,
    pub probe: Mutex<ProbeState>,
    pub shut: AtomicBool,
    pub tasks: Mutex<Vec<JoinHandle<()>>>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Inner {
    pub fn rt(&self) -> MutexGuard<'_, Rt> {
        lock(&self.rt)
    }

    pub fn emit(&self, ev: SystemEvent) {
        let _ = self.events.send(ev);
    }

    pub fn check_alive(&self) -> Result<(), SystemError> {
        if self.shut.load(std::sync::atomic::Ordering::SeqCst) {
            Err(SystemError::Shutdown)
        } else {
            Ok(())
        }
    }

    /// Record an error for the status line and the event stream.
    pub fn record_error(&self, e: &SystemError) {
        let msg = e.to_string();
        {
            let mut rt = self.rt();
            rt.last_error = Some(ErrInfo {
                code: e.code().to_string(),
                message: msg.clone(),
            });
        }
        if let SystemError::HelperMissing(m) = e {
            self.emit(SystemEvent::HelperMissing { message: m.clone() });
        }
        self.emit(SystemEvent::Error {
            code: e.code().to_string(),
            message: msg,
        });
    }

    /// Recompute the derived state, emit every transition (always legal), wake the publisher.
    pub fn republish(&self) {
        let snap = self.slot.get().map(|p| p.status());
        let now = Instant::now();
        let mut rt = self.rt();
        let (alive, total) = match &snap {
            Some(s) => (s.lanes_alive, s.lanes_total),
            None => (0, rt.active.as_ref().unwrap_or(&rt.settings).lanes),
        };
        let (target, prot) = state::derive(&rt.inputs(alive, total, now));
        if target != rt.state {
            let mut prev = rt.state.clone();
            for step in state::path(&prev, &target) {
                debug_assert!(state::is_legal(&prev, &step));
                let _ = self.events.send(SystemEvent::StateChanged {
                    from: prev.clone(),
                    to: step.clone(),
                });
                prev = step;
            }
            rt.state = target;
        }
        rt.protection = prot;
        rt.shown_protection_on = rt.protection_on;
        drop(rt);
        self.publish.notify_one();
    }

    pub fn build_status(&self) -> SystemStatus {
        let snap = self.slot.get().map(|p| p.status());
        let rt = self.rt();
        let mut s = SystemStatus::disconnected(&rt.settings);
        s.mode = ConnectMode::WholeSystem;
        // State, protection and `ip_protection_enabled` all come from the last `republish`, so a status never
        // combines a fresh field with a derivation made before a command changed it.
        s.state = rt.state.clone();
        s.protection = rt.protection.clone();
        s.ip_protection_enabled = if rt.phase == Phase::Idle {
            rt.settings.ip_protection
        } else {
            rt.shown_protection_on
        };
        s.lanes_total = rt.active.as_ref().unwrap_or(&rt.settings).lanes;
        let stack_udp = rt
            .stack_stats
            .as_ref()
            .map_or(0, |st| st.snapshot().blocked_udp_packets);
        s.blocked_udp_packets = rt.udp_base + stack_udp + rt.netd_udp;
        let last_error = rt
            .last_error
            .as_ref()
            .map(|e| format!("{}: {}", e.code, e.message));
        drop(rt);
        if let Some(snap) = snap {
            snap.apply_to(&mut s);
        }
        if last_error.is_some() {
            s.last_error = last_error;
        }
        s
    }

    // ---- helper calls with timeouts --------------------------------------------------------

    pub async fn with_timeout<T>(
        &self,
        d: Duration,
        what: &str,
        f: impl Future<Output = Result<T, cirquora_netd::NetdError>>,
    ) -> Result<T, cirquora_netd::NetdError> {
        match tokio::time::timeout(d, f).await {
            Ok(r) => r,
            Err(_) => Err(cirquora_netd::NetdError::Timeout(format!(
                "{what} did not finish in {d:?}"
            ))),
        }
    }

    pub fn build_plan(&self, s: &SystemSettings, relays: Vec<RelayAddr>) -> NetPlan {
        NetPlan {
            tun_name: self.cfg.tun_name.clone(),
            tun_addr_v4: self.cfg.tun_addr_v4,
            tun_addr_v6: (s.ipv6 == Ipv6Policy::Route).then_some(self.cfg.tun_addr_v6),
            mtu: self.cfg.mtu,
            default_route_via_tun: true,
            dns_redirect: true,
            dns_server: Some(self.cfg.dns_server),
            ipv6: s.ipv6,
            lan_exempt: s.lan_exempt,
            lan_ranges: if s.lan_exempt {
                self.cfg.lan_ranges.clone()
            } else {
                vec![]
            },
            relay_allowlist: relays,
            identity: self.cfg.identity.clone(),
            ip_protection: s.ip_protection,
        }
    }

    // ---- session plumbing ------------------------------------------------------------------

    /// Create the stack on `dev` and run it in its own task. Requires the session token.
    pub fn spawn_stack(&self, dev: AnyTun, settings: &SystemSettings) -> Result<(), SystemError> {
        let cancel = {
            let s = lock(&self.session);
            match &s.cancel {
                Some(c) => c.child_token(),
                None => return Err(SystemError::Stack("no active session".into())),
            }
        };
        let geo = GeoPolicy {
            allow: settings.exit_countries.clone(),
            exclude: vec![],
            strict: true,
        };
        let iso = Arc::new(FixedIsolation(StreamOptions {
            isolation: IsolationKey("system:dns".into()),
            geo,
        }));
        let mut dcfg = DnsConfig::new(iso);
        dcfg.ipv6 = settings.ipv6;
        dcfg.cache_entries = self.cfg.dns_cache_entries;
        let svc = DnsService::new(self.tor.clone(), dcfg)?;
        let dns = Arc::new(SystemDns {
            svc,
            names: self.names.clone(),
            lan_exempt: settings.lan_exempt,
            lan: self.lan.clone(),
            extra_blocked: vec![],
            counters: self.dcounters.clone(),
        });
        let handler = Arc::new(SystemFlowHandler {
            slot: self.slot.clone(),
            gate: self.gate.clone(),
            names: self.names.clone(),
            counters: self.fcounters.clone(),
        });
        let mut limits = self.cfg.stack.clone();
        limits.ipv6 = settings.ipv6;
        limits.mtu = self.cfg.mtu as usize;
        let stack = Stack::new(handler, dns, limits)
            .map_err(|e| SystemError::Stack(format!("cannot create the stack: {e}")))?;
        let stats = stack.stats();
        let c = cancel.clone();
        let handle = tokio::spawn(async move { stack.run(dev, c).await });
        self.rt().stack_stats = Some(stats.clone());
        lock(&self.session).stack = Some(StackRun {
            cancel,
            handle,
            stats,
        });
        Ok(())
    }

    /// Stop only the stack task (pause, resume, or part of a full stop). Counts its UDP drops into the base.
    pub async fn stop_stack(&self) {
        let run = lock(&self.session).stack.take();
        let Some(mut run) = run else { return };
        run.cancel.cancel();
        if tokio::time::timeout(self.cfg.timing.stack_grace, &mut run.handle)
            .await
            .is_err()
        {
            run.handle.abort();
            let _ = (&mut run.handle).await;
        }
        let mut rt = self.rt();
        rt.udp_base += run.stats.snapshot().blocked_udp_packets;
        rt.stack_stats = None;
    }

    /// Stop everything the session owns: supervisor, prober, stack, lane pool. The helper is NOT touched (the
    /// kernel rules stay until the caller decides otherwise).
    pub async fn stop_session(&self) {
        let (cancel, sup, prober, relay) = {
            let mut s = lock(&self.session);
            (
                s.cancel.take(),
                s.supervisor.take(),
                s.prober.take(),
                s.relay.take(),
            )
        };
        if let Some(c) = &cancel {
            c.cancel();
        }
        for h in [sup, prober, relay].into_iter().flatten() {
            h.abort();
            let _ = h.await;
        }
        self.gate.close();
        self.stop_stack().await;
        if let Some(pool) = self.slot.set(None) {
            pool.shutdown().await;
        }
        self.names.clear();
        *lock(&self.probe) = ProbeState::default();
    }

    /// Synchronous best-effort stop for `Drop`: cancels and aborts, touches nothing else.
    pub fn abort_all_sync(&self) {
        let mut s = lock(&self.session);
        if let Some(c) = s.cancel.take() {
            c.cancel();
        }
        if let Some(h) = s.supervisor.take() {
            h.abort();
        }
        if let Some(h) = s.prober.take() {
            h.abort();
        }
        if let Some(h) = s.relay.take() {
            h.abort();
        }
        if let Some(r) = s.stack.take() {
            r.cancel.cancel();
            r.handle.abort();
        }
        drop(s);
        self.gate.close();
        let _ = self.slot.set(None);
        for h in lock(&self.tasks).drain(..) {
            h.abort();
        }
    }
}

/// Status publisher (coalesced) and the event-to-hooks forwarder. Both hold only a `Weak`.
pub(crate) fn spawn_publishers(inner: &Arc<Inner>) {
    let min = inner.cfg.timing.publish_interval;
    let notify = inner.publish.clone();
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let status_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
            let Some(inner) = weak.upgrade() else { break };
            let st = inner.build_status();
            inner.status_tx.send_if_modified(|cur| {
                if *cur != st {
                    *cur = st.clone();
                    true
                } else {
                    false
                }
            });
            let hooks: Vec<Arc<dyn StatsHook>> = lock(&inner.hooks).clone();
            for h in hooks {
                h.on_status(&st);
            }
            drop(inner);
            tokio::time::sleep(min).await;
        }
    });
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let mut rx = inner.events.subscribe();
    let ev_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let Some(inner) = weak.upgrade() else { break };
                    let hooks: Vec<Arc<dyn StatsHook>> = lock(&inner.hooks).clone();
                    for h in hooks {
                        h.on_event(&ev);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    lock(&inner.tasks).extend([status_task, ev_task]);
}
