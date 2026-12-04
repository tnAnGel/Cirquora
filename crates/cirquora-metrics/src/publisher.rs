//! Coalescing, throttled publisher. Emits only *changed* `ProxyStatus` entries, at most
//! `max_hz` batches per second, through a bounded channel. If the consumer is slow the tick is
//! skipped and nothing is lost: the next batch is diffed against what was last *delivered*.

use crate::rate::{RateTracker, TrafficRate};
use crate::registry::{ChangeStamp, GlobalStats, MetricsRegistry};
use cirquora_core::{ProxyId, ProxyStatus};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct PublisherConfig {
    /// Maximum batches per second (default 4).
    pub max_hz: f64,
    /// Sliding window for traffic rates.
    pub rate_window: Duration,
    /// Bounded channel capacity (batches).
    pub channel_capacity: usize,
}

impl Default for PublisherConfig {
    fn default() -> Self {
        Self {
            max_hz: 4.0,
            rate_window: Duration::from_secs(5),
            channel_capacity: 4,
        }
    }
}

impl PublisherConfig {
    pub fn period(&self) -> Duration {
        let hz = if self.max_hz.is_finite() && self.max_hz > 0.0 {
            self.max_hz
        } else {
            4.0
        };
        Duration::from_secs_f64(1.0 / hz).max(Duration::from_millis(10))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EndpointRate {
    pub id: ProxyId,
    pub in_bps: u64,
    pub out_bps: u64,
}

/// One coalesced update. `changed` holds *full* current statuses of changed endpoints.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusBatch {
    pub seq: u64,
    pub changed: Vec<ProxyStatus>,
    pub removed: Vec<ProxyId>,
    /// Endpoints whose (rounded) traffic rate changed.
    pub rates: Vec<EndpointRate>,
    /// Present only when the global aggregate changed.
    pub global: Option<GlobalStats>,
}

impl StatusBatch {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
            && self.removed.is_empty()
            && self.rates.is_empty()
            && self.global.is_none()
    }
}

/// Synchronous diff engine behind the publisher (deterministic, unit-testable).
pub struct Coalescer {
    window: Duration,
    last: HashMap<ProxyId, ProxyStatus>,
    rate_trackers: HashMap<ProxyId, RateTracker>,
    last_rates: HashMap<ProxyId, (u64, u64)>,
    global_rate: RateTracker,
    last_global: Option<GlobalStats>,
    seq: u64,
    /// Stamp at the last full diff; `None` until one ran.
    stamp: Option<ChangeStamp>,
    /// Time of the most recent tick that was skipped by the idle fast path.
    skipped_at: Option<Duration>,
}

const RATE_SAMPLES: usize = 32;

fn round(r: TrafficRate) -> (u64, u64) {
    (r.in_bps.round() as u64, r.out_bps.round() as u64)
}

impl Coalescer {
    pub fn new(rate_window: Duration) -> Self {
        Self {
            window: rate_window,
            last: HashMap::new(),
            rate_trackers: HashMap::new(),
            last_rates: HashMap::new(),
            global_rate: RateTracker::new(rate_window, RATE_SAMPLES),
            last_global: None,
            seq: 0,
            stamp: None,
            skipped_at: None,
        }
    }

    /// Number of endpoints currently tracked (bounded by registry size).
    pub fn tracked(&self) -> usize {
        self.last.len()
    }

    /// Compute the delta against what was last emitted. Returns `None` if nothing changed.
    /// Uptime alone never triggers a delta (it would change every second for every endpoint).
    pub fn tick(&mut self, registry: &MetricsRegistry, now: Duration) -> Option<StatusBatch> {
        // Idle fast path: nothing mutated since the last full diff and every rate is already
        // zero, so a full snapshot (1000 status clones + sort) could only reproduce `None`.
        let stamp = registry.change_stamp();
        if self.stamp == Some(stamp)
            && self.last_rates.is_empty()
            && self
                .last_global
                .is_some_and(|g| g.in_bps == 0.0 && g.out_bps == 0.0)
        {
            self.skipped_at = Some(now);
            return None;
        }
        if let Some(t) = self.skipped_at.take() {
            // Counters were frozen while we skipped: restart each rate window at the last
            // skipped tick instead of averaging over the whole idle period.
            for tr in self.rate_trackers.values_mut() {
                tr.rebase(t);
            }
            self.global_rate.rebase(t);
        }
        let snap = registry.snapshot();
        self.stamp = Some(stamp);
        let mut changed = Vec::new();
        let mut rates = Vec::new();
        let mut live: std::collections::HashSet<&ProxyId> =
            std::collections::HashSet::with_capacity(snap.endpoints.len());

        for st in &snap.endpoints {
            live.insert(&st.id);
            let tr = self
                .rate_trackers
                .entry(st.id.clone())
                .or_insert_with(|| RateTracker::new(self.window, RATE_SAMPLES));
            tr.record(now, st.bytes_in, st.bytes_out);
            let r = round(tr.rate());
            let prev_r = self.last_rates.get(&st.id).copied().unwrap_or((0, 0));
            if r != prev_r {
                if r == (0, 0) {
                    self.last_rates.remove(&st.id);
                } else {
                    self.last_rates.insert(st.id.clone(), r);
                }
                rates.push(EndpointRate {
                    id: st.id.clone(),
                    in_bps: r.0,
                    out_bps: r.1,
                });
            }
            let differs = match self.last.get(&st.id) {
                None => true,
                Some(old) => {
                    let mut n = st.clone();
                    n.uptime_secs = old.uptime_secs;
                    n != *old
                }
            };
            if differs {
                changed.push(st.clone());
            }
        }

        let removed: Vec<ProxyId> = self
            .last
            .keys()
            .filter(|k| !live.contains(k))
            .cloned()
            .collect();
        for id in &removed {
            self.last.remove(id);
            self.rate_trackers.remove(id);
            self.last_rates.remove(id);
        }
        // Commit emitted statuses.
        for s in &changed {
            self.last.insert(s.id.clone(), s.clone());
        }

        self.global_rate
            .record(now, snap.global.bytes_in, snap.global.bytes_out);
        let gr = self.global_rate.rate();
        let mut g = snap.global;
        let (i, o) = round(gr);
        g.in_bps = i as f64;
        g.out_bps = o as f64;
        let global = (self.last_global != Some(g)).then_some(g);
        if global.is_some() {
            self.last_global = Some(g);
        }

        let batch = StatusBatch {
            seq: self.seq + 1,
            changed,
            removed,
            rates,
            global,
        };
        if batch.is_empty() {
            return None;
        }
        self.seq += 1;
        Some(batch)
    }
}

/// Spawn the publisher task. The returned receiver is bounded; when it is full the tick is
/// skipped (and re-diffed next time), so a slow UI can never cause unbounded buffering.
pub fn spawn_publisher(
    registry: Arc<MetricsRegistry>,
    cfg: PublisherConfig,
    cancel: CancellationToken,
) -> (mpsc::Receiver<StatusBatch>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel(cfg.channel_capacity.max(1));
    let handle = tokio::spawn(async move {
        let t0 = Instant::now();
        let mut co = Coalescer::new(cfg.rate_window);
        let mut iv = tokio::time::interval(cfg.period());
        iv.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = iv.tick() => {}
            }
            let permit = match tx.try_reserve() {
                Ok(p) => p,
                Err(mpsc::error::TrySendError::Full(())) => continue,
                Err(mpsc::error::TrySendError::Closed(())) => break,
            };
            if let Some(b) = co.tick(&registry, t0.elapsed()) {
                permit.send(b);
            }
        }
    });
    (rx, handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::HealthState;

    fn id(s: &str) -> ProxyId {
        ProxyId::from(s)
    }
    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn first_tick_emits_all_then_nothing_when_idle() {
        let r = MetricsRegistry::new();
        r.register(&id("a"));
        r.register(&id("b"));
        let mut c = Coalescer::new(s(5));
        let b = c.tick(&r, s(0)).unwrap();
        assert_eq!(b.changed.len(), 2);
        assert!(b.global.is_some());
        assert!(c.tick(&r, s(1)).is_none());
        assert!(c.tick(&r, s(2)).is_none());
    }

    #[test]
    fn idle_fast_path_skips_and_rate_after_long_idle_is_not_diluted() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        let mut c = Coalescer::new(s(5));
        c.tick(&r, s(0)).unwrap();
        // Long idle stretch: every tick is None and takes the fast path.
        for t in 1..100 {
            assert!(c.tick(&r, s(t)).is_none());
        }
        assert!(c.skipped_at.is_some());
        // Activity resumes: 1000 B/s over the last second must not be averaged over 100 s.
        a.add_bytes_in(1000);
        let b = c.tick(&r, s(100)).unwrap();
        let rate = b.rates.iter().find(|x| x.id == id("a")).unwrap();
        assert!(rate.in_bps >= 500, "diluted rate: {}", rate.in_bps);
        // Mutations of every kind defeat the fast path.
        let mut c = Coalescer::new(s(5));
        c.tick(&r, s(0));
        assert!(c.tick(&r, s(1)).is_none());
        r.set_last_error(&id("a"), Some("x".into()));
        assert_eq!(c.tick(&r, s(2)).unwrap().changed.len(), 1);
        let g = a.track_connection();
        assert!(c.tick(&r, s(3)).is_some());
        drop(g);
        assert!(c.tick(&r, s(4)).is_some());
        r.remove(&id("a"));
        assert_eq!(c.tick(&r, s(5)).unwrap().removed.len(), 1);
    }

    #[test]
    fn only_changed_endpoints_are_emitted() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        r.register(&id("b"));
        let mut c = Coalescer::new(s(5));
        c.tick(&r, s(0));
        r.set_state(&id("b"), HealthState::Healthy);
        let b = c.tick(&r, s(1)).unwrap();
        assert_eq!(b.changed.len(), 1);
        assert_eq!(b.changed[0].id, id("b"));
        assert!(b.global.is_some(), "serving count changed");
        a.add_bytes_in(100);
        let b = c.tick(&r, s(2)).unwrap();
        assert_eq!(b.changed.len(), 1);
        assert_eq!(b.changed[0].id, id("a"));
        assert!(b.rates.iter().any(|x| x.id == id("a") && x.in_bps > 0));
    }

    #[test]
    fn many_mutations_between_ticks_coalesce_to_one_entry() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        let mut c = Coalescer::new(s(5));
        c.tick(&r, s(0));
        for _ in 0..10_000 {
            a.add_bytes_in(1);
        }
        let b = c.tick(&r, s(1)).unwrap();
        assert_eq!(b.changed.len(), 1);
        assert_eq!(b.changed[0].bytes_in, 10_000);
    }

    #[tokio::test(start_paused = true)]
    async fn uptime_alone_does_not_trigger_delta() {
        let r = MetricsRegistry::new();
        r.register(&id("a"));
        r.set_state(&id("a"), HealthState::Healthy);
        let mut c = Coalescer::new(s(5));
        c.tick(&r, s(0));
        tokio::time::sleep(s(60)).await;
        assert!(c.tick(&r, s(60)).is_none());
    }

    #[test]
    fn removal_is_reported_once_and_state_pruned() {
        let r = MetricsRegistry::new();
        r.register(&id("a"));
        r.register(&id("b"));
        let mut c = Coalescer::new(s(5));
        c.tick(&r, s(0));
        r.remove(&id("a"));
        let b = c.tick(&r, s(1)).unwrap();
        assert_eq!(b.removed, vec![id("a")]);
        assert!(c.tick(&r, s(2)).is_none());
        assert_eq!(c.tracked(), 1);
    }

    #[test]
    fn rate_returns_to_zero_and_is_reported() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        let mut c = Coalescer::new(s(2));
        c.tick(&r, s(0));
        a.add_bytes_out(1000);
        c.tick(&r, s(1));
        let mut zero_seen = false;
        for t in 2..10 {
            if let Some(b) = c.tick(&r, s(t)) {
                zero_seen |= b.rates.iter().any(|x| x.out_bps == 0);
            }
        }
        assert!(zero_seen);
    }

    #[tokio::test(start_paused = true)]
    async fn publisher_rate_is_throttled_under_constant_churn() {
        let r = Arc::new(MetricsRegistry::new());
        let a = r.register(&id("a"));
        let cancel = CancellationToken::new();
        let (mut rx, h) = spawn_publisher(r.clone(), PublisherConfig::default(), cancel.clone());
        let mut batches = 0;
        for _ in 0..1000 {
            a.add_bytes_in(1); // 1000 mutations over 10 virtual seconds (100 Hz)
            tokio::time::sleep(Duration::from_millis(10)).await;
            while rx.try_recv().is_ok() {
                batches += 1;
            }
        }
        cancel.cancel();
        h.await.unwrap();
        assert!(batches >= 30, "batches={batches}");
        assert!(
            batches <= 42,
            "4 Hz over 10 s must be throttled, got {batches}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slow_consumer_loses_nothing_and_buffers_boundedly() {
        let r = Arc::new(MetricsRegistry::new());
        let a = r.register(&id("a"));
        let cancel = CancellationToken::new();
        let cfg = PublisherConfig {
            channel_capacity: 2,
            ..Default::default()
        };
        let (mut rx, h) = spawn_publisher(r.clone(), cfg, cancel.clone());
        for i in 0..200u64 {
            a.add_bytes_in(1);
            r.register(&id(&format!("e{i}")));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Consumer never read during 10 s: at most `capacity` batches are buffered.
        let mut got = vec![];
        while let Ok(b) = rx.try_recv() {
            got.push(b);
        }
        assert!(got.len() <= 2);
        // Now consume continuously and verify the final state converges exactly.
        let mut view: HashMap<ProxyId, ProxyStatus> = HashMap::new();
        for b in got {
            for c in b.changed {
                view.insert(c.id.clone(), c);
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        while let Ok(b) = rx.try_recv() {
            for c in b.changed {
                view.insert(c.id.clone(), c);
            }
        }
        cancel.cancel();
        h.await.unwrap();
        let truth = r.snapshot();
        assert_eq!(view.len(), truth.endpoints.len());
        assert_eq!(view[&id("a")].bytes_in, 200);
    }

    #[test]
    fn thousand_endpoints_churning_yields_bounded_output() {
        let r = MetricsRegistry::new();
        let mut c = Coalescer::new(s(5));
        let mut total_changed = 0usize;
        let mut batches = 0usize;
        for round_n in 0..20u64 {
            // churn: add 100 new, remove 100 old, touch 1000 live endpoints many times
            for k in 0..100 {
                r.register(&id(&format!("e{}", round_n * 100 + k)));
            }
            if round_n >= 10 {
                for k in 0..100 {
                    r.remove(&id(&format!("e{}", (round_n - 10) * 100 + k)));
                }
            }
            for k in 0..1000u64 {
                if let Some(h) = r.get(&id(&format!("e{}", round_n * 100 + (k % 100)))) {
                    for _ in 0..50 {
                        h.add_bytes_in(10);
                        h.connection_opened();
                        h.connection_closed();
                    }
                }
            }
            if let Some(b) = c.tick(&r, Duration::from_millis(round_n * 250)) {
                batches += 1;
                assert!(b.changed.len() <= 1000, "bounded per batch");
                total_changed += b.changed.len();
            }
            assert!(r.len() <= 1000);
            assert!(c.tracked() <= 1000);
        }
        assert!(batches <= 20, "at most one batch per tick");
        // Each endpoint appears at most once per batch: total bounded by ticks * live set.
        assert!(total_changed <= 20 * 1000);
        assert_eq!(c.tracked(), r.len());
    }

    #[test]
    fn config_period_clamps() {
        let c = PublisherConfig {
            max_hz: 0.0,
            ..Default::default()
        };
        assert_eq!(c.period(), Duration::from_millis(250));
        let c = PublisherConfig {
            max_hz: 1e9,
            ..Default::default()
        };
        assert_eq!(c.period(), Duration::from_millis(10));
        assert_eq!(
            PublisherConfig::default().period(),
            Duration::from_millis(250)
        );
    }
}
