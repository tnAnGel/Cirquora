//! Exit-IP rotation and best-effort exit uniqueness.
//!
//! Tor does not guarantee that two endpoints leave through different exits (exits are chosen
//! bandwidth-weighted, so collisions follow the birthday paradox as the pool grows). Cirquora
//! therefore enforces uniqueness itself, from *measured* exit IPs only:
//!
//! 1. every successful exit probe is recorded in the [`ExitPool`];
//! 2. if a `unique_exit` endpoint must yield (another serving endpoint has the same exit IP),
//!    only *its* isolation key is rotated and the exit is probed again, up to
//!    `RotationTuning::max_attempts` times (small jittered delay, global concurrency bound);
//! 3. if that does not converge the endpoint is held `Degraded` with an explicit `last_error`;
//!    uniqueness is never silently assumed.

use crate::endpoint::{lock, Endpoint};
use crate::manager::{Inner, Manager};
use cirquora_core::{ExitInfo, HealthState, LogLevel, ProxyId, Result, RotationPolicy};
use cirquora_engine::{IsolationKey, StreamOptions};
use cirquora_ipc::RotateResultDto;
use std::net::IpAddr;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::OwnedMutexGuard;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Reason shown when uniqueness could not be reached.
pub const NO_UNIQUE_EXIT: &str =
    "could not obtain a unique exit IP (pool larger than available exits for policy?)";

/// Tuning of rotation / uniqueness convergence.
#[derive(Clone, Debug)]
pub struct RotationTuning {
    /// Circuit rotations (each followed by an exit probe) per convergence run.
    pub max_attempts: u32,
    /// Jittered pause before every retry (`min..=max`).
    pub delay_min: Duration,
    pub delay_max: Duration,
    /// Global bound on concurrent rotate+probe operations.
    pub max_parallel: usize,
    /// Deadline of one exit probe.
    pub probe_timeout: Duration,
    /// How long `rotate_ip(wait = true)` waits before reporting `pending` results.
    pub wait_deadline: Duration,
    /// After an exhausted run, do not start another one for this long.
    pub retry_cooldown: Duration,
    /// Auto-rotation scheduler period.
    pub tick: Duration,
    /// TESTS ONLY: divides configured auto-rotation intervals (the 30 s minimum is enforced by
    /// validation, which tests would otherwise have to wait for).
    pub interval_divisor: u32,
}

impl Default for RotationTuning {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            delay_min: Duration::from_millis(250),
            delay_max: Duration::from_millis(1_000),
            max_parallel: 4,
            probe_timeout: Duration::from_secs(60),
            wait_deadline: Duration::from_secs(50),
            retry_cooldown: Duration::from_secs(300),
            tick: Duration::from_secs(1),
            interval_divisor: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ConvergeReq {
    /// Rotate at least once, even when nothing is wrong (user / timer request).
    pub force: bool,
    /// The new exit must differ from this IP ("new IP" really means a new IP).
    pub avoid: Option<IpAddr>,
    /// Probe before judging (after a global circuit reset the pool knowledge is stale).
    pub probe_first: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ConvergeOutcome {
    pub attempts: u32,
    pub error: Option<String>,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn jitter(min: Duration, max: Duration) -> Duration {
    if max <= min {
        return min;
    }
    use rand::Rng;
    rand::thread_rng().gen_range(min..=max)
}

fn masked_cc(exit: &ExitInfo) -> String {
    exit.country
        .as_ref()
        .map(|c| format!(" ({c})"))
        .unwrap_or_default()
}

impl Inner {
    fn movable(&self, id: &ProxyId) -> bool {
        match self.proxy_cfg(id) {
            Ok(cfg) => {
                let e = self.effective(&cfg);
                e.unique_exit && !e.rotation.as_ref().is_some_and(|r| r.sticky)
            }
            Err(_) => false,
        }
    }

    /// Publish the measured `exit_unique` flag of the endpoints whose exit IP group changed
    /// (indexed: cost follows the change, not the pool size).
    ///
    /// The registry is written while the pool lock is held. Applying a snapshot after releasing
    /// the lock could overwrite a concurrent `exit_gone` (`None`) with a stale `Some(..)`
    /// (docs/uniqueness.md section 6). `set_exit_unique` only takes the registry's own lock and
    /// the registry never calls back into the pool, so there is no lock-order inversion.
    pub(crate) fn publish_unique(&self) {
        let mut pool = lock(&self.pool);
        for (id, unique) in pool.take_dirty_uniqueness() {
            self.registry.set_exit_unique(&id, Some(unique));
        }
    }

    /// Like [`Inner::publish_unique`] for every registered endpoint (resync after policy changes).
    pub(crate) fn publish_unique_all(&self) {
        let mut pool = lock(&self.pool);
        let _ = pool.take_dirty_uniqueness();
        for (id, unique) in pool.uniqueness() {
            self.registry.set_exit_unique(&id, Some(unique));
        }
    }

    /// Endpoint stopped / left the pool: forget its exit and let others become unique.
    pub(crate) fn exit_gone(&self, ep: &Endpoint) {
        let had = {
            // remove + clear under one lock hold: ordered against `publish_unique`.
            let mut pool = lock(&self.pool);
            let had = pool.remove(&ep.id);
            self.registry.set_exit_unique(&ep.id, None);
            had
        };
        *lock(&ep.next_auto) = None;
        *lock(&ep.last_exhausted) = None;
        if let Ok(g) = ep.sup.try_lock() {
            if let Some(h) = g.as_ref() {
                h.set_advisory(None);
            }
        }
        if had {
            self.publish_unique();
        }
    }

    /// Record a measured exit of a serving endpoint. Returns `false` if it was not recorded.
    pub(crate) fn record_exit(
        &self,
        ep: &Endpoint,
        exit: &ExitInfo,
        latency_ms: Option<u32>,
    ) -> bool {
        let Some(ip) = exit.ip else { return false };
        if !ep.state().is_serving() {
            return false;
        }
        let movable = self.movable(&ep.id);
        let obs = lock(&self.pool).observe(&ep.id, ip, movable);
        use crate::pool::Observed::*;
        // Statistics: bytes moved so far belong to the previous exit, so hand them over before the
        // recorder's attribution moves; then record the measured exit (and the identity change).
        if let Changed { from } = obs {
            ep.flush_stats(self);
            self.feed
                .identity_changed(ep.id.as_str(), Some(from), Some(ip));
        }
        self.feed.exit_observed(
            ep.id.as_str(),
            ip,
            exit.country.as_ref().map(|c| c.as_str()),
            exit.asn,
            exit.asn_org.as_deref(),
            exit.city.as_deref(),
            latency_ms,
        );
        match obs {
            Same => {}
            New | Changed { .. } => {
                self.registry.set_ip_changed_at(&ep.id, Some(now_unix()));
                let msg = match obs {
                    Changed { from } => {
                        format!("exit IP changed {from} -> {ip}{}", masked_cc(exit))
                    }
                    _ => format!("exit IP {ip}{}", masked_cc(exit)),
                };
                self.log(LogLevel::Info, "rotation", Some(&ep.id), msg);
            }
        }
        self.publish_unique();
        true
    }

    fn needs_rotation(&self, id: &ProxyId, avoid: Option<IpAddr>) -> bool {
        let pool = lock(&self.pool);
        let ip = pool.ip_of(id);
        (avoid.is_some() && ip == avoid) || pool.must_yield(id)
    }

    /// Called by the periodic prober after every successful probe.
    pub(crate) fn on_probe_exit(
        self: &Arc<Self>,
        ep: &Arc<Endpoint>,
        exit: &ExitInfo,
        latency_ms: Option<u32>,
    ) {
        if self.record_exit(ep, exit, latency_ms) {
            self.maybe_converge(ep);
        }
    }

    /// Start a background convergence if `ep` must yield (single flight, cooldown after failure).
    pub(crate) fn maybe_converge(self: &Arc<Self>, ep: &Arc<Endpoint>) {
        let must = lock(&self.pool).must_yield(&ep.id);
        if !must {
            self.clear_advisory(ep);
            return;
        }
        if let Some(at) = *lock(&ep.last_exhausted) {
            if at.elapsed() < self.cfg.rotation.retry_cooldown {
                return;
            }
        }
        self.spawn_converge(ep, ConvergeReq::default());
    }

    fn clear_advisory(&self, ep: &Endpoint) {
        *lock(&ep.last_exhausted) = None;
        if let Ok(g) = ep.sup.try_lock() {
            if let Some(h) = g.as_ref() {
                if h.advisory().as_deref() == Some(NO_UNIQUE_EXIT) {
                    h.set_advisory(None);
                }
            }
        }
    }

    fn spawn_converge(
        self: &Arc<Self>,
        ep: &Arc<Endpoint>,
        req: ConvergeReq,
    ) -> Option<JoinHandle<ConvergeOutcome>> {
        let guard = ep.rot.clone().try_lock_owned().ok()?;
        let inner = self.clone();
        let ep = ep.clone();
        Some(tokio::spawn(async move {
            let (out, guard) = inner.converge(&ep, req, guard).await;
            drop(guard);
            if out.attempts > 0 {
                let (level, what) = match &out.error {
                    None => (LogLevel::Info, "unique exit IP found"),
                    Some(_) => (LogLevel::Warn, "no unique exit IP"),
                };
                inner.log(
                    level,
                    "rotation",
                    Some(&ep.id),
                    format!("{what} after {} attempt(s)", out.attempts),
                );
            }
            out
        }))
    }

    /// The convergence loop. `guard` (the endpoint's rotation lock) is held for the whole run
    /// and handed back so callers can keep it while they read the result.
    pub(crate) async fn converge(
        self: &Arc<Self>,
        ep: &Arc<Endpoint>,
        req: ConvergeReq,
        guard: OwnedMutexGuard<()>,
    ) -> (ConvergeOutcome, OwnedMutexGuard<()>) {
        let tune = self.cfg.rotation.clone();
        let key = IsolationKey(ep.id.to_string());
        let mut out = ConvergeOutcome::default();
        let cancel = self.cancel.clone();

        if req.probe_first {
            if let Err(e) = self.probe_now(ep, &key).await {
                out.error = Some(e);
                return (out, guard);
            }
        }
        let mut force = req.force;
        loop {
            if self.check_alive().is_err() || cancel.is_cancelled() {
                out.error = Some("shutting down".into());
                return (out, guard);
            }
            if !ep.state().is_serving() {
                out.error = Some("endpoint is not running".into());
                return (out, guard);
            }
            if !force && !self.needs_rotation(&ep.id, req.avoid) {
                break;
            }
            if out.attempts >= tune.max_attempts {
                break;
            }
            out.attempts += 1;
            if out.attempts > 1 {
                let d = jitter(tune.delay_min, tune.delay_max);
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    _ = tokio::time::sleep(d) => {}
                }
            }
            let permit = tokio::select! {
                _ = cancel.cancelled() => None,
                p = self.rotate_sem.clone().acquire_owned() => p.ok(),
            };
            let Some(permit) = permit else {
                out.error = Some("shutting down".into());
                return (out, guard);
            };
            let step = self.rotate_and_probe(ep, &key).await;
            drop(permit);
            if let Err(e) = step {
                out.error = Some(e);
                // Engine gone => further attempts are pointless.
                if *self.engine.state().borrow() != cirquora_core::EngineState::Ready {
                    return (out, guard);
                }
            } else {
                out.error = None;
            }
            force = false;
        }

        // Judge the result from the measured pool state.
        let still_dup = lock(&self.pool).must_yield(&ep.id);
        let still_same = req.avoid.is_some() && lock(&self.pool).ip_of(&ep.id) == req.avoid;
        if still_dup {
            self.feed.duplicate_unresolved();
            *lock(&ep.last_exhausted) = Some(Instant::now());
            if let Ok(g) = ep.sup.try_lock() {
                if let Some(h) = g.as_ref() {
                    h.set_advisory(Some(NO_UNIQUE_EXIT.into()));
                }
            }
            self.log(
                LogLevel::Warn,
                "rotation",
                Some(&ep.id),
                format!(
                    "{NO_UNIQUE_EXIT}; gave up after {} attempt(s)",
                    out.attempts
                ),
            );
            out.error = Some(NO_UNIQUE_EXIT.into());
        } else {
            self.clear_advisory(ep);
            if still_same {
                out.error = Some(format!(
                    "exit IP did not change after {} attempt(s)",
                    out.attempts
                ));
            } else if lock(&self.pool).ip_of(&ep.id).is_some() {
                out.error = None;
            }
        }
        self.publish_unique();
        (out, guard)
    }

    /// Probe the endpoint's exit now (isolation key = the one its traffic uses).
    async fn probe_now(
        &self,
        ep: &Endpoint,
        key: &IsolationKey,
    ) -> std::result::Result<(), String> {
        let opts = StreamOptions {
            isolation: key.clone(),
            geo: ep.geo_tx.borrow().clone(),
        };
        let t0 = Instant::now();
        let attempt = tokio::time::timeout(
            self.cfg.rotation.probe_timeout,
            self.engine.probe_exit(&opts),
        )
        .await;
        let exit = match attempt {
            Err(_) => {
                self.feed.probe(false, None);
                return Err("exit probe timed out".to_string());
            }
            Ok(Err(e)) => {
                self.feed.probe(false, None);
                return Err(e.to_string());
            }
            Ok(Ok(exit)) => exit,
        };
        let ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
        self.feed.probe(true, Some(ms));
        self.registry
            .set_probe(&ep.id, Some(ms), Some(exit.clone()), Some(now_unix()));
        if exit.ip.is_none() {
            return Err("probe did not report an exit IP".into());
        }
        self.record_exit(ep, &exit, Some(ms));
        Ok(())
    }

    async fn rotate_and_probe(
        &self,
        ep: &Endpoint,
        key: &IsolationKey,
    ) -> std::result::Result<(), String> {
        let before = lock(&self.pool).ip_of(&ep.id);
        self.engine
            .rotate_isolation(key)
            .await
            .map_err(|e| e.to_string())?;
        self.probe_now(ep, key).await?;
        // The identity was rotated. When the exit moved, `record_exit` already counted the change;
        // when Tor handed back the same exit it is still a (measured) identity change.
        let after = lock(&self.pool).ip_of(&ep.id);
        if before.is_some() && before == after {
            self.feed.identity_changed(ep.id.as_str(), before, after);
        }
        Ok(())
    }

    /// Re-evaluate an endpoint after its uniqueness/rotation policy changed.
    pub(crate) fn reeval_policy(self: &Arc<Self>, id: &ProxyId) {
        let Some(ep) = lock(&self.runtime).get(id).cloned() else {
            return;
        };
        let ip = lock(&self.pool).ip_of(id);
        if let Some(ip) = ip {
            let movable = self.movable(id);
            lock(&self.pool).observe(id, ip, movable);
            self.publish_unique_all();
            self.maybe_converge(&ep);
        }
        *lock(&ep.next_auto) = None; // re-plan the auto-rotation timer
    }

    pub(crate) fn reeval_all(self: &Arc<Self>) {
        let ids: Vec<ProxyId> = lock(&self.runtime).keys().cloned().collect();
        for id in ids {
            self.reeval_policy(&id);
        }
    }

    /// One user/timer-requested "new IP" for `ep`, serialized with background convergence.
    pub(crate) async fn rotate_user(
        self: &Arc<Self>,
        ep: Arc<Endpoint>,
        auto: bool,
    ) -> RotateResultDto {
        let id = ep.id.clone();
        let guard = ep.rot.clone().lock_owned().await;
        if !ep.state().is_serving() {
            return RotateResultDto {
                id,
                ok: false,
                old_ip: None,
                new_ip: None,
                attempts: 0,
                unique: None,
                pending: false,
                error: Some("endpoint is not running".into()),
            };
        }
        let old = lock(&self.pool).ip_of(&id);
        let req = ConvergeReq {
            force: true,
            avoid: old,
            probe_first: old.is_none(),
        };
        let (out, _g) = self.converge(&ep, req, guard).await;
        let (new_ip, unique) = {
            let p = lock(&self.pool);
            (p.ip_of(&id), p.is_unique(&id))
        };
        let ok = out.error.is_none() && new_ip.is_some();
        let what = if auto { "auto-rotation" } else { "new IP" };
        let level = if ok { LogLevel::Info } else { LogLevel::Warn };
        let fmt = |ip: Option<IpAddr>| ip.map(|i| i.to_string()).unwrap_or_else(|| "?".into());
        self.log(
            level,
            "rotation",
            Some(&id),
            match &out.error {
                None => format!(
                    "{what}: {} -> {} ({} attempt(s))",
                    fmt(old),
                    fmt(new_ip),
                    out.attempts
                ),
                Some(e) => format!("{what} failed: {e} ({} attempt(s))", out.attempts),
            },
        );
        RotateResultDto {
            id,
            ok,
            old_ip: old,
            new_ip,
            attempts: out.attempts,
            unique,
            pending: false,
            error: out.error,
        }
    }
}

impl Manager {
    /// New identity for specific endpoints only (other endpoints keep their circuits).
    /// Honors `unique_exit`. With `wait`, answers when each endpoint converged (bounded by
    /// `RotationTuning::wait_deadline`; unfinished ones are reported `pending` and continue).
    pub async fn rotate_ip(&self, ids: &[ProxyId], wait: bool) -> Result<Vec<RotateResultDto>> {
        let inner = &self.inner;
        inner.check_alive()?;
        let mut seen = std::collections::HashSet::new();
        let mut eps = Vec::new();
        for id in ids {
            inner.proxy_cfg(id)?;
            if !seen.insert(id.clone()) {
                continue;
            }
            match lock(&inner.runtime).get(id).cloned() {
                Some(ep) => eps.push((id.clone(), Some(ep))),
                None => eps.push((id.clone(), None)),
            }
        }
        let mut handles: Vec<(ProxyId, Option<JoinHandle<RotateResultDto>>)> = Vec::new();
        for (id, ep) in eps {
            let h = ep.map(|ep| {
                let inner = inner.clone();
                tokio::spawn(async move { inner.rotate_user(ep, false).await })
            });
            handles.push((id, h));
        }
        let deadline = Instant::now() + inner.cfg.rotation.wait_deadline;
        let mut out = Vec::with_capacity(handles.len());
        for (id, h) in handles {
            let Some(mut h) = h else {
                out.push(not_running(id));
                continue;
            };
            if !wait {
                out.push(pending(id));
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, &mut h).await {
                Ok(Ok(r)) => out.push(r),
                Ok(Err(_)) => out.push(RotateResultDto {
                    error: Some("rotation task failed".into()),
                    ..pending(id)
                }),
                Err(_) => out.push(pending(id)), // keeps running in the background
            }
        }
        Ok(out)
    }

    /// `rotate_ip` for every serving endpoint.
    pub async fn rotate_ip_all(&self, wait: bool) -> Result<Vec<RotateResultDto>> {
        let ids: Vec<ProxyId> = {
            let rt = lock(&self.inner.runtime);
            let mut v: Vec<ProxyId> = rt
                .values()
                .filter(|e| e.state().is_serving())
                .map(|e| e.id.clone())
                .collect();
            v.sort();
            v
        };
        self.rotate_ip(&ids, wait).await
    }

    /// Global "new identity": the engine drops every circuit, then every serving endpoint is
    /// re-probed and made unique again in the background.
    pub async fn refresh_circuits(&self) -> Result<()> {
        self.inner.engine.refresh_circuits().await?;
        let eps: Vec<Arc<Endpoint>> = lock(&self.inner.runtime)
            .values()
            .filter(|e| e.state().is_serving())
            .cloned()
            .collect();
        for ep in eps {
            self.inner.spawn_converge(
                &ep,
                ConvergeReq {
                    probe_first: true,
                    ..Default::default()
                },
            );
        }
        Ok(())
    }

    /// Distinct exit IPs among serving endpoints / serving endpoints with a known exit.
    pub fn exit_pool_summary(&self) -> (usize, usize) {
        let p = lock(&self.inner.pool);
        (p.distinct(), p.len())
    }
}

fn pending(id: ProxyId) -> RotateResultDto {
    RotateResultDto {
        id,
        ok: false,
        old_ip: None,
        new_ip: None,
        attempts: 0,
        unique: None,
        pending: true,
        error: None,
    }
}

fn not_running(id: ProxyId) -> RotateResultDto {
    RotateResultDto {
        error: Some("endpoint is not running".into()),
        pending: false,
        ..pending(id)
    }
}

/// Interval of the effective auto-rotation policy (sticky or no interval => none).
fn auto_interval(r: &Option<RotationPolicy>) -> Option<u64> {
    r.as_ref()
        .filter(|r| !r.sticky)
        .and_then(|r| r.interval_secs)
}

/// Background scheduler: rotates serving endpoints whose effective policy has an interval.
pub(crate) fn spawn_rotation_scheduler(
    weak: std::sync::Weak<Inner>,
    cancel: CancellationToken,
) -> JoinHandle<()> {
    let tick = weak
        .upgrade()
        .map(|i| i.cfg.rotation.tick)
        .unwrap_or(Duration::from_secs(1));
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(tick.max(Duration::from_millis(10)));
        iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = iv.tick() => {}
            }
            let Some(inner) = weak.upgrade() else { break };
            if inner.shutting_down.load(SeqCst) {
                break;
            }
            let eps: Vec<Arc<Endpoint>> = lock(&inner.runtime).values().cloned().collect();
            let div = inner.cfg.rotation.interval_divisor.max(1) as f64;
            for ep in eps {
                if ep.state() == HealthState::Stopped || !ep.state().is_serving() {
                    *lock(&ep.next_auto) = None;
                    continue;
                }
                let Ok(cfg) = inner.proxy_cfg(&ep.id) else {
                    continue;
                };
                let eff = inner.effective(&cfg);
                let Some(secs) = auto_interval(&eff.rotation) else {
                    *lock(&ep.next_auto) = None;
                    continue;
                };
                let period = Duration::from_secs_f64(secs as f64 / div);
                // +-10 % jitter so a big pool does not rotate in lock-step.
                let planned = || {
                    let j = jitter(Duration::ZERO, period / 5);
                    Instant::now() + period - period / 10 + j
                };
                let due = {
                    let mut g = lock(&ep.next_auto);
                    match *g {
                        Some((at, s)) if s == secs => {
                            if Instant::now() >= at {
                                *g = Some((planned(), secs));
                                true
                            } else {
                                false
                            }
                        }
                        _ => {
                            *g = Some((planned(), secs));
                            false
                        }
                    }
                };
                if due {
                    let inner = inner.clone();
                    tokio::spawn(async move {
                        let _ = inner.rotate_user(ep, true).await;
                    });
                }
            }
        }
    })
}
