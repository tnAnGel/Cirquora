//! Registry of observed exit IPs of *serving* endpoints (`exit IP -> endpoints`).
//!
//! Tor does not guarantee distinct exits, so uniqueness inside the pool is enforced here,
//! best-effort, from **measured** probes only. The registry is bounded by the number of
//! endpoints (at most one entry per endpoint) and an endpoint's entry is removed as soon as it
//! stops serving.
//!
//! Conflict rule (deterministic, so two endpoints never both back off for the same collision):
//! a *movable* endpoint (`unique_exit` and not sticky) has a conflict when another endpoint
//! with the same exit IP is either not movable (it will not yield) or registered earlier.

use cirquora_core::ProxyId;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    ip: IpAddr,
    /// Registration order of the *current* IP (older wins a tie).
    seq: u64,
    /// May this endpoint be rotated away from a duplicate?
    movable: bool,
}

#[derive(Default, Debug)]
pub struct ExitPool {
    seq: u64,
    eps: HashMap<ProxyId, Entry>,
    /// Index `exit IP -> endpoints using it`, kept in lock-step with `eps`, so duplicate checks
    /// cost O(endpoints sharing that IP) (normally 1-2) instead of O(all endpoints).
    by_ip: HashMap<IpAddr, Vec<ProxyId>>,
    /// IPs whose group membership changed since the last [`ExitPool::take_dirty_uniqueness`].
    dirty: HashSet<IpAddr>,
}

/// What `observe` found out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// First observation for this endpoint.
    New,
    /// Same IP as before.
    Same,
    /// The exit IP differs from the previous one.
    Changed { from: IpAddr },
}

impl ExitPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.eps.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.eps.is_empty()
    }

    pub fn ip_of(&self, id: &ProxyId) -> Option<IpAddr> {
        self.eps.get(id).map(|e| e.ip)
    }

    fn index_add(&mut self, id: &ProxyId, ip: IpAddr) {
        self.by_ip.entry(ip).or_default().push(id.clone());
        self.dirty.insert(ip);
    }

    fn index_remove(&mut self, id: &ProxyId, ip: IpAddr) {
        if let Some(v) = self.by_ip.get_mut(&ip) {
            v.retain(|k| k != id);
            if v.is_empty() {
                self.by_ip.remove(&ip);
            }
        }
        self.dirty.insert(ip);
    }

    /// Record the exit IP measured for `id`.
    pub fn observe(&mut self, id: &ProxyId, ip: IpAddr, movable: bool) -> Observed {
        match self.eps.get_mut(id) {
            Some(e) if e.ip == ip => {
                e.movable = movable;
                Observed::Same
            }
            Some(e) => {
                let from = e.ip;
                self.seq += 1;
                *e = Entry {
                    ip,
                    seq: self.seq,
                    movable,
                };
                self.index_remove(id, from);
                self.index_add(id, ip);
                Observed::Changed { from }
            }
            None => {
                self.seq += 1;
                self.eps.insert(
                    id.clone(),
                    Entry {
                        ip,
                        seq: self.seq,
                        movable,
                    },
                );
                self.index_add(id, ip);
                Observed::New
            }
        }
    }

    /// Endpoint stopped / deleted: forget its exit.
    pub fn remove(&mut self, id: &ProxyId) -> bool {
        match self.eps.remove(id) {
            Some(e) => {
                self.index_remove(id, e.ip);
                true
            }
            None => false,
        }
    }

    /// Does `id` share its exit IP with at least one other registered endpoint?
    pub fn shares_exit(&self, id: &ProxyId) -> bool {
        match self.eps.get(id) {
            Some(me) => self.by_ip.get(&me.ip).is_some_and(|g| g.len() > 1),
            None => false,
        }
    }

    /// Measured uniqueness for display: `None` when `id` has no known exit.
    pub fn is_unique(&self, id: &ProxyId) -> Option<bool> {
        self.eps.contains_key(id).then(|| !self.shares_exit(id))
    }

    /// Must `id` rotate to resolve a duplicate? (see module docs)
    pub fn must_yield(&self, id: &ProxyId) -> bool {
        let Some(me) = self.eps.get(id) else {
            return false;
        };
        if !me.movable {
            return false;
        }
        self.by_ip.get(&me.ip).is_some_and(|g| {
            g.iter().any(|k| {
                k != id
                    && self
                        .eps
                        .get(k)
                        .is_some_and(|e| !e.movable || e.seq < me.seq)
            })
        })
    }

    /// `(id, unique)` for every registered endpoint.
    pub fn uniqueness(&self) -> Vec<(ProxyId, bool)> {
        self.by_ip
            .values()
            .flat_map(|g| g.iter().map(move |k| (k.clone(), g.len() == 1)))
            .collect()
    }

    /// `(id, unique)` only for endpoints on IPs whose membership changed since the last call
    /// (cost proportional to the change, not to the pool size), and clear the change set.
    /// Endpoints on an IP that just became empty have no entry; their owner clears them itself.
    pub fn take_dirty_uniqueness(&mut self) -> Vec<(ProxyId, bool)> {
        let dirty = std::mem::take(&mut self.dirty);
        let mut out = Vec::new();
        for ip in dirty {
            if let Some(g) = self.by_ip.get(&ip) {
                let unique = g.len() == 1;
                out.extend(g.iter().map(|k| (k.clone(), unique)));
            }
        }
        out
    }

    /// Number of distinct exit IPs currently in use.
    pub fn distinct(&self) -> usize {
        self.by_ip.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> ProxyId {
        ProxyId::from(s)
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn older_endpoint_wins_and_newer_yields() {
        let mut p = ExitPool::new();
        assert_eq!(p.observe(&id("a"), ip("1.1.1.1"), true), Observed::New);
        p.observe(&id("b"), ip("1.1.1.1"), true);
        assert!(!p.must_yield(&id("a")));
        assert!(p.must_yield(&id("b")));
        assert_eq!(p.is_unique(&id("a")), Some(false));
        assert_eq!(p.distinct(), 1);
        // b moves away: both become unique and nobody must yield.
        assert_eq!(
            p.observe(&id("b"), ip("2.2.2.2"), true),
            Observed::Changed {
                from: ip("1.1.1.1")
            }
        );
        assert!(!p.must_yield(&id("b")));
        assert_eq!(p.is_unique(&id("a")), Some(true));
        assert_eq!(p.is_unique(&id("b")), Some(true));
        assert_eq!(p.observe(&id("b"), ip("2.2.2.2"), true), Observed::Same);
    }

    #[test]
    fn non_movable_never_yields_and_others_yield_to_it() {
        let mut p = ExitPool::new();
        p.observe(&id("movable"), ip("1.1.1.1"), true);
        p.observe(&id("sticky"), ip("1.1.1.1"), false); // registered later but will not yield
        assert!(p.must_yield(&id("movable")));
        assert!(!p.must_yield(&id("sticky")));
        // two sticky endpoints: honest duplicate, nobody rotates
        p.observe(&id("sticky2"), ip("3.3.3.3"), false);
        p.observe(&id("sticky"), ip("3.3.3.3"), false);
        assert!(!p.must_yield(&id("sticky")) && !p.must_yield(&id("sticky2")));
        assert_eq!(p.is_unique(&id("sticky")), Some(false));
    }

    #[test]
    fn removal_frees_the_ip_and_unknown_is_none() {
        let mut p = ExitPool::new();
        p.observe(&id("a"), ip("1.1.1.1"), true);
        p.observe(&id("b"), ip("1.1.1.1"), true);
        assert!(p.remove(&id("a")));
        assert!(!p.remove(&id("a")));
        assert_eq!(p.is_unique(&id("b")), Some(true));
        assert_eq!(p.is_unique(&id("a")), None);
        assert!(!p.must_yield(&id("a")));
        p.remove(&id("b"));
        assert!(p.is_empty());
    }

    #[test]
    fn index_stays_consistent_with_entries_and_dirty_set_is_minimal() {
        let mut p = ExitPool::new();
        for i in 0..200u32 {
            p.observe(
                &id(&format!("e{i}")),
                IpAddr::from([10, 0, 0, i as u8]),
                true,
            );
        }
        assert_eq!(p.take_dirty_uniqueness().len(), 200);
        assert!(p.take_dirty_uniqueness().is_empty());
        // one endpoint collides: only the two members of the affected IPs are reported
        p.observe(&id("e5"), ip("10.0.0.9"), true);
        let mut d = p.take_dirty_uniqueness();
        d.sort();
        assert_eq!(d, vec![(id("e5"), false), (id("e9"), false)]);
        assert_eq!(p.distinct(), 199);
        // the IP e5 left (now empty) is reported without members; removal of e9 frees e5
        p.remove(&id("e9"));
        assert_eq!(p.take_dirty_uniqueness(), vec![(id("e5"), true)]);
        assert_eq!(p.uniqueness().len(), 199);
        for i in 0..200u32 {
            p.remove(&id(&format!("e{i}")));
        }
        assert!(p.is_empty() && p.distinct() == 0 && p.by_ip.is_empty());
    }

    /// Measure only (`cargo test -p cirquora-daemon --release --lib pool::tests::bench -- --ignored
    /// --nocapture`): per-probe pool work at N endpoints, full snapshot (the old `publish_unique`)
    /// versus the indexed delta.
    #[test]
    #[ignore = "benchmark, prints timings"]
    fn bench_probe_cost_full_snapshot_vs_indexed_delta() {
        for n in [100u32, 1000, 5000] {
            let mut p = ExitPool::new();
            for i in 0..n {
                p.observe(
                    &id(&format!("e{i}")),
                    IpAddr::from([10, (i >> 16) as u8, (i >> 8) as u8, i as u8]),
                    true,
                );
            }
            let _ = p.take_dirty_uniqueness();
            let probes = 2000u32;
            let t = std::time::Instant::now();
            let mut sink = 0usize;
            for k in 0..probes {
                let who = id(&format!("e{}", k % n));
                p.observe(&who, IpAddr::from([10, (k >> 8) as u8, 7, k as u8]), true);
                sink += p.must_yield(&who) as usize;
                sink += p.uniqueness().len();
            }
            let full = t.elapsed();
            let _ = p.take_dirty_uniqueness();
            let t = std::time::Instant::now();
            for k in 0..probes {
                let who = id(&format!("e{}", k % n));
                p.observe(&who, IpAddr::from([10, (k >> 8) as u8, 9, k as u8]), true);
                sink += p.must_yield(&who) as usize;
                sink += p.take_dirty_uniqueness().len();
            }
            let delta = t.elapsed();
            println!(
                "N={n:5}: full snapshot {:8.2} us/probe, indexed delta {:6.2} us/probe (sink {sink})",
                full.as_secs_f64() * 1e6 / probes as f64,
                delta.as_secs_f64() * 1e6 / probes as f64
            );
        }
    }

    #[test]
    fn bounded_by_endpoint_count() {
        let mut p = ExitPool::new();
        for round in 0..1000u32 {
            for e in 0..5 {
                p.observe(
                    &id(&format!("e{e}")),
                    IpAddr::from([10, 0, (round >> 8) as u8, (round + e) as u8]),
                    true,
                );
            }
        }
        assert_eq!(p.len(), 5);
    }
}
