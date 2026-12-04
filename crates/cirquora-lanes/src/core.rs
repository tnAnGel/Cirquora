//! Pool core: the per-lane worker (establish, monitor, replace, rotate) and snapshots.

use crate::config::LaneTuning;
use crate::events::LaneEventKind;
use crate::key::lane_key;
use crate::lane::{lock, Hub, LaneShared};
use crate::registry::ExitRegistry;
use crate::snapshot::LanesSnapshot;
use cirquora_core::{ExitInfo, GeoPolicy};
use cirquora_engine::{IsolationKey, StreamOptions, TorEngine};
use cirquora_health::{AdaptiveInterval, CircuitBreaker, Input, Jitter, RandJitter};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) struct Core {
    pub engine: Arc<dyn TorEngine>,
    pub tuning: LaneTuning,
    pub geo: GeoPolicy,
    pub lanes: Vec<Arc<LaneShared>>,
    pub registry: Mutex<ExitRegistry>,
    pub breaker: Mutex<CircuitBreaker>,
    pub start_sem: Semaphore,
    pub probe_sem: Semaphore,
    pub hub: Arc<Hub>,
    pub cancel: CancellationToken,
    pub rotation: Option<Duration>,
}

pub(crate) struct Established {
    pub key: IsolationKey,
    pub exit: ExitInfo,
    pub ip: IpAddr,
    pub latency: Duration,
    pub duplicate: bool,
}

pub(crate) enum EstErr {
    Cancelled,
    Failed(String),
}

enum MonitorExit {
    Cancelled,
    Dead(String),
}

fn jitter_between(j: &mut dyn Jitter, min: Duration, max: Duration) -> Duration {
    if max <= min {
        return min;
    }
    min + (max - min).mul_f64(j.unit())
}

impl Core {
    fn stream_opts(&self, key: &IsolationKey) -> StreamOptions {
        StreamOptions {
            isolation: key.clone(),
            geo: self.geo.clone(),
        }
    }

    /// Sleep `d` unless cancelled; `false` when cancelled.
    async fn sleep(&self, d: Duration) -> bool {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => false,
            _ = tokio::time::sleep(d) => true,
        }
    }

    /// Wait for the global breaker (cool-down after a failure storm).
    async fn gate(&self) -> Result<(), EstErr> {
        loop {
            let now = self.hub.now();
            let wait = {
                let mut b = lock(&self.breaker);
                if b.allow(now) {
                    if b.is_open() {
                        b.start_trial();
                    }
                    None
                } else {
                    Some(b.remaining_cooldown(now))
                }
            };
            match wait {
                None => return Ok(()),
                Some(d) => {
                    if !self.sleep(d.max(Duration::from_millis(10))).await {
                        return Err(EstErr::Cancelled);
                    }
                }
            }
        }
    }

    fn note(&self, ok: bool) {
        let now = self.hub.now();
        let mut b = lock(&self.breaker);
        if ok {
            b.record_success();
        } else {
            b.record_failure(now);
        }
    }

    /// One bounded, measured exit probe through `key`.
    async fn probe(&self, key: &IsolationKey) -> Result<(ExitInfo, Duration), EstErr> {
        let opts = self.stream_opts(key);
        let t = Instant::now();
        let fut = tokio::time::timeout(self.tuning.probe_timeout, self.engine.probe_exit(&opts));
        let r = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(EstErr::Cancelled),
            r = fut => r,
        };
        match r {
            Ok(Ok(info)) => Ok((info, t.elapsed())),
            Ok(Err(e)) => Err(EstErr::Failed(e.to_string())),
            Err(_) => Err(EstErr::Failed("liveness probe timed out".into())),
        }
    }

    /// Establish a new identity for `lane`: parallelism-bounded, breaker-gated, with a bounded
    /// number of extra identities to avoid an exit IP another lane holds (or `avoid`).
    pub async fn establish(
        &self,
        lane: &LaneShared,
        avoid: Option<IpAddr>,
    ) -> Result<Established, EstErr> {
        self.gate().await?;
        let _permit = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(EstErr::Cancelled),
            p = self.start_sem.acquire() => p.map_err(|_| EstErr::Cancelled)?,
        };
        let mut jit = RandJitter::new();
        let max = self.tuning.unique_attempts;
        let idx = lane.id as usize;
        let mut n = 0;
        loop {
            let generation = lane.take_gen();
            let key = lane_key(lane.id, generation);
            if generation > 0 {
                // Fresh engine-level identity too; engines that cannot rotate refuse and the
                // new key alone already isolates the circuits.
                let _ = self.engine.rotate_isolation(&key).await;
            }
            let (exit, latency) = match self.probe(&key).await {
                Ok(v) => v,
                Err(e) => {
                    self.engine.forget_isolation(&key).await;
                    if let EstErr::Failed(_) = e {
                        self.note(false);
                    }
                    return Err(e);
                }
            };
            let Some(ip) = exit.ip else {
                self.engine.forget_isolation(&key).await;
                self.note(false);
                return Err(EstErr::Failed("probe returned no exit IP".into()));
            };
            let same_as_old = avoid == Some(ip);
            let unique = !same_as_old && lock(&self.registry).try_claim_unique(idx, ip);
            if unique || n >= max {
                if !unique {
                    lock(&self.registry).force_claim(idx, ip);
                }
                self.note(true);
                return Ok(Established {
                    key,
                    exit,
                    ip,
                    latency,
                    duplicate: !unique && !same_as_old,
                });
            }
            n += 1;
            self.engine.forget_isolation(&key).await;
            let d = jitter_between(
                &mut jit,
                self.tuning.unique_delay_min,
                self.tuning.unique_delay_max,
            );
            if !self.sleep(d).await {
                return Err(EstErr::Cancelled);
            }
        }
    }

    fn install_fresh(&self, lane: &LaneShared, est: Established, replacement: bool) {
        lane.install_fresh(est.key, est.exit.clone(), est.latency);
        self.hub.emit(
            lane.id,
            LaneEventKind::Up {
                ip: est.ip,
                country: est.exit.country.clone(),
                latency_ms: est.latency.as_millis().min(u32::MAX as u128) as u32,
                replacement,
            },
        );
        if est.duplicate {
            self.hub
                .emit(lane.id, LaneEventKind::DuplicateExit { ip: est.ip });
        }
    }

    /// Declare `lane` dead: close its flows, free its exit, forget the identity.
    async fn bury(&self, lane: &LaneShared, reason: &str) {
        let old = lane.bury(reason);
        lock(&self.registry).release(lane.id as usize);
        self.engine.forget_isolation(&old).await;
        self.hub.emit(
            lane.id,
            LaneEventKind::Died {
                reason: reason.to_string(),
            },
        );
    }

    /// Make-before-break identity change of a serving lane.
    async fn rotate(&self, lane: &LaneShared, automatic: bool) -> bool {
        let old_ip = lane.ip();
        match self.establish(lane, old_ip).await {
            Ok(est) => {
                let new = est.ip;
                let dup = est.duplicate;
                let old_key = lane.install_rotation(est.key, est.exit, est.latency);
                self.engine.forget_isolation(&old_key).await;
                self.hub.emit(
                    lane.id,
                    LaneEventKind::Rotated {
                        old: old_ip,
                        new,
                        automatic,
                    },
                );
                if dup {
                    self.hub
                        .emit(lane.id, LaneEventKind::DuplicateExit { ip: new });
                }
                true
            }
            Err(EstErr::Cancelled) => false,
            Err(EstErr::Failed(e)) => {
                // Keep serving on the old identity; the liveness probes judge the lane.
                lane.set_error(&format!("identity change failed: {e}"));
                true
            }
        }
    }

    async fn monitor(&self, lane: &Arc<LaneShared>, idx: usize) -> MonitorExit {
        let t = &self.tuning;
        let mut jit = RandJitter::new();
        let mut interval = AdaptiveInterval::new(t.interval.clone());
        let mut delay = interval.initial_delay(&mut jit);
        let total = self.lanes.len().max(1);
        // Staggered auto-rotation: lane i first changes identity after period*(i+1)/N, then
        // every period (+-5 %), so lanes never rotate in lockstep.
        let mut next_rotation = self
            .rotation
            .map(|p| Instant::now() + p.mul_f64((idx + 1) as f64 / total as f64));
        let mut next_dedup = Instant::now() + t.duplicate_retry;
        let mut probe_failures = 0u32;
        loop {
            let rot_at = next_rotation;
            let rot = async move {
                match rot_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            enum Wake {
                Probe,
                Refresh,
                Rotate,
                Dedup,
            }
            let wake = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return MonitorExit::Cancelled,
                _ = lane.refresh.notified() => Wake::Refresh,
                _ = rot => Wake::Rotate,
                _ = lane.kick.notified() => Wake::Probe,
                _ = tokio::time::sleep_until(next_dedup) => Wake::Dedup,
                _ = tokio::time::sleep(delay) => Wake::Probe,
            };
            match wake {
                Wake::Refresh => {
                    if !self.rotate(lane, false).await {
                        return MonitorExit::Cancelled;
                    }
                    if let (Some(p), Some(_)) = (self.rotation, next_rotation) {
                        next_rotation = Some(Instant::now() + p);
                    }
                    continue;
                }
                Wake::Rotate => {
                    if !self.rotate(lane, true).await {
                        return MonitorExit::Cancelled;
                    }
                    let p = self.rotation.unwrap_or(Duration::from_secs(60));
                    let f = 0.95 + 0.1 * jit.unit();
                    next_rotation = Some(Instant::now() + p.mul_f64(f));
                    continue;
                }
                Wake::Dedup => {
                    next_dedup = Instant::now() + t.duplicate_retry;
                    let secondary = lock(&self.registry).is_secondary_duplicate(idx);
                    if secondary && !self.rotate(lane, false).await {
                        return MonitorExit::Cancelled;
                    }
                    continue;
                }
                Wake::Probe => {}
            }
            // Liveness probe (bounded concurrency).
            let _permit = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return MonitorExit::Cancelled,
                p = self.probe_sem.acquire() => match p { Ok(p) => p, Err(_) => return MonitorExit::Cancelled },
            };
            let key = lane.view().key;
            match self.probe(&key).await {
                Err(EstErr::Cancelled) => return MonitorExit::Cancelled,
                Ok((exit, latency)) => {
                    probe_failures = 0;
                    self.note(true);
                    lock(&self.breaker).note_healthy(self.hub.now());
                    if let Some((_, Some(new))) = lane.probe_ok(latency, exit) {
                        // The exit moved underneath the lane: keep the registry truthful.
                        let mut r = lock(&self.registry);
                        if !r.try_claim_unique(idx, new) {
                            r.force_claim(idx, new);
                            drop(r);
                            self.hub
                                .emit(lane.id, LaneEventKind::DuplicateExit { ip: new });
                        }
                    }
                    delay = interval.next(true, &mut jit);
                }
                Err(EstErr::Failed(e)) => {
                    probe_failures += 1;
                    self.note(false);
                    let suspect = lane.suspect();
                    lane.probe_failed(&e);
                    if probe_failures >= t.dead_after_probes {
                        return MonitorExit::Dead(format!(
                            "{probe_failures} consecutive failed liveness probes: {e}"
                        ));
                    }
                    if suspect {
                        return MonitorExit::Dead(format!(
                            "flow errors confirmed by a failed liveness probe: {e}"
                        ));
                    }
                    delay = interval.next(false, &mut jit);
                }
            }
        }
    }

    /// Replacement pause; `false` when cancelled.
    async fn recovery_wait(
        &self,
        lane: &LaneShared,
        attempt: &mut u32,
        jit: &mut dyn Jitter,
    ) -> bool {
        match self.tuning.backoff.delay(*attempt, jit) {
            Some(d) => {
                tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return false,
                    _ = lane.revive.notified() => {}
                    _ = tokio::time::sleep(d) => {}
                }
                lane.apply(Input::RecoveryTimerFired);
            }
            None => {
                lane.apply(Input::RecoveryExhausted);
                let reason = lane
                    .status(false)
                    .last_error
                    .unwrap_or_else(|| "replacement attempts exhausted".into());
                self.hub.emit(lane.id, LaneEventKind::Failed { reason });
                tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return false,
                    _ = lane.revive.notified() => {}
                    _ = tokio::time::sleep(self.tuning.failed_retry) => {}
                }
                lane.apply(Input::StartRequested);
                *attempt = 0;
            }
        }
        true
    }

    pub async fn run_lane(self: Arc<Self>, lane: Arc<LaneShared>, idx: usize) {
        let mut jit = RandJitter::new();
        let mut attempt = 0u32;
        let mut replacement = false;
        lane.apply(Input::StartRequested);
        loop {
            if self.cancel.is_cancelled() {
                break;
            }
            match self.establish(&lane, None).await {
                Err(EstErr::Cancelled) => break,
                Ok(est) => {
                    self.install_fresh(&lane, est, replacement);
                    lane.initial_done
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    replacement = true;
                    match self.monitor(&lane, idx).await {
                        MonitorExit::Cancelled => break,
                        MonitorExit::Dead(reason) => {
                            self.bury(&lane, &reason).await;
                            attempt = 1;
                        }
                    }
                }
                Err(EstErr::Failed(e)) => {
                    lane.initial_done
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    lane.establish_failed(&e);
                    attempt += 1;
                }
            }
            if !self.recovery_wait(&lane, &mut attempt, &mut jit).await {
                break;
            }
        }
        let old = lane.stop();
        lock(&self.registry).release(idx);
        self.engine.forget_isolation(&old).await;
    }

    pub fn snapshot(&self) -> LanesSnapshot {
        let dups = lock(&self.registry).duplicates();
        let statuses: Vec<_> = self
            .lanes
            .iter()
            .enumerate()
            .map(|(i, l)| l.status(dups[i]))
            .collect();
        let all_started = self
            .lanes
            .iter()
            .all(|l| l.initial_done.load(std::sync::atomic::Ordering::SeqCst));
        LanesSnapshot::build(statuses, all_started)
    }
}
