//! Flow dispatcher: picks a lane for every new TCP flow. Pure logic, no I/O.

use crate::config::AppIsolation;
use crate::lru::Lru;
use cirquora_core::DispatchPolicy;
use std::fmt;
use std::time::Duration;
use tokio::time::Instant;

/// What the TCP stack knows about a new flow when it asks for a lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowKey {
    /// Destination host name (as the application asked for it) or IP literal.
    pub dst_host_or_ip: String,
    pub dst_port: u16,
    /// Originating application when the platform can tell (process name / bundle id).
    pub src_app: Option<String>,
}

impl FlowKey {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            dst_host_or_ip: host.into(),
            dst_port: port,
            src_app: None,
        }
    }
    pub fn with_app(mut self, app: impl Into<String>) -> Self {
        self.src_app = Some(app.into());
        self
    }
}

/// No lane can take a flow right now (every lane is dead or still starting). Callers must fail
/// the flow (reset it): there is no direct-connection fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoLane;

impl fmt::Display for NoLane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no live Tor lane")
    }
}
impl std::error::Error for NoLane {}

/// A lane that may be handed out. `healthy == false` means `Degraded`: used only when no
/// healthy lane exists (new assignments) but never dropped from a still-valid sticky mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneAvail {
    pub id: u8,
    pub healthy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StickyKey {
    app: Option<String>,
    host: String,
}

/// Application names are attacker-influenced strings in memory terms: bound them.
fn normalize_app(a: &str) -> String {
    let a = a.trim();
    let mut end = a.len().min(256);
    while !a.is_char_boundary(end) {
        end -= 1;
    }
    a[..end].to_string()
}

fn normalize_host(h: &str) -> String {
    h.trim().trim_end_matches('.').to_ascii_lowercase()
}

pub(crate) struct Dispatcher {
    policy: DispatchPolicy,
    cursor: usize,
    isolation: AppIsolation,
    sticky: Lru<StickyKey, u8>,
    /// PerApp mappings (`app -> lane`), small on purpose: choosing a lane scans it.
    apps: Lru<String, u8>,
}

impl Dispatcher {
    pub fn new(policy: DispatchPolicy, capacity: usize, ttl: Duration) -> Self {
        Self {
            policy,
            cursor: 0,
            isolation: AppIsolation::Off,
            sticky: Lru::new(capacity, ttl),
            apps: Lru::new(capacity.min(256), ttl),
        }
    }

    pub fn set_app_isolation(&mut self, i: AppIsolation) {
        self.isolation = i;
    }

    pub fn set_policy(&mut self, p: DispatchPolicy) {
        self.policy = p;
    }

    pub fn sticky_len(&self) -> usize {
        self.sticky.len() + self.apps.len()
    }

    /// `avail` must list only serving lanes, in a stable order (by id).
    pub fn pick(&mut self, now: Instant, flow: &FlowKey, avail: &[LaneAvail]) -> Option<u8> {
        if avail.is_empty() {
            return None;
        }
        let per_app = self.isolation == AppIsolation::PerApp && flow.src_app.is_some();
        if self.policy == DispatchPolicy::RoundRobin && !per_app {
            return Some(self.next_rr(avail));
        }
        if per_app {
            let app = normalize_app(flow.src_app.as_deref().unwrap_or_default());
            if let Some(id) = self.apps.get(&app, now) {
                if avail.iter().any(|a| a.id == id) {
                    return Some(id);
                }
                self.apps.remove(&app); // its lane died: re-pick
            }
            let id = self.least_shared(avail);
            self.apps.insert(app, id, now);
            return Some(id);
        }
        let key = StickyKey {
            app: flow.src_app.as_deref().map(normalize_app),
            host: normalize_host(&flow.dst_host_or_ip),
        };
        if let Some(id) = self.sticky.get(&key, now) {
            if avail.iter().any(|a| a.id == id) {
                return Some(id);
            }
            self.sticky.remove(&key); // its lane died: re-pick
        }
        let id = self.next_rr(avail);
        self.sticky.insert(key, id, now);
        Some(id)
    }

    /// Lane (healthy ones preferred) serving the fewest distinct applications; ties by round robin.
    fn least_shared(&mut self, avail: &[LaneAvail]) -> u8 {
        let healthy: Vec<u8> = avail.iter().filter(|a| a.healthy).map(|a| a.id).collect();
        let set: Vec<u8> = if healthy.is_empty() {
            avail.iter().map(|a| a.id).collect()
        } else {
            healthy
        };
        let mut load: std::collections::HashMap<u8, usize> = set.iter().map(|&i| (i, 0)).collect();
        for (_, lane) in self.apps.values() {
            if let Some(c) = load.get_mut(&lane) {
                *c += 1;
            }
        }
        let min = load.values().copied().min().unwrap_or(0);
        let cands: Vec<u8> = set.into_iter().filter(|i| load[i] == min).collect();
        let id = cands[self.cursor % cands.len()];
        self.cursor = self.cursor.wrapping_add(1);
        id
    }

    fn next_rr(&mut self, avail: &[LaneAvail]) -> u8 {
        let healthy: Vec<u8> = avail.iter().filter(|a| a.healthy).map(|a| a.id).collect();
        let set: Vec<u8> = if healthy.is_empty() {
            avail.iter().map(|a| a.id).collect()
        } else {
            healthy
        };
        let id = set[self.cursor % set.len()];
        self.cursor = self.cursor.wrapping_add(1);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::{HashMap, HashSet};

    fn avail(ids: &[u8]) -> Vec<LaneAvail> {
        ids.iter()
            .map(|&id| LaneAvail { id, healthy: true })
            .collect()
    }

    #[test]
    fn empty_means_no_lane() {
        let mut d = Dispatcher::new(DispatchPolicy::Sticky, 16, Duration::from_secs(60));
        assert_eq!(d.pick(Instant::now(), &FlowKey::new("a", 1), &[]), None);
    }

    #[test]
    fn sticky_keeps_lane_until_it_dies_then_repicks() {
        let now = Instant::now();
        let mut d = Dispatcher::new(DispatchPolicy::Sticky, 16, Duration::from_secs(60));
        let f = FlowKey::new("Example.COM.", 443).with_app("firefox");
        let all = avail(&[0, 1, 2, 3]);
        let first = d.pick(now, &f, &all).unwrap();
        for _ in 0..20 {
            assert_eq!(d.pick(now, &f, &all), Some(first));
        }
        // port does not matter, host case and trailing dot do not matter
        assert_eq!(
            d.pick(
                now,
                &FlowKey::new("example.com", 80).with_app("firefox"),
                &all
            ),
            Some(first)
        );
        // other app: independent mapping
        let other = d
            .pick(now, &FlowKey::new("example.com", 443), &all)
            .unwrap();
        assert_ne!(other, first, "round robin handed out the next lane");
        // lane dies
        let rest: Vec<LaneAvail> = all.iter().copied().filter(|a| a.id != first).collect();
        let again = d.pick(now, &f, &rest).unwrap();
        assert_ne!(again, first);
        assert_eq!(d.pick(now, &f, &all), Some(again), "new mapping sticks");
    }

    #[test]
    fn sticky_ttl_expires() {
        let t0 = Instant::now();
        let mut d = Dispatcher::new(DispatchPolicy::Sticky, 16, Duration::from_secs(10));
        let f = FlowKey::new("a", 1);
        let all = avail(&[0, 1, 2]);
        let first = d.pick(t0, &f, &all).unwrap();
        let _ = d.pick(t0, &FlowKey::new("b", 1), &all);
        // after the TTL the mapping is forgotten and the cursor moved on
        let later = t0 + Duration::from_secs(60);
        let second = d.pick(later, &f, &all).unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn prefers_healthy_for_new_assignments() {
        let mut d = Dispatcher::new(DispatchPolicy::RoundRobin, 16, Duration::from_secs(60));
        let av = vec![
            LaneAvail {
                id: 0,
                healthy: false,
            },
            LaneAvail {
                id: 1,
                healthy: true,
            },
        ];
        for _ in 0..10 {
            assert_eq!(d.pick(Instant::now(), &FlowKey::new("x", 1), &av), Some(1));
        }
        let only_degraded = vec![av[0]];
        assert_eq!(
            d.pick(Instant::now(), &FlowKey::new("x", 1), &only_degraded),
            Some(0)
        );
    }

    #[test]
    fn default_is_sticky_by_app_and_host_without_app_isolation() {
        // Documented default: two apps to two hosts may land on the same lane (no isolation guarantee).
        let now = Instant::now();
        let mut d = Dispatcher::new(DispatchPolicy::Sticky, 64, Duration::from_secs(60));
        let one = avail(&[0]);
        let a = d
            .pick(now, &FlowKey::new("h1", 1).with_app("a"), &one)
            .unwrap();
        let b = d
            .pick(now, &FlowKey::new("h2", 1).with_app("b"), &one)
            .unwrap();
        assert_eq!(a, b);
        // but with spare lanes the same app + host sticks and a different app+host is a new mapping
        let all = avail(&[0, 1, 2, 3]);
        let x = d
            .pick(now, &FlowKey::new("same", 1).with_app("a"), &all)
            .unwrap();
        assert_eq!(
            d.pick(now, &FlowKey::new("same", 2).with_app("a"), &all),
            Some(x)
        );
    }

    #[test]
    fn per_app_isolation_pins_an_app_to_one_lane_and_spreads_apps() {
        let now = Instant::now();
        for policy in [DispatchPolicy::Sticky, DispatchPolicy::RoundRobin] {
            let mut d = Dispatcher::new(policy, 64, Duration::from_secs(60));
            d.set_app_isolation(AppIsolation::PerApp);
            let all = avail(&[0, 1, 2, 3]);
            let mut lane_of = HashMap::new();
            for app in ["firefox", "curl", "ssh", "mail"] {
                let l = d
                    .pick(now, &FlowKey::new("h0", 443).with_app(app), &all)
                    .unwrap();
                lane_of.insert(app, l);
            }
            // four apps, four lanes: nobody shares
            let distinct: HashSet<u8> = lane_of.values().copied().collect();
            assert_eq!(distinct.len(), 4, "{policy:?}");
            // every other host of the same app stays on its lane
            for (app, l) in &lane_of {
                for h in 0..20 {
                    let f = FlowKey::new(format!("host{h}.example"), 443).with_app(*app);
                    assert_eq!(d.pick(now, &f, &all), Some(*l), "{app} {policy:?}");
                }
            }
            // a fifth app must share, but only once all lanes are taken
            assert!(d
                .pick(now, &FlowKey::new("h", 1).with_app("fifth"), &all)
                .is_some());
            // flows without an app keep the policy behaviour
            assert!(d.pick(now, &FlowKey::new("h", 1), &all).is_some());
        }
    }

    #[test]
    fn per_app_repicks_when_its_lane_dies_and_bounds_long_names() {
        let now = Instant::now();
        let mut d = Dispatcher::new(DispatchPolicy::Sticky, 8, Duration::from_secs(60));
        d.set_app_isolation(AppIsolation::PerApp);
        let all = avail(&[0, 1, 2]);
        let f = FlowKey::new("h", 1).with_app("app");
        let l = d.pick(now, &f, &all).unwrap();
        let rest: Vec<LaneAvail> = all.iter().copied().filter(|a| a.id != l).collect();
        assert_ne!(d.pick(now, &f, &rest).unwrap(), l);
        for i in 0..10_000 {
            let _ = d.pick(
                now,
                &FlowKey::new("h", 1).with_app(format!("{}{i}", "x".repeat(10_000))),
                &all,
            );
            assert!(d.sticky_len() <= 8);
        }
    }

    fn rss_kib() -> u64 {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    #[test]
    fn flow_flood_keeps_sticky_table_and_memory_bounded() {
        let now = Instant::now();
        let all = avail(&(0..12).collect::<Vec<u8>>());
        for isolation in [AppIsolation::Off, AppIsolation::PerApp] {
            let mut d = Dispatcher::new(DispatchPolicy::Sticky, 4096, Duration::from_secs(600));
            d.set_app_isolation(isolation);
            for i in 0..20_000 {
                let _ = d.pick(
                    now,
                    &FlowKey::new(format!("w{i}.example"), 443).with_app(format!("a{}", i % 64)),
                    &all,
                );
            }
            let before = rss_kib();
            for i in 0..100_000u32 {
                let f = FlowKey::new(format!("flood{i}.{}", "h".repeat(50)), 443)
                    .with_app(format!("app{}", i % 5000));
                let _ = d.pick(now, &f, &all);
                assert!(d.sticky_len() <= 4096 + 256);
            }
            let grown = rss_kib().saturating_sub(before);
            eprintln!(
                "{isolation:?}: 100k flows, sticky_len {}, rss growth {grown} KiB",
                d.sticky_len()
            );
            assert!(grown < 16 * 1024, "{isolation:?}: RSS grew by {grown} KiB");
        }
    }

    proptest! {
        /// Whatever the live set is, the picked lane is always in it (never a dead one), for
        /// both policies, with sets changing between picks.
        #[test]
        fn never_picks_a_dead_lane(
            sticky in any::<bool>(),
            ops in proptest::collection::vec((0u8..6, proptest::collection::vec(0u8..22, 0..22)), 1..200),
        ) {
            let policy = if sticky { DispatchPolicy::Sticky } else { DispatchPolicy::RoundRobin };
            let mut d = Dispatcher::new(policy, 8, Duration::from_secs(30));
            let now = Instant::now();
            for (h, live) in ops {
                let set: HashSet<u8> = live.iter().copied().collect();
                let mut ids: Vec<u8> = set.iter().copied().collect();
                ids.sort_unstable();
                let av = avail(&ids);
                let f = FlowKey::new(format!("h{h}"), 443);
                match d.pick(now, &f, &av) {
                    None => prop_assert!(ids.is_empty()),
                    Some(id) => prop_assert!(set.contains(&id)),
                }
                prop_assert!(d.sticky_len() <= 8);
            }
        }

        /// Sticky: while the lane set is unchanged, the same (app, host) always gets the same lane.
        #[test]
        fn sticky_is_stable_on_a_fixed_set(n in 1usize..22, hosts in proptest::collection::vec(0u8..40, 1..100)) {
            let ids: Vec<u8> = (0..n as u8).collect();
            let av = avail(&ids);
            let mut d = Dispatcher::new(DispatchPolicy::Sticky, 1000, Duration::from_secs(600));
            let now = Instant::now();
            let mut seen: HashMap<u8, u8> = HashMap::new();
            for h in hosts {
                let id = d.pick(now, &FlowKey::new(format!("h{h}"), 1), &av).unwrap();
                let e = *seen.entry(h).or_insert(id);
                prop_assert_eq!(e, id);
            }
        }

        /// Round robin is exactly fair on a fixed set: k * n picks give every lane k picks.
        #[test]
        fn round_robin_is_fair(n in 1usize..22, k in 1usize..20) {
            let ids: Vec<u8> = (0..n as u8).collect();
            let av = avail(&ids);
            let mut d = Dispatcher::new(DispatchPolicy::RoundRobin, 8, Duration::from_secs(1));
            let mut count: HashMap<u8, usize> = HashMap::new();
            for _ in 0..n * k {
                *count.entry(d.pick(Instant::now(), &FlowKey::new("x", 1), &av).unwrap()).or_default() += 1;
            }
            prop_assert_eq!(count.len(), n);
            prop_assert!(count.values().all(|&c| c == k));
        }
    }
}
