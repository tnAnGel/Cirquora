//! Per-endpoint async supervisor driving the pure state machine.
//!
//! One task per endpoint; tasks share only a probe `Semaphore` and a bounded event channel.
//! A failing (or even panicking) endpoint cannot affect other endpoints.

use crate::backoff::{long_tail_delay, Backoff, Jitter, RandJitter};
use crate::breaker::{BreakerConfig, CircuitBreaker};
use crate::interval::{AdaptiveInterval, IntervalConfig};
use crate::machine::{transition, Effect, Input};
use crate::passive::{PassiveConfig, PassiveMonitor, PassiveVerdict};
use async_trait::async_trait;
use cirquora_core::{ExitInfo, HealthState, ProxyId, RecoverySettings};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch, Notify, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProbeError(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeResult {
    pub latency: Duration,
    pub exit: Option<ExitInfo>,
}

/// Active health probe against the real engine (implemented elsewhere).
#[async_trait]
pub trait Prober: Send + Sync + 'static {
    async fn probe(&self) -> Result<ProbeResult, ProbeError>;
}

/// Engine lifecycle control for one endpoint. `start` resolves once the endpoint is ready.
#[async_trait]
pub trait Controller: Send + Sync + 'static {
    async fn start(&self) -> Result<(), String>;
    async fn stop(&self) -> Result<(), String>;
}

#[derive(Clone, Debug)]
pub struct SupervisorConfig {
    pub recovery: RecoverySettings,
    pub interval: IntervalConfig,
    pub passive: PassiveConfig,
    /// Per-probe timeout (counts as failure).
    pub probe_timeout: Duration,
    pub start_timeout: Duration,
    pub stop_timeout: Duration,
    /// Consecutive probe failures that open the circuit breaker.
    pub failure_threshold: u32,
    /// Continuous health that resets the recovery-attempt counter.
    pub healthy_reset_after: Duration,
    /// Auto-recover long-tail cadence: a `Failed` endpoint the user still wants running is
    /// retried after a jittered delay in `long_tail_min ..= long_tail_max`, forever.
    pub long_tail_min: Duration,
    pub long_tail_max: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            recovery: RecoverySettings::default(),
            interval: IntervalConfig::default(),
            passive: PassiveConfig::default(),
            probe_timeout: Duration::from_secs(10),
            start_timeout: Duration::from_secs(120),
            stop_timeout: Duration::from_secs(10),
            failure_threshold: 3,
            healthy_reset_after: Duration::from_secs(60),
            long_tail_min: Duration::from_secs(cirquora_core::LONG_TAIL_MIN_SECS),
            long_tail_max: Duration::from_secs(cirquora_core::LONG_TAIL_MAX_SECS),
        }
    }
}

/// Emitted on every state transition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateChange {
    pub id: ProxyId,
    pub from: HealthState,
    pub to: HealthState,
    /// The endpoint became ready again without a user request: an automatic restart (fast
    /// recovery or long-tail auto-recover) succeeded.
    pub auto_recovered: bool,
    /// A `Failed` endpoint left `Failed` because its auto-recover timer fired.
    pub auto_retry: bool,
}

/// Latest observed facts about an endpoint (a `watch` value; intermediate values coalesce).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthSnapshot {
    pub state: HealthState,
    pub latency: Option<Duration>,
    pub exit: Option<ExitInfo>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub recovery_attempts: u32,
    /// The user's *desired* state: `true` after a start request until a stop request (or
    /// shutdown). Separate from the observed `state`; only `desired_running && state == Failed`
    /// is ever auto-recovered.
    pub desired_running: bool,
    /// Unix milliseconds of the next auto-recover attempt while `Failed` (else `None`).
    pub next_retry_unix_ms: Option<i64>,
}

#[derive(Debug)]
enum Command {
    Start,
    Stop,
}

struct Shared {
    passive: Mutex<PassiveMonitor>,
    /// Soft fault set by the owner (e.g. "no unique exit IP available"): while set, a serving
    /// endpoint is held in `Degraded` with this text as `last_error`, without touching the
    /// breaker or restarting anything (the endpoint still forwards traffic).
    advisory: Mutex<Option<String>>,
    notify: Notify,
    t0: Instant,
    /// Live auto-recover switch (settings can change while the endpoint runs).
    auto_recover: AtomicBool,
}

/// Control surface for one running supervisor task.
pub struct SupervisorHandle {
    id: ProxyId,
    cmd: mpsc::Sender<Command>,
    snap: watch::Receiver<HealthSnapshot>,
    shared: Arc<Shared>,
    cancel: CancellationToken,
    join: JoinHandle<()>,
}

impl SupervisorHandle {
    pub fn id(&self) -> &ProxyId {
        &self.id
    }
    pub async fn start(&self) {
        let _ = self.cmd.send(Command::Start).await;
    }
    pub async fn stop(&self) {
        let _ = self.cmd.send(Command::Stop).await;
    }
    pub fn state(&self) -> HealthState {
        self.snap.borrow().state
    }
    pub fn snapshot(&self) -> HealthSnapshot {
        self.snap.borrow().clone()
    }
    pub fn subscribe(&self) -> watch::Receiver<HealthSnapshot> {
        self.snap.clone()
    }
    /// Report the outcome of a real proxied stream (passive monitoring). Cheap and non-blocking.
    pub fn report_stream_outcome(&self, ok: bool) {
        let now = self.shared.t0.elapsed();
        let changed = self
            .shared
            .passive
            .lock()
            .map(|mut m| m.record(now, ok).is_some())
            .unwrap_or(false);
        if changed {
            self.shared.notify.notify_one();
        }
    }
    /// Set (or clear with `None`) the advisory degrade reason. Takes effect immediately for a
    /// serving endpoint; an advisory never triggers recovery or breaker accounting.
    pub fn set_advisory(&self, msg: Option<String>) {
        let changed = {
            let mut g = self
                .shared
                .advisory
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let c = *g != msg;
            *g = msg;
            c
        };
        if changed {
            self.shared.notify.notify_one();
        }
    }
    /// Switch auto-recover on or off without restarting anything. Turning it off cancels a planned
    /// attempt; turning it on schedules one for a `Failed` endpoint that is still wanted.
    pub fn set_auto_recover(&self, on: bool) {
        if self.shared.auto_recover.swap(on, Ordering::SeqCst) != on {
            self.shared.notify.notify_one();
        }
    }
    pub fn auto_recover(&self) -> bool {
        self.shared.auto_recover.load(Ordering::SeqCst)
    }
    pub fn advisory(&self) -> Option<String> {
        self.shared
            .advisory
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    /// Cancel the task (it stops the engine first) and wait for it to finish.
    pub async fn shutdown(self) {
        self.cancel.cancel();
        let _ = self.join.await;
    }
    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }
}

/// Factory sharing the probe semaphore, event channel and parent cancellation.
pub struct HealthSupervisor {
    permits: Arc<Semaphore>,
    events: mpsc::Sender<StateChange>,
    cancel: CancellationToken,
    dropped: Arc<AtomicU64>,
}

impl HealthSupervisor {
    /// `max_parallel_probes` bounds concurrent active probes across all endpoints.
    pub fn new(
        max_parallel_probes: usize,
        events_capacity: usize,
        cancel: CancellationToken,
    ) -> (Self, mpsc::Receiver<StateChange>) {
        let (tx, rx) = mpsc::channel(events_capacity.max(1));
        (
            Self {
                permits: Arc::new(Semaphore::new(max_parallel_probes.max(1))),
                events: tx,
                cancel,
                dropped: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }

    /// State-change events dropped because the consumer was too slow. The per-endpoint
    /// `watch` snapshot always holds the latest truth.
    pub fn dropped_events(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn available_probe_permits(&self) -> usize {
        self.permits.available_permits()
    }

    pub fn spawn(
        &self,
        id: ProxyId,
        cfg: SupervisorConfig,
        prober: Arc<dyn Prober>,
        controller: Arc<dyn Controller>,
    ) -> SupervisorHandle {
        self.spawn_with_jitter(id, cfg, prober, controller, Box::new(RandJitter::new()))
    }

    pub fn spawn_with_jitter(
        &self,
        id: ProxyId,
        cfg: SupervisorConfig,
        prober: Arc<dyn Prober>,
        controller: Arc<dyn Controller>,
        jitter: Box<dyn Jitter>,
    ) -> SupervisorHandle {
        let cancel = self.cancel.child_token();
        let (cmd_tx, cmd_rx) = mpsc::channel(8);
        let init = HealthSnapshot {
            state: HealthState::Stopped,
            latency: None,
            exit: None,
            last_error: None,
            consecutive_failures: 0,
            recovery_attempts: 0,
            desired_running: false,
            next_retry_unix_ms: None,
        };
        let (snap_tx, snap_rx) = watch::channel(init);
        let shared = Arc::new(Shared {
            passive: Mutex::new(PassiveMonitor::new(cfg.passive.clone())),
            advisory: Mutex::new(None),
            notify: Notify::new(),
            t0: Instant::now(),
            auto_recover: AtomicBool::new(cfg.recovery.auto_recover),
        });
        let runner = Runner {
            id: id.clone(),
            state: HealthState::Stopped,
            breaker: CircuitBreaker::new(BreakerConfig {
                failure_threshold: cfg.failure_threshold.max(1),
                cooldown: Duration::from_millis(cfg.recovery.base_backoff_ms),
                max_attempts: if cfg.recovery.enabled {
                    cfg.recovery.max_attempts
                } else {
                    0
                },
                healthy_reset_after: cfg.healthy_reset_after,
            }),
            backoff: Backoff::from_settings(&cfg.recovery),
            interval: AdaptiveInterval::new(cfg.interval.clone()),
            jitter,
            snapshot: snap_tx,
            events: self.events.clone(),
            dropped: self.dropped.clone(),
            permits: self.permits.clone(),
            prober,
            controller,
            cmd_rx,
            cancel: cancel.clone(),
            shared: shared.clone(),
            next_probe_at: None,
            recovery_until: None,
            pending_stop: false,
            last_probe_ok: true,
            desired_running: false,
            auto_flag: false,
            retry_at: None,
            retry_unix_ms: None,
            cfg,
        };
        let join = tokio::spawn(runner.run());
        SupervisorHandle {
            id,
            cmd: cmd_tx,
            snap: snap_rx,
            shared,
            cancel,
            join,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Flow {
    Continue,
    Exit,
}

enum Interrupt {
    Exit,
    Handled,
}

struct Runner {
    id: ProxyId,
    state: HealthState,
    breaker: CircuitBreaker,
    backoff: Backoff,
    interval: AdaptiveInterval,
    jitter: Box<dyn Jitter>,
    snapshot: watch::Sender<HealthSnapshot>,
    events: mpsc::Sender<StateChange>,
    dropped: Arc<AtomicU64>,
    permits: Arc<Semaphore>,
    prober: Arc<dyn Prober>,
    controller: Arc<dyn Controller>,
    cmd_rx: mpsc::Receiver<Command>,
    cancel: CancellationToken,
    shared: Arc<Shared>,
    next_probe_at: Option<Instant>,
    recovery_until: Option<Instant>,
    pending_stop: bool,
    last_probe_ok: bool,
    /// What the user wants: set by a start request, cleared by a stop request / shutdown.
    desired_running: bool,
    /// The current (re)start was triggered by us, not by the user.
    auto_flag: bool,
    retry_at: Option<Instant>,
    retry_unix_ms: Option<i64>,
    cfg: SupervisorConfig,
}

fn unix_ms_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

impl Runner {
    fn now(&self) -> Duration {
        self.shared.t0.elapsed()
    }

    fn publish(&self) {
        let (cf, ra) = (self.breaker.consecutive_failures(), self.breaker.attempts());
        let state = self.state;
        let (desired, retry) = (self.desired_running, self.retry_unix_ms);
        self.snapshot.send_if_modified(|s| {
            let changed = s.state != state
                || s.consecutive_failures != cf
                || s.recovery_attempts != ra
                || s.desired_running != desired
                || s.next_retry_unix_ms != retry;
            s.state = state;
            s.consecutive_failures = cf;
            s.recovery_attempts = ra;
            s.desired_running = desired;
            s.next_retry_unix_ms = retry;
            changed
        });
    }

    fn set_facts(&self, f: impl FnOnce(&mut HealthSnapshot)) {
        self.snapshot.send_modify(f);
    }

    fn apply(&mut self, input: Input) -> bool {
        let Some((new, effects)) = transition(self.state, input) else {
            tracing::debug!(proxy = %self.id, state = ?self.state, ?input, "illegal health transition ignored");
            return false;
        };
        let from = self.state;
        self.state = new;
        if new != HealthState::Failed {
            self.retry_at = None;
            self.retry_unix_ms = None;
        }
        let auto_recovered = input == Input::EngineReady && self.auto_flag;
        if auto_recovered {
            self.auto_flag = false;
        }
        for e in effects {
            match e {
                Effect::ResetBreaker => {
                    self.breaker.reset();
                    self.recovery_until = None;
                    self.next_probe_at = None;
                }
                Effect::StopEngine => self.pending_stop = true,
                Effect::CancelTimers => {
                    self.next_probe_at = None;
                    self.recovery_until = None;
                }
                Effect::StartEngine
                | Effect::ScheduleProbe
                | Effect::ScheduleRecovery
                | Effect::RecordLatency(_) => {}
            }
        }
        if let Input::ProbeOk { latency } = input {
            self.set_facts(|s| s.latency = Some(latency));
        }
        self.publish();
        if from != new {
            let ev = StateChange {
                id: self.id.clone(),
                from,
                to: new,
                auto_recovered,
                auto_retry: input == Input::AutoRecover,
            };
            if self.events.try_send(ev).is_err() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
        true
    }

    fn on_command(&mut self, c: Command) {
        match c {
            Command::Start => {
                // The user wants it running; a user start also forgets "automatic" provenance.
                self.desired_running = true;
                self.auto_flag = false;
                self.apply(Input::StartRequested);
                self.publish();
            }
            Command::Stop => {
                // Explicit stop: never auto-recovered until the user starts it again.
                self.desired_running = false;
                self.auto_flag = false;
                self.retry_at = None;
                self.retry_unix_ms = None;
                self.apply(Input::StopRequested);
                self.publish();
            }
        }
    }

    async fn or_interrupt<T>(&mut self, fut: impl Future<Output = T>) -> Result<T, Interrupt> {
        let cancel = self.cancel.clone();
        let out = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(None),
            c = self.cmd_rx.recv() => Err(Some(c)),
            o = fut => Ok(o),
        };
        match out {
            Ok(o) => Ok(o),
            Err(None) | Err(Some(None)) => Err(Interrupt::Exit),
            Err(Some(Some(c))) => {
                self.on_command(c);
                Err(Interrupt::Handled)
            }
        }
    }

    fn flow(i: Interrupt) -> Flow {
        match i {
            Interrupt::Exit => Flow::Exit,
            Interrupt::Handled => Flow::Continue,
        }
    }

    async fn run(mut self) {
        loop {
            let flow = match self.state {
                HealthState::Stopped | HealthState::Failed => self.idle().await,
                HealthState::Starting | HealthState::Bootstrapping => self.starting().await,
                HealthState::Ready | HealthState::Healthy | HealthState::Degraded => {
                    self.serving().await
                }
                HealthState::Recovering => self.recovering().await,
                HealthState::Stopping => self.stopping().await,
            };
            if flow == Flow::Exit {
                self.shutdown().await;
                return;
            }
        }
    }

    async fn shutdown(&mut self) {
        self.desired_running = false;
        self.retry_at = None;
        self.retry_unix_ms = None;
        match self.state {
            HealthState::Stopped => {}
            HealthState::Stopping => {
                self.engine_stop().await;
                self.apply(Input::Stopped);
            }
            _ => {
                self.apply(Input::StopRequested);
                self.engine_stop().await;
                self.apply(Input::Stopped);
            }
        }
    }

    async fn engine_stop(&mut self) {
        self.pending_stop = false;
        let c = self.controller.clone();
        if let Ok(Err(e)) = tokio::time::timeout(self.cfg.stop_timeout, c.stop()).await {
            tracing::warn!(proxy = %self.id, error = %e, "engine stop failed");
        }
    }

    /// `Stopped`: wait for a command. `Failed`: the same, unless auto-recover applies (the user
    /// still wants the endpoint running and the option is on): then wait out the long-tail delay and
    /// restart. Nothing else ever leaves `Failed` on its own.
    async fn idle(&mut self) -> Flow {
        if self.state != HealthState::Failed || !self.desired_running {
            return match self.or_interrupt(std::future::pending::<()>()).await {
                Err(i) => Self::flow(i),
                Ok(()) => Flow::Continue,
            };
        }
        let shared = self.shared.clone();
        if !shared.auto_recover.load(Ordering::SeqCst) {
            // Failed and staying failed; only a command or a settings change wakes us.
            self.retry_at = None;
            self.retry_unix_ms = None;
            self.publish();
            return match self.or_interrupt(shared.notify.notified()).await {
                Err(i) => Self::flow(i),
                Ok(()) => Flow::Continue,
            };
        }
        let deadline = match self.retry_at {
            Some(d) => d,
            None => {
                let wait = long_tail_delay(
                    self.cfg.long_tail_min,
                    self.cfg.long_tail_max,
                    self.jitter.as_mut(),
                );
                let d = Instant::now() + wait;
                self.retry_at = Some(d);
                self.retry_unix_ms = Some(unix_ms_now().saturating_add(wait.as_millis() as i64));
                self.publish();
                d
            }
        };
        let woke = self
            .or_interrupt(async {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => true,
                    _ = shared.notify.notified() => false,
                }
            })
            .await;
        match woke {
            Err(i) => Self::flow(i),
            Ok(false) => Flow::Continue,
            Ok(true) => {
                // Re-check at the moment of firing: only desired==running && Failed restarts.
                if self.state == HealthState::Failed
                    && self.desired_running
                    && shared.auto_recover.load(Ordering::SeqCst)
                {
                    self.auto_flag = true;
                    self.apply(Input::AutoRecover);
                }
                Flow::Continue
            }
        }
    }

    async fn stopping(&mut self) -> Flow {
        let c = self.controller.clone();
        let to = self.cfg.stop_timeout;
        match self
            .or_interrupt(async move { tokio::time::timeout(to, c.stop()).await })
            .await
        {
            Err(i) => Self::flow(i),
            Ok(r) => {
                self.pending_stop = false;
                if let Ok(Err(e)) = r {
                    tracing::warn!(proxy = %self.id, error = %e, "engine stop failed");
                }
                self.apply(Input::Stopped);
                Flow::Continue
            }
        }
    }

    async fn starting(&mut self) -> Flow {
        let c = self.controller.clone();
        let to = self.cfg.start_timeout;
        match self
            .or_interrupt(async move { tokio::time::timeout(to, c.start()).await })
            .await
        {
            Err(i) => Self::flow(i),
            Ok(Ok(Ok(()))) => {
                self.pending_stop = false;
                self.last_probe_ok = true;
                self.next_probe_at = None;
                self.set_facts(|s| s.last_error = None);
                self.apply(Input::EngineReady);
                Flow::Continue
            }
            Ok(Ok(Err(e))) => {
                self.set_facts(|s| s.last_error = Some(e));
                self.apply(Input::EngineFailed);
                Flow::Continue
            }
            Ok(Err(_)) => {
                self.set_facts(|s| s.last_error = Some("engine start timed out".into()));
                self.apply(Input::EngineFailed);
                Flow::Continue
            }
        }
    }

    async fn recovering(&mut self) -> Flow {
        if self.pending_stop {
            self.engine_stop().await;
        }
        let now = Instant::now();
        let until = match self.recovery_until {
            Some(u) => u,
            None => match self.breaker.begin_recovery(self.now()) {
                Err(_) => {
                    self.set_facts(|s| {
                        s.last_error
                            .get_or_insert_with(|| "recovery attempts exhausted".into());
                    });
                    self.apply(Input::RecoveryExhausted);
                    return Flow::Continue;
                }
                Ok(attempt) => {
                    let backoff = self
                        .backoff
                        .delay(attempt, self.jitter.as_mut())
                        .unwrap_or(self.backoff.max);
                    let wait = backoff.max(self.breaker.remaining_cooldown(self.now()));
                    let u = now + wait;
                    self.recovery_until = Some(u);
                    self.publish();
                    u
                }
            },
        };
        match self.or_interrupt(tokio::time::sleep_until(until)).await {
            Err(i) => Self::flow(i),
            Ok(()) => {
                self.recovery_until = None;
                self.breaker.start_trial();
                // A fast retry is an automatic restart too (reported as auto-recovered on success).
                if self.desired_running {
                    self.auto_flag = true;
                }
                self.apply(Input::RecoveryTimerFired);
                Flow::Continue
            }
        }
    }

    fn passive_verdict(&self) -> PassiveVerdict {
        let now = self.now();
        match self.shared.passive.lock() {
            Ok(mut m) => {
                m.tick(now);
                m.verdict()
            }
            Err(_) => PassiveVerdict::Healthy,
        }
    }

    fn advisory(&self) -> Option<String> {
        self.shared
            .advisory
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Reflect the advisory in `last_error` (set it, or drop it if it is still ours).
    fn sync_advisory_error(&self, adv: &Option<String>) {
        self.set_facts(|s| match adv {
            Some(m) => s.last_error = Some(m.clone()),
            None => {
                // Clear only an advisory text we put there (probe failures own other errors).
                if self.last_probe_ok && s.last_error.is_some() {
                    s.last_error = None;
                }
            }
        });
    }

    fn passive_check(&mut self) {
        let adv = self.advisory();
        match (self.passive_verdict(), self.state) {
            (PassiveVerdict::Degraded, HealthState::Ready | HealthState::Healthy) => {
                self.apply(Input::PassiveError);
            }
            (PassiveVerdict::Healthy, HealthState::Ready | HealthState::Healthy)
                if adv.is_some() =>
            {
                self.apply(Input::PassiveError);
            }
            (PassiveVerdict::Healthy, HealthState::Degraded)
                if self.last_probe_ok && adv.is_none() =>
            {
                self.apply(Input::PassiveRecovered);
            }
            _ => {}
        }
        if self.state.is_serving() {
            self.sync_advisory_error(&adv);
        }
    }

    async fn serving(&mut self) -> Flow {
        let deadline = match self.next_probe_at {
            Some(d) => d,
            None => {
                let d = Instant::now() + self.interval.initial_delay(self.jitter.as_mut());
                self.next_probe_at = Some(d);
                d
            }
        };
        let notify = self.shared.clone();
        let woke = self
            .or_interrupt(async {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => true,
                    _ = notify.notify.notified() => false,
                }
            })
            .await;
        match woke {
            Err(i) => Self::flow(i),
            Ok(false) => {
                self.passive_check();
                Flow::Continue
            }
            Ok(true) => self.probe().await,
        }
    }

    async fn probe(&mut self) -> Flow {
        let sem = self.permits.clone();
        let permit = match self.or_interrupt(sem.acquire_owned()).await {
            Err(i) => return Self::flow(i),
            Ok(Ok(p)) => p,
            Ok(Err(_closed)) => return Flow::Exit,
        };
        let prober = self.prober.clone();
        let to = self.cfg.probe_timeout;
        let res = self
            .or_interrupt(async move { tokio::time::timeout(to, prober.probe()).await })
            .await;
        drop(permit);
        let res = match res {
            Err(i) => return Self::flow(i),
            Ok(r) => r,
        };
        let now = self.now();
        let outcome = match res {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(e.0),
            Err(_) => Err("probe timed out".to_string()),
        };
        match outcome {
            Ok(r) => {
                self.last_probe_ok = true;
                self.breaker.record_success();
                let adv = self.advisory();
                self.set_facts(|s| {
                    s.exit = r.exit.clone();
                    s.last_error = adv.clone();
                });
                let passive_bad = self.passive_verdict() == PassiveVerdict::Degraded;
                if self.state == HealthState::Degraded && (passive_bad || adv.is_some()) {
                    self.set_facts(|s| s.latency = Some(r.latency));
                } else if adv.is_some() {
                    // Probe is fine but an advisory holds the endpoint in Degraded.
                    self.set_facts(|s| s.latency = Some(r.latency));
                    self.apply(Input::PassiveError);
                } else {
                    self.apply(Input::ProbeOk { latency: r.latency });
                }
                if self.state == HealthState::Healthy {
                    self.breaker.note_healthy(now);
                }
                self.publish();
            }
            Err(msg) => {
                self.last_probe_ok = false;
                self.set_facts(|s| s.last_error = Some(msg));
                let open = self.breaker.record_failure(now);
                self.apply(Input::ProbeFailed);
                if open {
                    self.apply(Input::BreakerTripped);
                }
                self.publish();
            }
        }
        let healthy = self.state == HealthState::Healthy;
        let d = self.interval.next(healthy, self.jitter.as_mut());
        self.next_probe_at = Some(Instant::now() + d);
        Flow::Continue
    }
}

#[cfg(test)]
mod tests;
