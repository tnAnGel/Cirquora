//! The public orchestrator API: `SystemController` and its builder.

use crate::config::{
    live_fields, needs_reconnect_fields, RelaySource, StaticRelays, SystemConfig, SystemWallClock,
    WallClock,
};
use crate::core::{
    lock, now_ms, spawn_publishers, EngineProber, ErrInfo, Inner, Prober, Rt, Session,
};
use crate::dns::{DnsCounters, LanForwarder};
use crate::error::SystemError;
use crate::events::{StatsHook, SystemEvent};
use crate::flows::{FlowCounters, FlowStats, Gate, PoolSlot};
use crate::names::NameMap;
use crate::relay::RelayStatus;
use crate::state::Phase;
use crate::tun::TunProvider;
use cirquora_core::{SystemSettings, SystemState, SystemStatus};
use cirquora_engine::TorEngine;
use cirquora_lanes::LanePool;
use cirquora_netd::{DisconnectOptions, Engine, NetdError, Posture};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, watch, Notify};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Options of [`SystemController::set_protection`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProtectionOpts {
    /// The user confirmed switching protection OFF. Required for `enable == false`.
    pub confirmed: bool,
    /// Allow switching off while the network is blocked (normally refused: the tunnel path is not healthy).
    pub force: bool,
}

impl ProtectionOpts {
    pub fn confirmed() -> Self {
        Self {
            confirmed: true,
            force: false,
        }
    }
    pub fn forced() -> Self {
        Self {
            confirmed: true,
            force: true,
        }
    }
}

/// What `apply_settings` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppliedSettings {
    /// Fields that took effect immediately.
    pub live: Vec<String>,
    /// Fields stored for the next connect.
    pub pending_reconnect: Vec<String>,
}

/// Report of [`SystemController::shutdown`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShutdownReport {
    /// The kill switch stays in the kernel: the machine remains protected (and blocked) after exit.
    pub rules_left_in_place: bool,
    pub posture: Option<Posture>,
}

/// Report of [`SystemController::adopt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdoptReport {
    pub posture: Posture,
    pub tunnel_present: bool,
}

pub struct ControllerBuilder {
    netd: Arc<Engine>,
    tor: Arc<dyn TorEngine>,
    tun: Arc<dyn TunProvider>,
    cfg: SystemConfig,
    settings: SystemSettings,
    relays: Arc<dyn RelaySource>,
    prober: Option<Arc<dyn Prober>>,
    lan: Option<Arc<dyn LanForwarder>>,
    hooks: Vec<Arc<dyn StatsHook>>,
    accept_incomplete: bool,
    direct_features: Vec<String>,
    clock: Arc<dyn WallClock>,
}

impl ControllerBuilder {
    /// Allow protection-on sessions with an engine whose relay list is not `complete` (C Tor). Default: refuse.
    /// Changeable at runtime with [`SystemController::set_accept_incomplete_relay_list`].
    pub fn accept_incomplete_relay_list(mut self, yes: bool) -> Self {
        self.accept_incomplete = yes;
        self
    }
    /// Network features that would use the direct path (see `set_direct_egress_features`).
    pub fn direct_egress_features(mut self, f: Vec<String>) -> Self {
        self.direct_features = f;
        self
    }
    /// Replace the wall clock (tests simulate a sleep with it).
    pub fn wall_clock(mut self, c: Arc<dyn WallClock>) -> Self {
        self.clock = c;
        self
    }
    pub fn config(mut self, cfg: SystemConfig) -> Self {
        self.cfg = cfg;
        self
    }
    pub fn settings(mut self, s: SystemSettings) -> Self {
        self.settings = s;
        self
    }
    pub fn relays(mut self, r: Arc<dyn RelaySource>) -> Self {
        self.relays = r;
        self
    }
    pub fn prober(mut self, p: Arc<dyn Prober>) -> Self {
        self.prober = Some(p);
        self
    }
    pub fn lan_forwarder(mut self, l: Arc<dyn LanForwarder>) -> Self {
        self.lan = Some(l);
        self
    }
    pub fn hook(mut self, h: Arc<dyn StatsHook>) -> Self {
        self.hooks.push(h);
        self
    }

    /// Must run inside a tokio runtime (spawns the publisher tasks).
    pub fn build(self) -> Result<SystemController, SystemError> {
        self.cfg.validate()?;
        self.settings.validate().map_err(SystemError::from)?;
        let (events, _) = broadcast::channel(512);
        let (status_tx, _) = watch::channel(SystemStatus::disconnected(&self.settings));
        let prober = self
            .prober
            .unwrap_or_else(|| Arc::new(EngineProber::new(self.tor.clone())));
        let inner = Arc::new(Inner {
            names: Arc::new(NameMap::new(self.cfg.name_map_capacity, self.cfg.name_ttl)),
            cfg: self.cfg,
            netd: self.netd,
            tor: self.tor,
            tun: self.tun,
            relays: self.relays,
            prober,
            lan: self.lan,
            cmd: tokio::sync::Mutex::new(()),
            net: tokio::sync::Mutex::new(()),
            rt: Mutex::new(Rt::new(self.settings)),
            session: Mutex::new(Session::default()),
            slot: Arc::new(PoolSlot::default()),
            gate: Arc::new(Gate::default()),
            fcounters: Arc::new(FlowCounters::default()),
            dcounters: Arc::new(DnsCounters::default()),
            status_tx,
            events,
            hooks: Mutex::new(self.hooks),
            publish: Arc::new(Notify::new()),
            wake: Notify::new(),
            probe_now: Notify::new(),
            relay_kick: Notify::new(),
            accept_incomplete: AtomicBool::new(self.accept_incomplete),
            direct_features: Mutex::new(self.direct_features),
            clock: self.clock,
            probe: Mutex::new(Default::default()),
            shut: Default::default(),
            tasks: Mutex::new(vec![]),
        });
        spawn_publishers(&inner);
        Ok(SystemController { inner })
    }
}

/// Orchestrator of whole-system mode. See the crate docs.
pub struct SystemController {
    inner: Arc<Inner>,
}

impl Drop for SystemController {
    /// Dropping stops this process's tasks and leaves the kernel rules untouched (I5).
    fn drop(&mut self) {
        self.inner.abort_all_sync();
    }
}

impl SystemController {
    pub fn builder(
        netd: Arc<Engine>,
        tor: Arc<dyn TorEngine>,
        tun: Arc<dyn TunProvider>,
    ) -> ControllerBuilder {
        ControllerBuilder {
            netd,
            tor,
            tun,
            cfg: SystemConfig::new(Default::default()),
            settings: SystemSettings::default(),
            relays: Arc::new(StaticRelays::default()),
            prober: None,
            lan: None,
            hooks: vec![],
            accept_incomplete: false,
            direct_features: vec![],
            clock: Arc::new(SystemWallClock),
        }
    }

    // ---- observation -----------------------------------------------------------------------

    /// Fresh status (measured protection, lanes, stack counters).
    pub fn status(&self) -> SystemStatus {
        self.inner.build_status()
    }

    /// Coalesced status stream (at most one change per `publish_interval`, 4 Hz by default).
    pub fn subscribe(&self) -> watch::Receiver<SystemStatus> {
        self.inner.status_tx.subscribe()
    }

    /// Events, never coalesced.
    pub fn events(&self) -> broadcast::Receiver<SystemEvent> {
        self.inner.events.subscribe()
    }

    pub fn add_hook(&self, h: Arc<dyn StatsHook>) {
        lock(&self.inner.hooks).push(h);
    }

    pub fn settings(&self) -> SystemSettings {
        self.inner.rt().settings.clone()
    }

    /// Setting changes stored but not yet in effect (they apply on the next connect).
    pub fn pending_reconnect(&self) -> Vec<String> {
        let rt = self.inner.rt();
        match &rt.active {
            Some(a) if matches!(rt.phase, Phase::Active | Phase::Failed) => {
                needs_reconnect_fields(a, &rt.settings)
            }
            _ => vec![],
        }
    }

    /// Runtime flag (never persisted): accept an engine whose relay list is not `complete` (C Tor) while
    /// protection is on. Default `false`: the tunnel is then not permitted, the typed warning
    /// `relay_list_incomplete` is surfaced in `last_error` and as an event.
    pub fn set_accept_incomplete_relay_list(&self, yes: bool) {
        self.inner.accept_incomplete.store(yes, Ordering::SeqCst);
        self.inner.relay_acceptance_changed(yes);
    }

    /// State of the relay allow-list loop (generation applied to the firewall, completeness, last failure).
    pub fn relay_status(&self) -> RelayStatus {
        self.inner.relay_status()
    }

    /// Declare network features of the daemon/engine that use the direct path (for example
    /// `"geoip_update_via=direct"`). With protection on, `connect` refuses (`direct_egress_feature`, I2);
    /// with protection off it only warns. Declared while a protected session runs: an event and `last_error`.
    pub fn set_direct_egress_features(&self, features: Vec<String>) {
        let i = &self.inner;
        *lock(&i.direct_features) = features.clone();
        let (active, prot) = {
            let rt = i.rt();
            (rt.phase == Phase::Active, rt.protection_on)
        };
        if !features.is_empty() && active {
            i.emit(SystemEvent::DirectEgressFeature {
                features: features.clone(),
                refused: false,
            });
            if prot {
                i.record_error(&SystemError::DirectEgress(features.join(", ")));
            }
        }
    }

    /// The network changed (new gateway, interface up/down, DHCP lease...): re-measure and repair routes, DNS
    /// and rules now instead of at the next periodic check. Always repairs to the safe side first.
    pub fn notify_network_change(&self) {
        self.inner.request_reconcile("network change");
    }

    pub fn flow_stats(&self) -> FlowStats {
        self.inner.fcounters.snapshot()
    }

    pub fn names(&self) -> &Arc<NameMap> {
        &self.inner.names
    }

    /// The lane pool of the running session (for diagnostics and tests).
    pub fn pool(&self) -> Option<Arc<LanePool>> {
        self.inner.slot.get()
    }

    /// Wait until `pred(status)` holds (polls the fresh status), at most `timeout`.
    pub async fn wait_for(
        &self,
        timeout: Duration,
        pred: impl Fn(&SystemStatus) -> bool,
    ) -> Option<SystemStatus> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let s = self.status();
            if pred(&s) {
                return Some(s);
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    // ---- commands --------------------------------------------------------------------------

    /// Connect whole-system mode with the stored settings. Returns when the rules and the TUN are installed and
    /// MEASURED (state `Connecting`, protection `Blocking`), the stack runs and the supervisor started; lanes
    /// come up in the background and the tunnel is permitted when the first lane serves (follow
    /// [`SystemController::subscribe`]). On any failure the network stays blocked when protection is on (I8).
    pub async fn connect(&self) -> Result<(), SystemError> {
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        i.check_alive()?;
        {
            let rt = i.rt();
            match rt.phase {
                Phase::Active | Phase::Preparing => {
                    return Err(SystemError::WrongState(format!(
                        "already connected or connecting ({:?})",
                        rt.state
                    )))
                }
                Phase::Idle | Phase::Failed | Phase::Disconnecting => {}
            }
        }
        i.stop_session().await;
        let settings = i.rt().settings.clone();
        i.cfg.validate()?;
        settings.validate().map_err(SystemError::from)?;
        i.check_direct_egress(settings.ip_protection)?;
        // Subscribe BEFORE the snapshot: an address announced from now on must reach the allow-list loop.
        let relay_rx = i.tor.relay_endpoints_changed();
        i.check_relay_list_before_connect(settings.ip_protection)
            .await?;
        {
            let mut rt = i.rt();
            let (state, prot) = (rt.state.clone(), rt.protection.clone());
            // Rules adopted from an earlier run stay measured; everything else starts clean.
            let adopted = rt.posture;
            rt.reset_session();
            rt.state = state;
            rt.protection = prot;
            rt.posture = adopted.filter(|p| *p != Posture::Disarmed);
            rt.phase = Phase::Preparing;
            rt.protection_on = settings.ip_protection;
            rt.active = Some(settings.clone());
        }
        i.republish();
        let relays = i.relays.relays().await;
        let plan = i.build_plan(&settings, relays);
        i.rt().plan = Some(plan.clone());

        let _n = i.net.lock().await;
        let c = tokio::time::timeout(i.cfg.timing.netd_op_timeout * 3, i.netd.connect(&plan)).await;
        let outcome = match c {
            Ok(Ok(o)) => o,
            Ok(Err(fe)) => {
                let e = SystemError::from_flow(&fe);
                return Err(i.fail_connect(e, fe.posture, settings.ip_protection));
            }
            Err(_) => {
                let e = SystemError::HelperMissing(
                    "cirquora-netd did not answer connect in time".into(),
                );
                let posture = i.netd.status().await.ok().map(|s| s.posture);
                return Err(i.fail_connect(e, posture, settings.ip_protection));
            }
        };
        {
            let mut rt = i.rt();
            rt.posture = Some(outcome.posture);
            rt.plane_up = true;
            rt.tunnel_open = false;
            rt.blocked_since_ms = now_ms();
            if let Some(n) = outcome.report.blocked_udp_packets {
                rt.netd_udp = n;
            }
        }
        // From here on the kernel rules exist (protection on): every failure leaves them in place.
        let started = async {
            let dev = i.tun.acquire(&plan).await?;
            *lock(&i.session) = Session {
                cancel: Some(CancellationToken::new()),
                ..Default::default()
            };
            i.spawn_stack(dev, &settings)?;
            Ok::<(), SystemError>(())
        }
        .await;
        if let Err(e) = started {
            let mut posture = Some(outcome.posture);
            i.stop_session().await;
            if !settings.ip_protection {
                // Nothing is armed: put the machine back as it was.
                let _ = i.netd.disconnect(DisconnectOptions::default()).await;
                posture = Some(Posture::Disarmed);
            }
            return Err(i.fail_connect(e, posture, settings.ip_protection));
        }
        {
            let cancel = lock(&i.session)
                .cancel
                .clone()
                .expect("session just created");
            let sup = tokio::spawn(i.clone().supervise(cancel.clone()));
            let pr = tokio::spawn(i.clone().probe_loop(cancel.clone()));
            let rl = tokio::spawn(i.clone().relay_loop(cancel, relay_rx));
            let mut s = lock(&i.session);
            s.supervisor = Some(sup);
            s.prober = Some(pr);
            s.relay = Some(rl);
        }
        i.rt().phase = Phase::Active;
        i.republish();
        i.relay_resync();
        Ok(())
    }

    /// Disconnect: block -> teardown -> disarm (reverse of connect), optionally followed by the stateless
    /// `restore`. A failing helper step leaves the network blocked and the state `Failed` (call again or
    /// `restore`).
    pub async fn disconnect(&self, restore_network: bool) -> Result<(), SystemError> {
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        i.check_alive()?;
        i.gate.close();
        i.rt().phase = Phase::Disconnecting;
        i.republish();
        i.stop_session().await;
        let _n = i.net.lock().await;
        let opts = DisconnectOptions {
            disarm: true,
            full_restore: restore_network,
        };
        let r =
            tokio::time::timeout(i.cfg.timing.netd_op_timeout * 4, i.netd.disconnect(opts)).await;
        match r {
            Ok(Ok(_)) => {
                {
                    let mut rt = i.rt();
                    rt.reset_session();
                }
                i.republish();
                Ok(())
            }
            Ok(Err(fe)) => Err(i.fail_cleanup(SystemError::from_flow(&fe), fe.posture)),
            Err(_) => {
                let posture = i.netd.status().await.ok().map(|s| s.posture);
                Err(i.fail_cleanup(
                    SystemError::HelperMissing(
                        "cirquora-netd did not answer disconnect in time".into(),
                    ),
                    posture,
                ))
            }
        }
    }

    /// Emergency restore (I10): stop the session, then the helper removes every rule, route, TUN and DNS
    /// override it can find by name. Idempotent. Without a reachable helper use `cirquora-restore`
    /// (the daemonless binary of the same code).
    pub async fn restore(&self) -> Result<cirquora_netd::RestoreReport, SystemError> {
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        i.gate.close();
        i.rt().phase = Phase::Disconnecting;
        i.republish();
        i.stop_session().await;
        let _n = i.net.lock().await;
        let r = tokio::time::timeout(i.cfg.timing.netd_op_timeout * 2, i.netd.restore()).await;
        match r {
            Ok(Ok(rep)) => {
                i.emit(SystemEvent::Restored {
                    removed: rep.removed.clone(),
                    errors: rep.errors.clone(),
                });
                if rep.errors.is_empty() {
                    i.rt().reset_session();
                    i.republish();
                } else {
                    let msg = format!(
                        "restore incomplete: {}. Run `cirquora-restore` as administrator",
                        rep.errors.join("; ")
                    );
                    let e = SystemError::Netd {
                        step: "restore".into(),
                        cause: msg,
                        netd_code: "backend".into(),
                        posture: None,
                    };
                    let _ = i.fail_cleanup(e, None);
                }
                Ok(rep)
            }
            Ok(Err(e)) => Err(i.fail_cleanup(SystemError::from_netd("restore", &e, None), None)),
            Err(_) => Err(i.fail_cleanup(
                SystemError::HelperMissing("cirquora-netd did not answer restore in time".into()),
                None,
            )),
        }
    }

    /// Switch the kill switch on or off at runtime.
    ///
    /// * enable while connected: the helper arms with the tunnel permit only if Tor already carries traffic, so
    ///   there is no window and no interruption.
    /// * disable: requires `opts.confirmed`; refused while the network is blocked (tunnel not healthy) unless
    ///   `opts.force`; the helper disarms with the tunnel up (all traffic is already inside the TUN).
    /// * not connected: only the stored setting changes.
    pub async fn set_protection(
        &self,
        enable: bool,
        opts: ProtectionOpts,
    ) -> Result<(), SystemError> {
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        i.check_alive()?;
        if !enable && !opts.confirmed {
            return Err(SystemError::ConfirmationRequired(
                "switching IP-exposure protection off needs an explicit confirmation".into(),
            ));
        }
        let (phase, cur, open, plane_up, plan, settings) = {
            let rt = i.rt();
            (
                rt.phase,
                rt.protection_on,
                rt.tunnel_open,
                rt.plane_up,
                rt.plan.clone(),
                rt.active.clone(),
            )
        };
        if phase != Phase::Active {
            if matches!(phase, Phase::Idle) {
                i.rt().settings.ip_protection = enable;
                i.rt().protection_on = enable;
                i.emit(SystemEvent::ProtectionChanged { enabled: enable });
                i.republish();
                return Ok(());
            }
            return Err(SystemError::WrongState(format!(
                "protection cannot be changed while {phase:?}"
            )));
        }
        if enable == cur {
            return Ok(());
        }
        let (Some(mut plan), Some(settings)) = (plan, settings) else {
            return Err(SystemError::WrongState("no active session".into()));
        };
        let _n = i.net.lock().await;
        if enable {
            if !plane_up {
                // Paused (protection was off and Tor down): arm FIRST, then rebuild the tunnel.
                plan.ip_protection = true;
                let c =
                    tokio::time::timeout(i.cfg.timing.netd_op_timeout * 3, i.netd.connect(&plan))
                        .await;
                match c {
                    Ok(Ok(o)) => {
                        let dev = i.tun.acquire(&plan).await?;
                        i.spawn_stack(dev, &settings)?;
                        let mut rt = i.rt();
                        rt.plane_up = true;
                        rt.tunnel_open = false;
                        rt.posture = Some(o.posture);
                        rt.blocked_since_ms = now_ms();
                        rt.plan = Some(plan);
                    }
                    Ok(Err(fe)) => {
                        let e = SystemError::from_flow(&fe);
                        i.record_error(&e);
                        return Err(e);
                    }
                    Err(_) => {
                        let e = SystemError::HelperMissing("enabling protection timed out".into());
                        i.record_error(&e);
                        return Err(e);
                    }
                }
            } else {
                let c = tokio::time::timeout(
                    i.cfg.timing.netd_op_timeout * 2,
                    i.netd
                        .set_protection(true, &plan.protection_plan(open), open),
                )
                .await;
                match c {
                    Ok(Ok(_)) => {
                        let mut rt = i.rt();
                        rt.posture = Some(if open {
                            Posture::Armed
                        } else {
                            Posture::Blocking
                        });
                        if !open {
                            rt.blocked_since_ms = now_ms();
                        }
                        plan.ip_protection = true;
                        rt.plan = Some(plan);
                    }
                    Ok(Err(fe)) => {
                        let e = SystemError::from_flow(&fe);
                        i.rt().posture = fe.posture;
                        i.record_error(&e);
                        return Err(e);
                    }
                    Err(_) => {
                        let e = SystemError::HelperMissing("enabling protection timed out".into());
                        i.record_error(&e);
                        return Err(e);
                    }
                }
            }
            let mut rt = i.rt();
            rt.protection_on = true;
            rt.settings.ip_protection = true;
            rt.helper_unreachable = false;
            rt.measure_failures = 0;
        } else {
            if !open && !opts.force {
                return Err(SystemError::WrongState(
                    "the network is blocked because Tor is not usable: protection is not switched off while \
                     the tunnel is unhealthy (use force to override)"
                        .into(),
                ));
            }
            if plane_up {
                let c = tokio::time::timeout(
                    i.cfg.timing.netd_op_timeout * 2,
                    i.netd
                        .set_protection(false, &plan.protection_plan(open), open),
                )
                .await;
                match c {
                    Ok(Ok(_)) => {}
                    Ok(Err(fe)) => {
                        let e = SystemError::from_flow(&fe);
                        i.record_error(&e);
                        return Err(e);
                    }
                    Err(_) => {
                        let e = SystemError::HelperMissing("disabling protection timed out".into());
                        i.record_error(&e);
                        return Err(e);
                    }
                }
            }
            let mut rt = i.rt();
            rt.protection_on = false;
            rt.settings.ip_protection = false;
            rt.posture = Some(Posture::Disarmed);
            rt.helper_unreachable = false;
            rt.measure_failures = 0;
            plan.ip_protection = false;
            rt.plan = Some(plan);
        }
        i.emit(SystemEvent::ProtectionChanged { enabled: enable });
        i.republish();
        i.wake.notify_one();
        // Rules were (re)installed from the plan: push the current relay list.
        i.relay_resync();
        Ok(())
    }

    /// "New IP" for the given lanes (empty = all).
    pub fn refresh_lanes(&self, ids: &[u8]) -> Result<usize, SystemError> {
        match self.inner.slot.get() {
            Some(p) => p.refresh(ids).map_err(SystemError::from),
            None => Err(SystemError::WrongState("lanes are not running".into())),
        }
    }

    /// "Retry" of the blocked banner: refresh every lane, restart what is down, and show `Connecting` for at most
    /// `retry_window` before falling back to `Blocked`.
    pub async fn retry(&self) -> Result<(), SystemError> {
        let phase = self.inner.rt().phase;
        match phase {
            Phase::Failed | Phase::Idle => self.connect().await,
            Phase::Active => {
                {
                    let mut rt = self.inner.rt();
                    rt.retrying_until = Some(Instant::now() + self.inner.cfg.timing.retry_window);
                    rt.retry_requested = true;
                }
                if let Some(p) = self.inner.slot.get() {
                    let _ = p.refresh(&[]);
                }
                self.inner.wake.notify_one();
                self.inner.republish();
                Ok(())
            }
            _ => Err(SystemError::WrongState(format!("retry while {phase:?}"))),
        }
    }

    /// Store new settings. While connected: lane count, dispatch policy and rotation take effect live (a new
    /// pool is started and swapped in once it serves: no gap); `ipv6`, `udp`, `lan_exempt`, `exit_countries`
    /// wait for the next connect. `ip_protection` is changed with [`SystemController::set_protection`].
    pub async fn apply_settings(
        &self,
        new: SystemSettings,
    ) -> Result<AppliedSettings, SystemError> {
        new.validate().map_err(SystemError::from)?;
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        i.check_alive()?;
        let (phase, base, protection_on) = {
            let rt = i.rt();
            (rt.phase, rt.active.clone(), rt.protection_on)
        };
        let Some(base) = base.filter(|_| phase == Phase::Active) else {
            i.rt().settings = new;
            i.republish();
            return Ok(AppliedSettings::default());
        };
        if new.ip_protection != protection_on {
            return Err(SystemError::WrongState(
                "change the kill switch with set_protection (it needs a confirmation to switch off)".into(),
            ));
        }
        let live = live_fields(&base, &new);
        let pending = needs_reconnect_fields(&base, &new);
        let pool_change =
            base.lanes != new.lanes || base.lane_rotation_secs != new.lane_rotation_secs;
        if pool_change {
            let mut for_pool = base.clone();
            for_pool.lanes = new.lanes;
            for_pool.lane_rotation_secs = new.lane_rotation_secs;
            for_pool.dispatch = new.dispatch;
            self.swap_pool(&for_pool).await?;
        } else if base.dispatch != new.dispatch {
            if let Some(p) = i.slot.get() {
                p.set_dispatch(new.dispatch);
            }
        }
        {
            let mut rt = i.rt();
            if let Some(a) = rt.active.as_mut() {
                a.lanes = new.lanes;
                a.dispatch = new.dispatch;
                a.lane_rotation_secs = new.lane_rotation_secs;
            }
            rt.settings = new;
        }
        i.emit(SystemEvent::SettingsApplied {
            live: live.clone(),
            pending_reconnect: pending.clone(),
        });
        i.republish();
        Ok(AppliedSettings {
            live,
            pending_reconnect: pending,
        })
    }

    /// Make before break: the new pool must serve a lane before it replaces the old one, so the tunnel is never
    /// closed because of a settings change.
    async fn swap_pool(&self, s: &SystemSettings) -> Result<(), SystemError> {
        let i = &self.inner;
        if i.slot.get().is_none() {
            return Err(SystemError::WrongState(
                "the lanes are still starting: change the lane count when they are up".into(),
            ));
        }
        let t = i.cfg.timing.swap_timeout;
        let new = tokio::time::timeout(t, LanePool::start(i.tor.clone(), s, i.cfg.lanes.clone()))
            .await
            .map_err(|_| SystemError::Lanes("starting the new lane pool timed out".into()))?
            .map_err(SystemError::from)?;
        if !new.wait_alive(1, t).await {
            new.shutdown().await;
            return Err(SystemError::Lanes(
                "the new lane pool did not come up; the old one keeps serving".into(),
            ));
        }
        if let Some(old) = i.slot.set(Some(Arc::new(new))) {
            tokio::spawn(async move { old.shutdown().await });
        }
        Ok(())
    }

    /// Daemon start: look at the kernel (measured). If rules from an earlier run exist the controller reports
    /// them (`Disconnected` + protection `Blocking`), never opens anything, and a later `connect`, `disconnect`
    /// or `restore` takes over.
    pub async fn adopt(&self) -> Result<AdoptReport, SystemError> {
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        i.check_alive()?;
        if i.rt().phase != Phase::Idle {
            return Err(SystemError::WrongState(
                "adopt is only valid before connecting".into(),
            ));
        }
        let _n = i.net.lock().await;
        let st = i
            .with_timeout(i.cfg.timing.netd_op_timeout, "status", i.netd.status())
            .await
            .map_err(|e| {
                let err = SystemError::from_netd("status", &e, None);
                i.record_error(&err);
                err
            })?;
        let mut posture = st.posture;
        if posture == Posture::Armed {
            // Rules from an earlier run permit the TUN but nobody carries traffic: fail closed.
            if i.netd.block().await.is_ok() {
                posture = Posture::Blocking;
            }
        }
        if posture != Posture::Disarmed {
            let mut rt = i.rt();
            rt.posture = Some(posture);
            rt.blocked_since_ms = now_ms();
            rt.protection_on = true;
        }
        i.republish();
        Ok(AdoptReport {
            posture,
            tunnel_present: st.tunnel_present(),
        })
    }

    /// Graceful shutdown of this process's part: stops the session and lane pool. With protection on the
    /// kill switch STAYS in the kernel (the tunnel permit is withdrawn first), so the machine is never left
    /// unprotected by accident; the report says so. With protection off the tunnel is removed so the direct
    /// network keeps working. Idempotent.
    pub async fn shutdown(&self) -> ShutdownReport {
        let i = &self.inner;
        let _c = i.cmd.lock().await;
        if i.shut.swap(true, Ordering::SeqCst) {
            let posture = i.rt().posture;
            return ShutdownReport {
                rules_left_in_place: posture.is_some_and(|p| p != Posture::Disarmed),
                posture,
            };
        }
        let (protection_on, was_active) = {
            let rt = i.rt();
            (rt.protection_on, rt.phase != Phase::Idle || rt.plane_up)
        };
        i.gate.close();
        i.rt().phase = Phase::Disconnecting;
        i.republish();
        i.stop_session().await;
        let _n = i.net.lock().await;
        let mut posture = i.rt().posture;
        if was_active || posture.is_some() {
            if protection_on {
                if let Ok(st) = i.netd.status().await {
                    posture = Some(st.posture);
                    if st.posture == Posture::Armed
                        && i.with_timeout(i.cfg.timing.block_timeout, "block", i.netd.block())
                            .await
                            .is_ok()
                    {
                        posture = Some(Posture::Blocking);
                    }
                }
            } else {
                let _ = i.netd.teardown().await;
                posture = Some(Posture::Disarmed);
            }
        }
        let left = protection_on && posture.is_some_and(|p| p != Posture::Disarmed);
        {
            let mut rt = i.rt();
            let st = (rt.state.clone(), rt.protection.clone());
            rt.reset_session();
            rt.state = st.0;
            rt.protection = st.1;
            rt.posture = posture.filter(|_| left);
            rt.blocked_since_ms = now_ms();
        }
        i.republish();
        i.emit(SystemEvent::Shutdown {
            rules_left_in_place: left,
        });
        // Let the publisher flush the last status, then stop it.
        tokio::time::sleep(i.cfg.timing.publish_interval * 2).await;
        for h in lock(&i.tasks).drain(..) {
            h.abort();
        }
        ShutdownReport {
            rules_left_in_place: left,
            posture,
        }
    }
}

impl Inner {
    /// I2: refuse a protected session while a feature of ours uses the direct path.
    fn check_direct_egress(&self, protection: bool) -> Result<(), SystemError> {
        let f = lock(&self.direct_features).clone();
        if f.is_empty() {
            return Ok(());
        }
        self.emit(SystemEvent::DirectEgressFeature {
            features: f.clone(),
            refused: protection,
        });
        if protection {
            let e = SystemError::DirectEgress(format!(
                "{}: these features bypass Tor and would show the real IP address while protection is on; route \
                 them through Tor or switch them off",
                f.join(", ")
            ));
            self.record_error(&e);
            return Err(e);
        }
        Ok(())
    }

    /// Before anything is installed: a running engine whose list is visibly incomplete is refused (protection
    /// on, not accepted). An engine that is not started yet is judged by the allow-list loop once it is ready.
    async fn check_relay_list_before_connect(&self, protection: bool) -> Result<(), SystemError> {
        if !protection || !self.engine_dials_network() || self.accepts_incomplete() {
            return Ok(());
        }
        if !matches!(
            *self.tor.state().borrow(),
            cirquora_core::EngineState::Ready
        ) {
            return Ok(());
        }
        let complete = match self.tor.relay_endpoints().await {
            Ok(r) => r.complete && crate::relay::sanitize(&r).1,
            Err(_) => false,
        };
        if complete {
            return Ok(());
        }
        let e = SystemError::RelayListIncomplete(
            "the engine cannot announce every relay address it will dial, so the kill switch cannot be \
             relay-exact; accept an incomplete list explicitly or use an engine that announces its dials"
                .into(),
        );
        self.record_error(&e);
        self.emit(SystemEvent::RelayListIncomplete {
            reason: e.to_string(),
            accepted: false,
        });
        Err(e)
    }

    /// Ask the supervisor for a drift check (wake, network change).
    pub(crate) fn request_reconcile(&self, reason: &str) {
        self.rt().reconcile_req = Some(reason.to_string());
        self.wake.notify_one();
    }

    /// Connect failed. Protection on and the rules installed: the network STAYS blocked (I8). Otherwise roll
    /// the tunnel back so the machine is as before.
    fn fail_connect(
        &self,
        e: SystemError,
        posture: Option<Posture>,
        protection: bool,
    ) -> SystemError {
        self.fail_cleanup_inner(&e, posture, protection);
        e
    }

    pub(crate) fn fail_cleanup(&self, e: SystemError, posture: Option<Posture>) -> SystemError {
        let prot = self.rt().protection_on;
        self.fail_cleanup_inner(&e, posture, prot);
        e
    }

    fn fail_cleanup_inner(&self, e: &SystemError, posture: Option<Posture>, _protection: bool) {
        {
            let mut rt = self.rt();
            rt.phase = Phase::Failed;
            rt.fail_reason = Some(e.to_string());
            rt.posture = posture;
            rt.unknown_rules = posture.is_none() && !matches!(e, SystemError::HelperMissing(_));
            rt.helper_unreachable = matches!(e, SystemError::HelperMissing(_)) && posture.is_none();
            rt.plane_up = false;
            rt.tunnel_open = false;
            if posture.is_some_and(|p| p != Posture::Disarmed) {
                rt.blocked_since_ms = now_ms();
            }
            rt.last_error = Some(ErrInfo {
                code: e.code().to_string(),
                message: e.to_string(),
            });
        }
        self.record_error(e);
        self.republish();
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn is<T: Send + Sync>() {}
    is::<SystemController>();
    let _ = NetdError::Io(String::new());
    let _: Option<SystemState> = None;
}
