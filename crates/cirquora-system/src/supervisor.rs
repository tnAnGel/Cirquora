//! The supervisor: one task per session that turns observed signals (lane pool, engine state, liveness probe,
//! helper measurements) into helper actions (`block`, `unblock`, pause/resume of the tunnel, repairs) and
//! republishes the derived state. It never opens a window: the only actions it takes toward "more permissive"
//! are `unblock` after a measured recovery and the documented protection-off fallback.

use crate::core::{lock, now_ms, Inner};
use crate::error::SystemError;
use crate::events::SystemEvent;
use crate::state::Phase;
use cirquora_core::EngineState;
use cirquora_lanes::LanePool;
use cirquora_netd::{NetdError, Posture};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) struct Sup {
    cand_since: Option<Instant>,
    down_since: Option<Instant>,
    last_measure: Instant,
    last_verify: Instant,
    pool_start: Option<JoinHandle<cirquora_core::Result<LanePool>>>,
    pool_backoff: Duration,
    pool_next: Instant,
    engine_restart: Option<JoinHandle<()>>,
    engine_backoff: Duration,
    engine_next: Instant,
    unblock_next: Instant,
    resume_next: Instant,
    last_leak: Option<String>,
    last_reconcile: Instant,
    last_wall_ms: i64,
    last_mono: std::time::Instant,
}

impl Sup {
    fn new(min: Duration, wall_ms: i64) -> Self {
        let now = Instant::now();
        Self {
            cand_since: None,
            down_since: None,
            last_measure: now,
            last_verify: now,
            pool_start: None,
            pool_backoff: min,
            pool_next: now,
            engine_restart: None,
            engine_backoff: min,
            engine_next: now,
            unblock_next: now,
            resume_next: now,
            last_leak: None,
            last_reconcile: now,
            last_wall_ms: wall_ms,
            last_mono: std::time::Instant::now(),
        }
    }
}

impl Drop for Sup {
    fn drop(&mut self) {
        if let Some(h) = self.pool_start.take() {
            h.abort();
        }
        if let Some(h) = self.engine_restart.take() {
            h.abort();
        }
    }
}

impl Inner {
    pub(crate) async fn supervise(self: Arc<Self>, cancel: CancellationToken) {
        let mut s = Sup::new(self.cfg.timing.restart_min, self.clock.now_ms());
        let mut engine_rx = self.tor.state();
        let mut engine_open = true;
        let mut tick = tokio::time::interval(self.cfg.timing.tick);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = tick.tick() => {}
                r = engine_rx.changed(), if engine_open => { if r.is_err() { engine_open = false; } }
                _ = self.wake.notified() => {}
            }
            self.tick(&mut s).await;
        }
    }

    pub(crate) async fn probe_loop(self: Arc<Self>, cancel: CancellationToken) {
        let t = self.cfg.timing.clone();
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(t.probe_interval) => {}
                _ = self.probe_now.notified() => {}
            }
            // No probing (and no failure counting) while the engine is not Ready: bootstrap is not a failure.
            if !matches!(*self.tor.state().borrow(), EngineState::Ready) {
                *lock(&self.probe) = Default::default();
                continue;
            }
            let ok = matches!(
                tokio::time::timeout(t.probe_timeout, self.prober.probe()).await,
                Ok(Ok(()))
            );
            let mut p = lock(&self.probe);
            if ok {
                p.fails = 0;
                p.last_ok = Some(Instant::now());
            } else {
                p.fails = p.fails.saturating_add(1);
            }
        }
    }

    async fn tick(self: &Arc<Self>, s: &mut Sup) {
        let now = Instant::now();
        {
            let mut rt = self.rt();
            if rt.phase != Phase::Active {
                return;
            }
            if rt.retry_requested {
                rt.retry_requested = false;
                s.pool_next = now;
                s.engine_next = now;
                s.unblock_next = now;
                s.resume_next = now;
            }
        }
        self.detect_wake(s);
        self.drive_pool(s).await;

        let (protection_on, plane_up, open, ever_open) = {
            let rt = self.rt();
            (rt.protection_on, rt.plane_up, rt.tunnel_open, rt.ever_open)
        };
        let alive = self.slot.get().map_or(0, |p| p.status().lanes_alive);
        let eng = self.tor.state().borrow().clone();
        let engine_ready = matches!(eng, EngineState::Ready);
        let engine_down = matches!(eng, EngineState::Failed { .. } | EngineState::Stopped);
        let probe = lock(&self.probe).clone();
        let probe_bad = probe.fails >= self.cfg.timing.probe_fail_threshold;
        // Protection on and the engine's relay list is not known to be complete (and nobody accepted that): the
        // tunnel is not permitted on a list that may miss an address the engine dials.
        let relay_blocked = engine_ready && self.relay_list_blocks_tunnel();
        let candidate = engine_ready && alive >= 1 && !probe_bad && !relay_blocked;
        if candidate {
            if s.cand_since.is_none() {
                s.cand_since = Some(now);
                self.probe_now.notify_one();
            }
        } else {
            s.cand_since = None;
        }
        if engine_ready {
            s.engine_backoff = self.cfg.timing.restart_min;
        }
        if engine_down {
            self.maybe_restart_engine(s);
        }

        // Fast path: close the flow gate before anything else (no lock, no I/O).
        if open && !candidate {
            self.gate.close();
        }

        if open && !candidate {
            let reason = if engine_down {
                "the Tor engine is down".to_string()
            } else if !engine_ready {
                "the Tor engine is not ready".to_string()
            } else if alive == 0 {
                "no live Tor lane".to_string()
            } else if relay_blocked {
                "the engine's relay list is not complete (relay_list_incomplete)".to_string()
            } else {
                "the Tor liveness probe keeps failing".to_string()
            };
            self.go_blocked(&reason).await;
        } else if !open && plane_up && candidate {
            let stable = !ever_open
                || s.cand_since.is_some_and(|c| {
                    now.duration_since(c) >= self.cfg.timing.recovery_stable
                        && probe.last_ok.is_some_and(|ok| {
                            s.cand_since.is_some_and(|c| ok >= c)
                                && ok.elapsed() <= self.cfg.timing.probe_fresh
                        })
                });
            if stable && now >= s.unblock_next && !self.go_open().await {
                s.unblock_next = Instant::now() + self.cfg.timing.restart_min;
            }
        } else if !plane_up && !protection_on && candidate {
            let stable = s.cand_since.is_some_and(|c| {
                now.duration_since(c) >= self.cfg.timing.recovery_stable
                    && probe.last_ok.is_some_and(|ok| ok >= c)
            });
            if stable && now >= s.resume_next && !self.resume_plane().await {
                s.resume_next = Instant::now() + self.cfg.timing.restart_min * 4;
            }
        }

        // Protection off and Tor down for long enough -> give the machine its direct network back.
        if !protection_on && plane_up && !open && !candidate {
            let since = *s.down_since.get_or_insert(now);
            if now.duration_since(since) >= self.cfg.timing.off_fallback_grace {
                self.pause_plane().await;
                s.down_since = None;
            }
        } else {
            s.down_since = None;
        }

        self.measure(s).await;
        self.drift_check(s).await;
        self.republish();
    }

    // ---- lane pool and engine lifecycle ---------------------------------------------------

    async fn drive_pool(self: &Arc<Self>, s: &mut Sup) {
        if s.pool_start.as_ref().is_some_and(|h| h.is_finished()) {
            let h = s.pool_start.take().expect("checked");
            match h.await {
                Ok(Ok(pool)) => {
                    // The session may have been cancelled while the pool was starting.
                    if lock(&self.session).cancel.is_some() {
                        self.slot.set(Some(Arc::new(pool)));
                        self.rt().pool_failed = false;
                        s.pool_backoff = self.cfg.timing.restart_min;
                    } else {
                        pool.shutdown().await;
                    }
                }
                Ok(Err(e)) => self.pool_start_failed(s, SystemError::from(e)),
                Err(e) => {
                    self.pool_start_failed(s, SystemError::Lanes(format!("pool start task: {e}")))
                }
            }
        }
        if self.slot.get().is_none() && s.pool_start.is_none() && Instant::now() >= s.pool_next {
            let settings = self.rt().active.clone();
            if let Some(settings) = settings {
                let tor = self.tor.clone();
                let tuning = self.cfg.lanes.clone();
                s.pool_start = Some(tokio::spawn(async move {
                    LanePool::start(tor, &settings, tuning).await
                }));
            }
        }
    }

    fn pool_start_failed(&self, s: &mut Sup, e: SystemError) {
        self.rt().pool_failed = true;
        self.record_error(&e);
        s.pool_next = Instant::now() + s.pool_backoff;
        s.pool_backoff = (s.pool_backoff * 2).min(self.cfg.timing.restart_max);
    }

    fn maybe_restart_engine(&self, s: &mut Sup) {
        if s.engine_restart.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        if Instant::now() < s.engine_next {
            return;
        }
        let tor = self.tor.clone();
        s.engine_restart = Some(tokio::spawn(async move {
            let _ = tor.start().await;
        }));
        s.engine_next = Instant::now() + s.engine_backoff;
        s.engine_backoff = (s.engine_backoff * 2).min(self.cfg.timing.restart_max);
    }

    // ---- block / open ---------------------------------------------------------------------

    /// Tor became unusable while the tunnel was permitted: stop permitting it NOW (no hysteresis on this edge).
    async fn go_blocked(&self, reason: &str) {
        self.gate.close();
        let _n = self.net.lock().await;
        let (protection_on, plane_up) = {
            let rt = self.rt();
            if rt.phase != Phase::Active || !rt.tunnel_open {
                return;
            }
            (rt.protection_on, rt.plane_up)
        };
        let mut network_blocked = false;
        if protection_on && plane_up {
            let r = self
                .with_timeout(
                    self.cfg.timing.block_timeout,
                    "block",
                    self.netd.tor_unusable(),
                )
                .await;
            match r {
                Ok(_) => {
                    self.rt().posture = Some(Posture::Blocking);
                    network_blocked = true;
                }
                // Not armed any more (rules vanished): the measurement/reconcile path repairs it; the gate
                // is closed either way.
                Err(NetdError::Order(_)) => {}
                Err(e) => {
                    // The helper could not block. Rules persist and the gate is closed, so the stack
                    // carries nothing; the reconcile step retries `block`.
                    self.record_error(&SystemError::from_netd("block", &e, None));
                }
            }
        }
        let since = now_ms();
        {
            let mut rt = self.rt();
            rt.tunnel_open = false;
            rt.ever_open = true;
            rt.blocked_since_ms = since;
        }
        self.emit(SystemEvent::Blocked {
            since_ms: since,
            reason: reason.to_string(),
            network_blocked,
        });
    }

    /// Permit the tunnel again (after the helper confirmed and measured `Armed`). Returns false when it failed.
    async fn go_open(&self) -> bool {
        let _n = self.net.lock().await;
        let protection_on = {
            let rt = self.rt();
            if rt.phase != Phase::Active || rt.tunnel_open || !rt.plane_up {
                return true;
            }
            rt.protection_on
        };
        if protection_on {
            let r =
                tokio::time::timeout(self.cfg.timing.netd_op_timeout, self.netd.tor_usable()).await;
            match r {
                Ok(Ok(_)) => self.rt().posture = Some(Posture::Armed),
                Ok(Err(fe)) => {
                    self.rt().posture = fe.posture;
                    self.record_error(&SystemError::from_flow(&fe));
                    return false;
                }
                Err(_) => {
                    self.record_error(&SystemError::HelperMissing(
                        "cirquora-netd did not answer unblock in time".into(),
                    ));
                    return false;
                }
            }
        }
        // Only after the helper measured the tunnel permitted (or protection is off): carry flows.
        self.gate.open();
        {
            let mut rt = self.rt();
            rt.tunnel_open = true;
            rt.ever_open = true;
            rt.retrying_until = None;
            rt.measure_failures = 0;
        }
        self.emit(SystemEvent::Unblocked);
        true
    }

    // ---- protection-off fallback -------------------------------------------------

    /// Protection is off and Tor is down: remove TUN/routes/DNS so the machine's direct network works.
    async fn pause_plane(&self) {
        let _n = self.net.lock().await;
        {
            let rt = self.rt();
            if rt.phase != Phase::Active || rt.protection_on || !rt.plane_up || rt.tunnel_open {
                return;
            }
        }
        self.gate.close();
        self.stop_stack().await;
        let r = self
            .with_timeout(
                self.cfg.timing.netd_op_timeout,
                "teardown",
                self.netd.teardown(),
            )
            .await;
        match r {
            Ok(_) => {
                self.rt().plane_up = false;
                self.emit(SystemEvent::TunnelPaused);
            }
            Err(e) => self.record_error(&SystemError::from_netd("teardown", &e, None)),
        }
    }

    /// Tor is back and protection is still off: rebuild the tunnel. Returns false when it failed.
    async fn resume_plane(self: &Arc<Self>) -> bool {
        let _n = self.net.lock().await;
        let (plan, settings) = {
            let rt = self.rt();
            if rt.phase != Phase::Active || rt.protection_on || rt.plane_up {
                return true;
            }
            match (rt.plan.clone(), rt.active.clone()) {
                (Some(p), Some(s)) => (p, s),
                _ => return false,
            }
        };
        let mut plan = plan;
        plan.ip_protection = false;
        let c = tokio::time::timeout(
            self.cfg.timing.netd_op_timeout * 3,
            self.netd.connect(&plan),
        )
        .await;
        match c {
            Ok(Ok(_)) => {}
            Ok(Err(fe)) => {
                self.record_error(&SystemError::from_flow(&fe));
                return false;
            }
            Err(_) => {
                self.record_error(&SystemError::HelperMissing(
                    "resuming the tunnel timed out".into(),
                ));
                return false;
            }
        }
        let dev = match self.tun.acquire(&plan).await {
            Ok(d) => d,
            Err(e) => {
                self.record_error(&e);
                let _ = self.netd.teardown().await;
                return false;
            }
        };
        if let Err(e) = self.spawn_stack(dev, &settings) {
            self.record_error(&e);
            let _ = self.netd.teardown().await;
            return false;
        }
        self.gate.open();
        {
            let mut rt = self.rt();
            rt.plane_up = true;
            rt.tunnel_open = true;
            rt.ever_open = true;
            rt.posture = Some(Posture::Disarmed);
            rt.retrying_until = None;
        }
        self.emit(SystemEvent::TunnelResumed);
        self.emit(SystemEvent::Unblocked);
        self.relay_resync();
        true
    }

    // ---- sleep / wake, drift ----------------------------------------------------------------

    /// A wall clock that ran ahead of the monotonic one means the machine slept: everything measured before is
    /// stale (V11). Re-verify now, drop stale circuits, re-probe, push the relay list again.
    fn detect_wake(&self, s: &mut Sup) {
        let wall = self.clock.now_ms();
        let mono = s.last_mono.elapsed();
        let wall_delta = wall.saturating_sub(s.last_wall_ms);
        s.last_wall_ms = wall;
        s.last_mono = std::time::Instant::now();
        if !crate::config::wake_detected(wall_delta, mono, self.cfg.timing.wake_jump) {
            return;
        }
        let slept_ms = wall_delta - mono.as_millis() as i64;
        self.emit(SystemEvent::WakeDetected { slept_ms });
        if let Some(p) = self.slot.get() {
            let _ = p.refresh(&[]);
        }
        self.probe_now.notify_one();
        self.relay_resync();
        self.rt().reconcile_req = Some("wake from sleep".into());
    }

    /// Ask the helper to re-measure and repair routes/DNS/TUN/kill switch (periodically, after a wake, after a
    /// network change). The helper repairs on the safe side first (re-arm in `Blocking`, never `Armed`); here the
    /// result is measured again, the tunnel permit is withdrawn when the posture says so, a re-created TUN gets a
    /// new device, and the drift is reported as an event (`DriftDetected`) next to the measured protection state.
    async fn drift_check(self: &Arc<Self>, s: &mut Sup) {
        let t = &self.cfg.timing;
        let now = Instant::now();
        let req = self.rt().reconcile_req.take();
        if req.is_none() && now.duration_since(s.last_reconcile) < t.reconcile_interval {
            return;
        }
        let (protection_on, plane_up) = {
            let mut rt = self.rt();
            if rt.phase != Phase::Active || rt.helper_unreachable {
                if req.is_some() {
                    rt.reconcile_req = req; // not servable right now: keep it
                }
                return;
            }
            (rt.protection_on, rt.plane_up)
        };
        if !protection_on && !plane_up {
            return;
        }
        s.last_reconcile = now;
        let reason = req.unwrap_or_else(|| "periodic check".into());
        let _n = self.net.lock().await;
        {
            let rt = self.rt();
            if rt.phase != Phase::Active {
                return;
            }
        }
        self.reconcile_locked(&reason).await;
        self.republish();
    }

    /// One helper `reconcile` and everything that follows from its report. The caller holds the `net` lock.
    /// Returns false when the helper could not be asked.
    async fn reconcile_locked(&self, reason: &str) -> bool {
        let t = &self.cfg.timing;
        let protection_on = self.rt().protection_on;
        let r = self
            .with_timeout(t.netd_op_timeout, "reconcile", self.netd.reconcile())
            .await;
        let rep = match r {
            Ok(rep) => rep,
            Err(e) => {
                self.record_error(&SystemError::from_netd("reconcile", &e, None));
                return false;
            }
        };
        let drifted = rep.rearmed || rep.reprepared || rep.tun_recreated || !rep.errors.is_empty();
        if let Some(p) = rep.posture {
            self.rt().posture = Some(p);
        }
        if !drifted {
            return true;
        }
        // The helper may have changed the kill switch: measure again before deciding anything.
        if let Ok(st) = self
            .with_timeout(t.netd_op_timeout, "status", self.netd.status())
            .await
        {
            if st.measured {
                self.rt().posture = Some(st.posture);
            }
        }
        if rep.rearmed || rep.tun_recreated {
            // Re-armed rules never carry the tunnel permit: close our side, recovery re-opens it (hysteresis).
            self.gate.close();
            let was_open = {
                let mut rt = self.rt();
                let o = rt.tunnel_open;
                rt.tunnel_open = false;
                rt.ever_open = true;
                if o {
                    rt.blocked_since_ms = now_ms();
                }
                o
            };
            if was_open && protection_on {
                let _ = self
                    .with_timeout(t.block_timeout, "block", self.netd.block())
                    .await;
            }
        }
        if rep.tun_recreated {
            self.gate.close();
            self.stop_stack().await;
            let (plan, settings) = {
                let rt = self.rt();
                (rt.plan.clone(), rt.active.clone())
            };
            if let (Some(plan), Some(settings)) = (plan, settings) {
                match self.tun.acquire(&plan).await {
                    Ok(dev) => {
                        if let Err(e) = self.spawn_stack(dev, &settings) {
                            self.record_error(&e);
                        }
                    }
                    Err(e) => self.record_error(&e),
                }
            }
        }
        if !rep.errors.is_empty() {
            self.rt().last_error = Some(crate::core::ErrInfo {
                code: "drift_unrepaired".into(),
                message: rep.errors.join("; "),
            });
        }
        self.emit(SystemEvent::DriftDetected {
            reason: reason.to_string(),
            rearmed: rep.rearmed,
            reprepared: rep.reprepared,
            tun_recreated: rep.tun_recreated,
            errors: rep.errors,
        });
        self.relay_resync();
        true
    }

    // ---- measurement, reconcile, verification ------------------------------------------------

    async fn measure(&self, s: &mut Sup) {
        let t = &self.cfg.timing;
        let now = Instant::now();
        if now.duration_since(s.last_measure) < t.measure_interval {
            return;
        }
        s.last_measure = now;
        let (protection_on, plane_up) = {
            let rt = self.rt();
            if rt.phase != Phase::Active {
                return;
            }
            (rt.protection_on, rt.plane_up)
        };
        if !protection_on && !plane_up {
            return;
        }
        let _n = self.net.lock().await;
        // Re-check under the helper lock: a command may have changed the session.
        {
            let rt = self.rt();
            if rt.phase != Phase::Active {
                return;
            }
        }
        let st = self
            .with_timeout(t.netd_op_timeout, "status", self.netd.status())
            .await;
        match st {
            Ok(st) if st.measured => {
                {
                    let mut rt = self.rt();
                    rt.measure_failures = 0;
                    if rt.helper_unreachable {
                        rt.helper_unreachable = false;
                        rt.fail_reason = None;
                    }
                    rt.posture = Some(st.posture);
                }
                if plane_up && !st.tun_up {
                    // Someone removed the TUN: let the helper re-create it (safe side first) and hand the stack a
                    // new device; only when that fails is the session lost (rules stay either way).
                    let fixed = self.reconcile_locked("the TUN interface disappeared").await
                        && matches!(
                            self.with_timeout(t.netd_op_timeout, "status", self.netd.status())
                                .await,
                            Ok(ref s2) if s2.measured && s2.tun_up
                        );
                    if !fixed {
                        self.fail_session("tunnel_lost: the TUN interface disappeared")
                            .await;
                        return;
                    }
                }
            }
            Ok(_) => self.measure_failed("the helper reports unmeasured state (dry-run?)"),
            Err(e) => self.measure_failed(&e.to_string()),
        }
        if self.rt().helper_unreachable {
            return;
        }
        if protection_on {
            self.reconcile().await;
        }
        if now.duration_since(s.last_verify) >= t.verify_interval {
            s.last_verify = now;
            self.deep_verify(s, protection_on).await;
        }
    }

    fn measure_failed(&self, why: &str) {
        let mut send = false;
        {
            let mut rt = self.rt();
            rt.measure_failures = rt.measure_failures.saturating_add(1);
            if rt.measure_failures >= self.cfg.timing.measure_fail_threshold
                && !rt.helper_unreachable
            {
                rt.helper_unreachable = true;
                rt.fail_reason = Some(format!("helper_missing: {why}"));
                send = true;
            }
        }
        if send {
            self.record_error(&SystemError::HelperMissing(format!(
                "the helper stopped answering measurements: {why}"
            )));
        }
    }

    /// The measured posture must match what the controller believes. Deviations fail closed.
    async fn reconcile(&self) {
        let (posture, open, plan) = {
            let rt = self.rt();
            (rt.posture, rt.tunnel_open, rt.plan.clone())
        };
        let Some(posture) = posture else { return };
        match (posture, open) {
            (Posture::Armed, true) | (Posture::Blocking, false) => {}
            (Posture::Disarmed, _) => {
                // The rules vanished (flush by other software, partial restore). Re-arm without a window:
                // `set_protection(true)` arms with the tunnel permit only if it is carrying traffic.
                let Some(plan) = plan else { return };
                let r = tokio::time::timeout(
                    self.cfg.timing.netd_op_timeout,
                    self.netd
                        .set_protection(true, &plan.protection_plan(open), open),
                )
                .await;
                match r {
                    Ok(Ok(_)) => {
                        self.rt().posture = Some(if open {
                            Posture::Armed
                        } else {
                            Posture::Blocking
                        });
                        self.emit(SystemEvent::ProtectionRepaired {
                            detail: "kill-switch rules were missing and have been re-installed"
                                .into(),
                        });
                        self.relay_resync();
                    }
                    Ok(Err(fe)) => {
                        self.gate.close();
                        self.rt().tunnel_open = false;
                        self.rt().posture = fe.posture;
                        self.record_error(&SystemError::from_flow(&fe));
                    }
                    Err(_) => {
                        self.gate.close();
                        self.rt().tunnel_open = false;
                        self.record_error(&SystemError::HelperMissing(
                            "re-arming timed out".into(),
                        ));
                    }
                }
            }
            (Posture::Armed, false) => {
                // A previous `block` did not take (or the helper was unreachable then): retry.
                self.gate.close();
                let r = self
                    .with_timeout(self.cfg.timing.block_timeout, "block", self.netd.block())
                    .await;
                if r.is_ok() {
                    self.rt().posture = Some(Posture::Blocking);
                    self.emit(SystemEvent::ProtectionRepaired {
                        detail: "the tunnel was still permitted while Tor is down: blocked".into(),
                    });
                }
            }
            (Posture::Blocking, true) => {
                // The tunnel permit is gone although we believed it open: close our side and re-run recovery.
                self.gate.close();
                self.rt().tunnel_open = false;
                self.emit(SystemEvent::ProtectionRepaired {
                    detail: "the helper no longer permits the tunnel".into(),
                });
            }
        }
    }

    async fn deep_verify(&self, s: &mut Sup, protection_on: bool) {
        let r = self
            .with_timeout(
                self.cfg.timing.netd_op_timeout,
                "verify",
                self.netd.verify(),
            )
            .await;
        let Ok(rep) = r else { return };
        if !rep.measured {
            return;
        }
        if let Some(n) = rep.blocked_udp_packets {
            self.rt().netd_udp = n;
        }
        if protection_on && !rep.leaks.is_empty() {
            let detail = rep
                .leaks
                .iter()
                .map(|l| format!("{:?}: {}", l.kind, l.detail))
                .collect::<Vec<_>>()
                .join("; ");
            if s.last_leak.as_deref() != Some(&detail) {
                s.last_leak = Some(detail.clone());
                self.emit(SystemEvent::LeakFinding { detail });
            }
            // Fail closed: stop carrying and stop permitting the tunnel; the user decides (restore/disconnect).
            self.gate.close();
            let was_open = {
                let mut rt = self.rt();
                let o = rt.tunnel_open;
                rt.tunnel_open = false;
                rt.ever_open = true;
                if o {
                    rt.blocked_since_ms = now_ms();
                }
                o
            };
            if was_open {
                let _ = self
                    .with_timeout(self.cfg.timing.block_timeout, "block", self.netd.block())
                    .await;
                self.rt().posture = Some(Posture::Blocking);
            }
            self.rt().last_error = Some(crate::core::ErrInfo {
                code: "leak_finding".into(),
                message: "verification found a leak finding; the network stays blocked".into(),
            });
        } else {
            s.last_leak = None;
        }
    }

    /// The session cannot continue (e.g. the TUN vanished). Rules stay (fail closed); the user is told.
    async fn fail_session(&self, reason: &str) {
        self.gate.close();
        let was_open = {
            let mut rt = self.rt();
            let o = rt.tunnel_open;
            rt.tunnel_open = false;
            rt.ever_open = true;
            rt.blocked_since_ms = now_ms();
            rt.phase = Phase::Failed;
            rt.fail_reason = Some(reason.to_string());
            o
        };
        if was_open || self.rt().protection_on {
            let r = self
                .with_timeout(self.cfg.timing.block_timeout, "block", self.netd.block())
                .await;
            if r.is_ok() {
                self.rt().posture = Some(Posture::Blocking);
            }
        }
        self.emit(SystemEvent::Error {
            code: "tunnel_lost".into(),
            message: reason.to_string(),
        });
        self.republish();
    }
}
