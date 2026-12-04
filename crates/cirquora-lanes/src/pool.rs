//! `LanePool`: owns the lane tasks, the dispatcher and the status streams.

use crate::config::LaneTuning;
use crate::core::Core;
use crate::dispatch::{Dispatcher, FlowKey, LaneAvail, NoLane};
use crate::events::{LaneEvent, LaneEventKind};
use crate::handle::LaneHandle;
use crate::lane::{lock, Hub, LaneShared};
use crate::registry::ExitRegistry;
use crate::snapshot::LanesSnapshot;
use cirquora_core::{
    CirquoraError, DispatchPolicy, GeoPolicy, HealthState, Result, SystemSettings,
};
use cirquora_engine::TorEngine;
use cirquora_health::CircuitBreaker;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub struct LanePool {
    core: Arc<Core>,
    dispatcher: Mutex<Dispatcher>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    events: Mutex<Option<mpsc::Receiver<LaneEvent>>>,
    snapshot_rx: watch::Receiver<LanesSnapshot>,
    all_dead_rx: watch::Receiver<bool>,
}

impl LanePool {
    /// Validate `settings`, make sure the engine is bootstrapped (`TorEngine::start` is
    /// idempotent) and start `settings.lanes` lane tasks. Returns as soon as the tasks run;
    /// lanes come up in parallel, bounded by `LaneTuning::startup_parallel` (use
    /// [`LanePool::wait_alive`] or the snapshot stream to follow progress).
    ///
    /// The pool never stops the engine: the engine belongs to the caller.
    pub async fn start(
        engine: Arc<dyn TorEngine>,
        settings: &SystemSettings,
        tuning: LaneTuning,
    ) -> Result<LanePool> {
        settings.validate()?;
        engine.start().await?;
        let n = settings.lanes as usize;
        let (ev_tx, ev_rx) = mpsc::channel(tuning.events_capacity.max(1));
        let hub = Arc::new(Hub::new(ev_tx));
        let lanes: Vec<Arc<LaneShared>> = (0..n)
            .map(|i| {
                Arc::new(LaneShared::new(
                    i as u8,
                    hub.clone(),
                    tuning.passive.clone(),
                    tuning.dead_after_flow_errors.max(1),
                ))
            })
            .collect();
        let rotation = tuning
            .rotation_period
            .or(settings.lane_rotation_secs.map(Duration::from_secs));
        let core = Arc::new(Core {
            engine,
            geo: GeoPolicy {
                allow: settings.exit_countries.clone(),
                exclude: vec![],
                strict: true,
            },
            registry: Mutex::new(ExitRegistry::new(n)),
            breaker: Mutex::new(CircuitBreaker::new(tuning.breaker.clone())),
            start_sem: Semaphore::new(tuning.startup_parallel.max(1)),
            probe_sem: Semaphore::new(tuning.probe_parallel.max(1)),
            hub,
            cancel: CancellationToken::new(),
            rotation,
            lanes,
            tuning: tuning.clone(),
        });
        let first = core.snapshot();
        let (snap_tx, snapshot_rx) = watch::channel(first);
        let (dead_tx, all_dead_rx) = watch::channel(false);
        let mut tasks = Vec::with_capacity(n + 1);
        for (i, lane) in core.lanes.iter().enumerate() {
            tasks.push(tokio::spawn(core.clone().run_lane(lane.clone(), i)));
        }
        tasks.push(tokio::spawn(publisher(core.clone(), snap_tx, dead_tx)));
        let mut dispatcher =
            Dispatcher::new(settings.dispatch, tuning.sticky_capacity, tuning.sticky_ttl);
        dispatcher.set_app_isolation(tuning.app_isolation);
        Ok(LanePool {
            dispatcher: Mutex::new(dispatcher),
            core,
            tasks: Mutex::new(tasks),
            events: Mutex::new(Some(ev_rx)),
            snapshot_rx,
            all_dead_rx,
        })
    }

    /// Fresh measured status of every lane (not rate limited).
    pub fn status(&self) -> LanesSnapshot {
        self.core.snapshot()
    }

    /// Coalesced status stream (at most one change per `publish_interval`, i.e. <= 4 per second).
    pub fn subscribe(&self) -> watch::Receiver<LanesSnapshot> {
        self.snapshot_rx.clone()
    }

    /// `true` while no lane serves and every lane has finished its first start attempt. The
    /// orchestrator uses this edge to block the network (kill switch).
    pub fn all_dead(&self) -> watch::Receiver<bool> {
        self.all_dead_rx.clone()
    }

    /// The bounded lane event channel (only one consumer; `None` the second time). Events are
    /// dropped when the channel is full, see [`LanePool::events_dropped`].
    pub fn take_events(&self) -> Option<mpsc::Receiver<LaneEvent>> {
        lock(&self.events).take()
    }

    pub fn events_dropped(&self) -> u64 {
        self.core.hub.dropped_events()
    }

    /// Number of remembered sticky mappings (bounded by `sticky_capacity`).
    pub fn sticky_len(&self) -> usize {
        lock(&self.dispatcher).sticky_len()
    }

    /// Change the application-isolation mode at runtime (existing mappings are kept until they expire).
    pub fn set_app_isolation(&self, i: crate::AppIsolation) {
        lock(&self.dispatcher).set_app_isolation(i);
    }

    pub fn set_dispatch(&self, policy: DispatchPolicy) {
        lock(&self.dispatcher).set_policy(policy);
    }

    /// Choose a lane for a new flow. Only serving lanes are ever returned (healthy ones first);
    /// `Err(NoLane)` when none serves: the caller must reset the flow, there is no fallback.
    pub fn pick(&self, flow: &FlowKey) -> std::result::Result<LaneHandle, NoLane> {
        let avail: Vec<LaneAvail> = self
            .core
            .lanes
            .iter()
            .filter_map(|l| match l.state() {
                HealthState::Healthy | HealthState::Ready => Some(LaneAvail {
                    id: l.id,
                    healthy: true,
                }),
                HealthState::Degraded => Some(LaneAvail {
                    id: l.id,
                    healthy: false,
                }),
                _ => None,
            })
            .collect();
        let id = lock(&self.dispatcher)
            .pick(Instant::now(), flow, &avail)
            .ok_or(NoLane)?;
        Ok(LaneHandle {
            core: self.core.clone(),
            lane: self.core.lanes[id as usize].clone(),
        })
    }

    /// New identity (new circuits, usually a new exit IP) for the given lanes; empty = all.
    /// A serving lane changes make-before-break; a lane that is replacing itself is told to
    /// try now instead of waiting for its backoff. Returns once requested, not when done.
    pub fn refresh(&self, ids: &[u8]) -> Result<usize> {
        let total = self.core.lanes.len();
        if let Some(bad) = ids.iter().find(|&&i| i as usize >= total) {
            return Err(CirquoraError::NotFound(format!("lane {bad}")));
        }
        let all: Vec<u8>;
        let ids = if ids.is_empty() {
            all = (0..total as u8).collect();
            &all[..]
        } else {
            ids
        };
        for &i in ids {
            let l = &self.core.lanes[i as usize];
            if l.state().is_serving() {
                l.refresh.notify_one();
            } else {
                l.revive.notify_one();
            }
        }
        Ok(ids.len())
    }

    /// Wait until at least `min` lanes serve; `false` on timeout.
    pub async fn wait_alive(&self, min: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let alive = self
                .core
                .lanes
                .iter()
                .filter(|l| l.state().is_serving())
                .count();
            if alive >= min {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Graceful shutdown: cancel every lane task (open flows are cut), wait for them up to
    /// `shutdown_grace`, abort stragglers, forget the isolation keys. Idempotent.
    pub async fn shutdown(&self) {
        self.core.cancel.cancel();
        let handles: Vec<JoinHandle<()>> = std::mem::take(&mut *lock(&self.tasks));
        let grace = self.core.tuning.shutdown_grace;
        for mut h in handles {
            if tokio::time::timeout(grace, &mut h).await.is_err() {
                h.abort();
                let _ = h.await;
            }
        }
        for l in &self.core.lanes {
            l.stop();
        }
    }
}

impl Drop for LanePool {
    fn drop(&mut self) {
        // Best effort when `shutdown` was not awaited: tasks see the cancellation and end.
        self.core.cancel.cancel();
    }
}

/// Publishes coalesced snapshots and the `all_dead` signal.
async fn publisher(
    core: Arc<Core>,
    snap_tx: watch::Sender<LanesSnapshot>,
    dead_tx: watch::Sender<bool>,
) {
    let mut was_dead = false;
    loop {
        tokio::select! {
            biased;
            _ = core.cancel.cancelled() => return,
            _ = core.hub.changed.notified() => {}
        }
        let snap = core.snapshot();
        if snap.all_dead != was_dead {
            was_dead = snap.all_dead;
            dead_tx.send_replace(was_dead);
            core.hub.emit(
                0,
                if was_dead {
                    LaneEventKind::AllDead
                } else {
                    LaneEventKind::Recovered
                },
            );
        }
        snap_tx.send_if_modified(|cur| {
            if *cur != snap {
                *cur = snap;
                true
            } else {
                false
            }
        });
        tokio::select! {
            biased;
            _ = core.cancel.cancelled() => return,
            _ = tokio::time::sleep(core.tuning.publish_interval) => {}
        }
    }
}
