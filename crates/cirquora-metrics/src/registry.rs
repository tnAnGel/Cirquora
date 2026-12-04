//! Lock-free per-endpoint counters, global aggregate, control-plane metadata and snapshots.

use cirquora_core::{ExitInfo, HealthState, ProxyId, ProxyStatus};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use tokio::time::Instant;

#[derive(Default, Debug)]
struct Counters {
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    accepted: AtomicU64,
    errors: AtomicU64,
    active: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CounterSnapshot {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub accepted: u64,
    pub errors: u64,
    pub active_connections: u64,
}

impl Counters {
    fn snapshot(&self) -> CounterSnapshot {
        CounterSnapshot {
            bytes_in: self.bytes_in.load(Relaxed),
            bytes_out: self.bytes_out.load(Relaxed),
            accepted: self.accepted.load(Relaxed),
            errors: self.errors.load(Relaxed),
            active_connections: self.active.load(Relaxed),
        }
    }
}

#[derive(Default, Debug)]
struct Meta {
    state: Option<HealthState>,
    exit: Option<ExitInfo>,
    latency_ms: Option<u32>,
    last_error: Option<String>,
    last_check: Option<i64>,
    ip_changed_at: Option<i64>,
    exit_unique: Option<bool>,
    next_retry_at: Option<i64>,
    running_since: Option<Instant>,
}

#[derive(Default, Debug)]
struct Entry {
    c: Counters,
    meta: Mutex<Meta>,
}

/// Monotonic global totals (survive endpoint removal). Active connections are summed live.
#[derive(Default, Debug)]
struct GlobalCounters {
    /// Bumped on every non-byte mutation (membership, metadata, connection close) so the
    /// publisher can prove "nothing changed" without taking a full snapshot.
    epoch: AtomicU64,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    accepted: AtomicU64,
    errors: AtomicU64,
}

/// Cheap, cloneable, lock-free hot-path handle for one endpoint.
#[derive(Clone, Debug)]
pub struct EndpointMetrics {
    entry: Arc<Entry>,
    global: Arc<GlobalCounters>,
}

/// Decrements the active-connection count when dropped.
#[derive(Debug)]
pub struct ConnGuard {
    entry: Arc<Entry>,
    global: Arc<GlobalCounters>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        dec_sat(&self.entry.c.active);
        self.global.epoch.fetch_add(1, Relaxed);
    }
}

/// Cheap fingerprint of everything that can alter a snapshot except uptime. Two equal stamps
/// mean no endpoint status and no global counter changed in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeStamp {
    epoch: u64,
    bytes_in: u64,
    bytes_out: u64,
    accepted: u64,
    errors: u64,
}

fn dec_sat(a: &AtomicU64) {
    let mut cur = a.load(Relaxed);
    while cur > 0 {
        match a.compare_exchange_weak(cur, cur - 1, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(v) => cur = v,
        }
    }
}

impl EndpointMetrics {
    pub fn add_bytes_in(&self, n: u64) {
        self.entry.c.bytes_in.fetch_add(n, Relaxed);
        self.global.bytes_in.fetch_add(n, Relaxed);
    }
    pub fn add_bytes_out(&self, n: u64) {
        self.entry.c.bytes_out.fetch_add(n, Relaxed);
        self.global.bytes_out.fetch_add(n, Relaxed);
    }
    /// Count an accepted connection and mark it active.
    pub fn connection_opened(&self) {
        self.entry.c.accepted.fetch_add(1, Relaxed);
        self.entry.c.active.fetch_add(1, Relaxed);
        self.global.accepted.fetch_add(1, Relaxed);
    }
    pub fn connection_closed(&self) {
        dec_sat(&self.entry.c.active);
        self.global.epoch.fetch_add(1, Relaxed);
    }
    /// RAII variant: opens now, closes on drop.
    pub fn track_connection(&self) -> ConnGuard {
        self.connection_opened();
        ConnGuard {
            entry: self.entry.clone(),
            global: self.global.clone(),
        }
    }
    pub fn error(&self) {
        self.entry.c.errors.fetch_add(1, Relaxed);
        self.global.errors.fetch_add(1, Relaxed);
        self.global.epoch.fetch_add(1, Relaxed);
    }
    pub fn counters(&self) -> CounterSnapshot {
        self.entry.c.snapshot()
    }
}

/// Aggregate across all endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlobalStats {
    pub endpoints: u32,
    pub serving: u32,
    pub problems: u32,
    pub active_connections: u64,
    pub accepted: u64,
    pub errors: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub in_bps: f64,
    pub out_bps: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Sorted by id.
    pub endpoints: Vec<ProxyStatus>,
    pub global: GlobalStats,
}

#[derive(Default, Debug)]
pub struct MetricsRegistry {
    inner: RwLock<HashMap<ProxyId, Arc<Entry>>>,
    global: Arc<GlobalCounters>,
}

impl MetricsRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn handle(&self, e: Arc<Entry>) -> EndpointMetrics {
        EndpointMetrics {
            entry: e,
            global: self.global.clone(),
        }
    }

    /// Idempotent: returns the existing handle when already registered.
    pub fn register(&self, id: &ProxyId) -> EndpointMetrics {
        let mut m = self.inner.write().unwrap_or_else(|p| p.into_inner());
        let e = m.entry(id.clone()).or_default().clone();
        drop(m);
        self.global.epoch.fetch_add(1, Relaxed);
        self.handle(e)
    }

    pub fn get(&self, id: &ProxyId) -> Option<EndpointMetrics> {
        let e = self.read().get(id).cloned()?;
        Some(self.handle(e))
    }

    pub fn remove(&self, id: &ProxyId) -> bool {
        self.global.epoch.fetch_add(1, Relaxed);
        self.inner
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id)
            .is_some()
    }

    pub fn len(&self) -> usize {
        self.read().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<ProxyId, Arc<Entry>>> {
        self.inner.read().unwrap_or_else(|p| p.into_inner())
    }

    /// Apply `f` to the endpoint's metadata; `f` returns whether anything actually changed. Only
    /// real changes bump the epoch, so a periodic probe that re-writes identical facts does not
    /// defeat the publisher's idle fast path.
    fn with_meta(&self, id: &ProxyId, f: impl FnOnce(&mut Meta) -> bool) {
        let e = self.read().get(id).cloned();
        if let Some(e) = e {
            let changed = f(&mut e.meta.lock().unwrap_or_else(|p| p.into_inner()));
            if changed {
                self.global.epoch.fetch_add(1, Relaxed);
            }
        }
    }

    /// Record a health state change (drives uptime).
    pub fn set_state(&self, id: &ProxyId, state: HealthState) {
        self.with_meta(id, |m| {
            let changed = m.state != Some(state);
            m.state = Some(state);
            if state.is_serving() {
                m.running_since.get_or_insert_with(Instant::now);
            } else {
                m.running_since = None;
            }
            changed
        });
    }

    pub fn set_probe(
        &self,
        id: &ProxyId,
        latency_ms: Option<u32>,
        exit: Option<ExitInfo>,
        last_check_unix: Option<i64>,
    ) {
        self.with_meta(id, |m| {
            let mut changed = m.latency_ms != latency_ms || m.last_check != last_check_unix;
            m.latency_ms = latency_ms;
            if exit.is_some() {
                changed |= m.exit != exit;
                m.exit = exit;
            }
            m.last_check = last_check_unix;
            changed
        });
    }

    /// Record the observed exit IP change time (unix seconds).
    pub fn set_ip_changed_at(&self, id: &ProxyId, at: Option<i64>) {
        self.with_meta(id, |m| std::mem::replace(&mut m.ip_changed_at, at) != at);
    }

    /// `Some(true)` unique in the pool, `Some(false)` measured duplicate, `None` unknown.
    pub fn set_exit_unique(&self, id: &ProxyId, unique: Option<bool>) {
        self.with_meta(id, |m| {
            std::mem::replace(&mut m.exit_unique, unique) != unique
        });
    }

    /// Unix seconds of the next automatic restart attempt (`None`: none planned).
    pub fn set_next_retry(&self, id: &ProxyId, at: Option<i64>) {
        self.with_meta(id, |m| {
            let changed = m.next_retry_at != at;
            m.next_retry_at = at;
            changed
        });
    }

    pub fn set_last_error(&self, id: &ProxyId, err: Option<String>) {
        self.with_meta(id, |m| {
            let changed = m.last_error != err;
            m.last_error = err;
            changed
        });
    }

    /// O(1) fingerprint of the registry; see [`ChangeStamp`].
    pub fn change_stamp(&self) -> ChangeStamp {
        ChangeStamp {
            epoch: self.global.epoch.load(Relaxed),
            bytes_in: self.global.bytes_in.load(Relaxed),
            bytes_out: self.global.bytes_out.load(Relaxed),
            accepted: self.global.accepted.load(Relaxed),
            errors: self.global.errors.load(Relaxed),
        }
    }

    fn status_of(id: &ProxyId, e: &Entry, now: Instant) -> ProxyStatus {
        let c = e.c.snapshot();
        let m = e.meta.lock().unwrap_or_else(|p| p.into_inner());
        ProxyStatus {
            id: id.clone(),
            state: m.state.unwrap_or(HealthState::Stopped),
            exit: m.exit.clone(),
            latency_ms: m.latency_ms,
            uptime_secs: m
                .running_since
                .map(|s| now.saturating_duration_since(s).as_secs())
                .unwrap_or(0),
            active_connections: c.active_connections.min(u32::MAX as u64) as u32,
            bytes_in: c.bytes_in,
            bytes_out: c.bytes_out,
            last_error: m.last_error.clone(),
            last_check: m.last_check,
            ip_changed_at: m.ip_changed_at,
            exit_unique: m.exit_unique,
            next_retry_at: m.next_retry_at,
        }
    }

    /// Consistent-enough point-in-time view (counters are read independently).
    pub fn snapshot(&self) -> Snapshot {
        let now = Instant::now();
        let entries: Vec<(ProxyId, Arc<Entry>)> = self
            .read()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut endpoints: Vec<ProxyStatus> = entries
            .iter()
            .map(|(id, e)| Self::status_of(id, e, now))
            .collect();
        endpoints.sort_by(|a, b| a.id.cmp(&b.id));
        let mut g = GlobalStats {
            endpoints: endpoints.len() as u32,
            accepted: self.global.accepted.load(Relaxed),
            errors: self.global.errors.load(Relaxed),
            bytes_in: self.global.bytes_in.load(Relaxed),
            bytes_out: self.global.bytes_out.load(Relaxed),
            ..Default::default()
        };
        for s in &endpoints {
            g.active_connections += s.active_connections as u64;
            g.serving += s.state.is_serving() as u32;
            g.problems += s.state.is_problem() as u32;
        }
        Snapshot {
            endpoints,
            global: g,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> ProxyId {
        ProxyId::from(s)
    }

    #[test]
    fn counters_and_global_aggregate() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        let b = r.register(&id("b"));
        a.add_bytes_in(10);
        a.add_bytes_out(20);
        b.add_bytes_in(5);
        a.connection_opened();
        b.connection_opened();
        b.connection_opened();
        b.connection_closed();
        a.error();
        let s = r.snapshot();
        assert_eq!(s.endpoints.len(), 2);
        assert_eq!(s.endpoints[0].bytes_in, 10);
        assert_eq!(s.endpoints[1].active_connections, 1);
        assert_eq!(s.global.bytes_in, 15);
        assert_eq!(s.global.bytes_out, 20);
        assert_eq!(s.global.active_connections, 2);
        assert_eq!(s.global.accepted, 3);
        assert_eq!(s.global.errors, 1);
    }

    #[test]
    fn close_never_underflows() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        a.connection_closed();
        a.connection_closed();
        assert_eq!(a.counters().active_connections, 0);
    }

    #[test]
    fn guard_tracks_connection() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        {
            let _g1 = a.track_connection();
            let _g2 = a.track_connection();
            assert_eq!(a.counters().active_connections, 2);
        }
        assert_eq!(a.counters().active_connections, 0);
        assert_eq!(a.counters().accepted, 2);
    }

    #[test]
    fn register_is_idempotent_and_remove_keeps_global_totals() {
        let r = MetricsRegistry::new();
        let a = r.register(&id("a"));
        a.add_bytes_in(7);
        let a2 = r.register(&id("a"));
        assert_eq!(a2.counters().bytes_in, 7);
        assert_eq!(r.len(), 1);
        assert!(r.remove(&id("a")));
        assert!(!r.remove(&id("a")));
        let s = r.snapshot();
        assert!(s.endpoints.is_empty());
        assert_eq!(s.global.bytes_in, 7);
        // stale handle keeps working without panicking
        a.add_bytes_in(1);
    }

    #[test]
    fn concurrent_increments_are_exact() {
        let r = Arc::new(MetricsRegistry::new());
        let h = r.register(&id("a"));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let h = h.clone();
                std::thread::spawn(move || {
                    for _ in 0..10_000 {
                        h.add_bytes_in(1);
                        h.add_bytes_out(2);
                        let _g = h.track_connection();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let c = h.counters();
        assert_eq!(c.bytes_in, 80_000);
        assert_eq!(c.bytes_out, 160_000);
        assert_eq!(c.accepted, 80_000);
        assert_eq!(c.active_connections, 0);
        assert_eq!(r.snapshot().global.bytes_in, 80_000);
    }

    #[tokio::test(start_paused = true)]
    async fn meta_state_uptime_and_problems() {
        let r = MetricsRegistry::new();
        let a = id("a");
        r.register(&a);
        r.set_state(&a, HealthState::Healthy);
        r.set_probe(&a, Some(42), None, Some(1_700_000_000));
        r.set_last_error(&a, Some("x".into()));
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        let s = r.snapshot();
        let st = &s.endpoints[0];
        assert_eq!(st.state, HealthState::Healthy);
        assert_eq!(st.latency_ms, Some(42));
        assert_eq!(st.uptime_secs, 90);
        assert_eq!(st.last_check, Some(1_700_000_000));
        assert_eq!(s.global.serving, 1);
        r.set_state(&a, HealthState::Failed);
        let s = r.snapshot();
        assert_eq!(s.endpoints[0].uptime_secs, 0);
        assert_eq!(s.global.problems, 1);
        assert_eq!(s.global.serving, 0);
    }

    #[test]
    fn meta_on_unknown_id_is_noop() {
        let r = MetricsRegistry::new();
        r.set_state(&id("nope"), HealthState::Healthy);
        assert!(r.is_empty());
        assert!(r.get(&id("nope")).is_none());
    }
}
