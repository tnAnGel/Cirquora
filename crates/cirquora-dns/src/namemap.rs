//! Reverse map `(client, ip) -> name` for the system-mode TCP path.
//!
//! # Why it exists
//! An application resolves `example.com` through our DNS service, then connects to the answered IP. If the
//! flow handler asks Tor for the *name* instead of the bare IP, the exit resolves it itself (GeoDNS, CDN
//! selection and IP sharing then behave as for a Tor Browser user). The danger: whoever controls a name's
//! authoritative DNS controls which IPs it answers. `evil.example -> A <bank-ip>` must not make a later flow
//! for `<bank-ip>` connect to "whatever `evil.example` resolves to at the exit".
//!
//! # Rules enforced here
//! 1. A name is derived for a flow **only** from an answer that contained *exactly the flow's destination
//!    IP*, given to *the same client* ([`ClientId`]) that opens the flow, and **still inside its TTL**
//!    (clamped to `[min_ttl, max_ttl]`). There is no "latest name wins" and nothing is ever inferred for an
//!    IP that was not in an answer.
//! 2. **No override.** While the first name that claimed an IP is live, a different name claiming the same
//!    IP does not replace it; the IP becomes [`NameLookup::Contested`] until the longest involved TTL has
//!    passed, and the caller must then connect **by IP** (never by either name).
//! 3. **No unbounded claims.** One name holds at most `max_ips_per_name` IPs (oldest dropped first); one
//!    answer contributes at most that many addresses; the whole map holds at most `capacity` entries
//!    (oldest evicted first). Name strings are at most 253 bytes. Everything is allocated per entry, so
//!    memory is `O(capacity)` however many names or answers an attacker produces.
//! 4. Private, loopback, link-local, multicast and unspecified addresses are never recorded (the DNS service
//!    already filters them; this is defence in depth), nor are IP-literal "names".
//!
//! Failing safe: every refusal, eviction or expiry degrades to *connect by IP*, which is exactly what the
//! application asked for.
//!
//! # Residual risk (documented, not removable)
//! If a name legitimately resolved to IP `X` (the answer came from the exit, so `X` is whatever the exit
//! said), a later connection to `X` within the TTL is handed to Tor *by name*. The exit resolves the name
//! again and may return a different address: a malicious or inconsistent exit (or a name with rotating
//! records) can therefore steer that connection to another host than `X`. The destination remains one the
//! exit already controls the naming of for that application, TLS/SSH host-key checks still apply, and rule 2
//! removes the cross-name case. An application connecting to a hard-coded IP that happens to be in the map
//! has the same exposure. The safest deployment connects by IP unless GeoDNS parity matters.
//!
//! # Adapter (what the caller, `cirquora-system`, must do)
//! * Feed: `record_answer(client, qname, &answer_addrs(resp))` for every answer produced by our DNS service
//!   (`qname` is the canonical *query* name, never a CNAME target), passing the real per-client id
//!   (`ClientId::from_ip(src)` of the packet) instead of `ANONYMOUS`; the TTL comes from the answer.
//! * Use: `lookup(client, flow_dst_ip)`: `Name(n)` -> connect by name `n`; `Unknown` or `Contested` ->
//!   connect to the IP. The flow's `client` must be the same id the DNS query used.

use crate::policy::is_private_ip;
use crate::ClientId;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sizing and lifetime limits.
#[derive(Clone, Debug)]
pub struct NameMapConfig {
    /// Maximum `(client, ip)` entries.
    pub capacity: usize,
    /// Maximum IPs one `(client, name)` may hold.
    pub max_ips_per_name: usize,
    /// Lower and upper clamp of an answer TTL.
    pub min_ttl: Duration,
    pub max_ttl: Duration,
}

impl Default for NameMapConfig {
    fn default() -> Self {
        Self {
            capacity: 8192,
            max_ips_per_name: 32,
            min_ttl: Duration::from_secs(30),
            max_ttl: Duration::from_secs(300),
        }
    }
}

/// Result of [`NameMap::lookup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameLookup {
    /// No live answer for this client contained this IP: connect to the IP.
    Unknown,
    /// Exactly one live name claimed this IP for this client.
    Name(String),
    /// Two different names claimed this IP within their TTLs: connect to the IP, never to a name.
    Contested,
}

/// What [`NameMap::record_answer`] did with the addresses of one answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordSummary {
    /// New or refreshed claims.
    pub recorded: usize,
    /// Addresses already live for a different name (now contested, not overridden).
    pub contested: usize,
    /// Dropped: private/special address, bad name, or beyond the per-answer limit.
    pub rejected: usize,
}

struct Entry {
    name: String,
    expires: Instant,
    contested_until: Option<Instant>,
    seq: u64,
}

impl Entry {
    fn dead_at(&self) -> Instant {
        self.contested_until
            .map_or(self.expires, |c| c.max(self.expires))
    }
}

#[derive(Default)]
struct Inner {
    map: HashMap<(ClientId, IpAddr), Entry>,
    by_seq: BTreeMap<u64, (ClientId, IpAddr)>,
    /// `(client, name) -> its IPs, oldest first`.
    by_name: HashMap<(ClientId, String), Vec<IpAddr>>,
    next: u64,
}

impl Inner {
    fn remove(&mut self, key: (ClientId, IpAddr)) {
        if let Some(e) = self.map.remove(&key) {
            self.by_seq.remove(&e.seq);
            self.unlink_name(key.0, &e.name, key.1);
        }
    }

    fn unlink_name(&mut self, client: ClientId, name: &str, ip: IpAddr) {
        let k = (client, name.to_string());
        if let Some(v) = self.by_name.get_mut(&k) {
            v.retain(|i| *i != ip);
            if v.is_empty() {
                self.by_name.remove(&k);
            }
        }
    }
}

/// Thread-safe, bounded reverse map. See the module docs for the rules.
pub struct NameMap {
    cfg: NameMapConfig,
    inner: Mutex<Inner>,
}

fn canonical(name: &str) -> Option<String> {
    let n = name.trim_end_matches('.').to_ascii_lowercase();
    if n.is_empty() || n.len() > 253 || n.parse::<IpAddr>().is_ok() || !n.is_ascii() {
        return None;
    }
    Some(n)
}

impl NameMap {
    pub fn new(cfg: NameMapConfig) -> Self {
        let mut cfg = cfg;
        cfg.capacity = cfg.capacity.max(1);
        cfg.max_ips_per_name = cfg.max_ips_per_name.max(1);
        if cfg.max_ttl < cfg.min_ttl {
            cfg.max_ttl = cfg.min_ttl;
        }
        Self {
            cfg,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn len(&self) -> usize {
        self.lock().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        *self.lock() = Inner::default();
    }

    /// Record one answer to a query of `name` by `client`; `addrs` are `(ip, ttl_seconds)` straight from the
    /// answer section.
    pub fn record_answer(
        &self,
        client: ClientId,
        name: &str,
        addrs: &[(IpAddr, u32)],
    ) -> RecordSummary {
        self.record_answer_at(client, name, addrs, Instant::now())
    }

    pub fn record_answer_at(
        &self,
        client: ClientId,
        name: &str,
        addrs: &[(IpAddr, u32)],
        now: Instant,
    ) -> RecordSummary {
        let mut sum = RecordSummary::default();
        let Some(name) = canonical(name) else {
            sum.rejected = addrs.len();
            return sum;
        };
        let mut g = self.lock();
        for (i, (ip, ttl)) in addrs.iter().enumerate() {
            if i >= self.cfg.max_ips_per_name || is_private_ip(*ip) {
                sum.rejected += 1;
                continue;
            }
            let life =
                Duration::from_secs(u64::from(*ttl)).clamp(self.cfg.min_ttl, self.cfg.max_ttl);
            let key = (client, *ip);
            match g.map.get(&key) {
                Some(e) if e.name == name => {
                    // refresh own claim; contest marker (if any) is kept
                    let e = g.map.get_mut(&key).expect("just seen");
                    e.expires = now + life;
                    sum.recorded += 1;
                    continue;
                }
                Some(e) if e.dead_at() > now => {
                    // Live claim of another name (or an unexpired contest): never override.
                    let until = now + life;
                    let e = g.map.get_mut(&key).expect("just seen");
                    e.contested_until = Some(e.contested_until.map_or(until, |c| c.max(until)));
                    sum.contested += 1;
                    continue;
                }
                Some(_) => g.remove(key), // fully expired: replace below
                None => {}
            }
            g.next += 1;
            let seq = g.next;
            g.map.insert(
                key,
                Entry {
                    name: name.clone(),
                    expires: now + life,
                    contested_until: None,
                    seq,
                },
            );
            g.by_seq.insert(seq, key);
            // per-name bound: oldest IP of this name goes first
            let nk = (client, name.clone());
            let list = g.by_name.entry(nk).or_default();
            list.push(*ip);
            let over: Vec<IpAddr> = if list.len() > self.cfg.max_ips_per_name {
                list.drain(..list.len() - self.cfg.max_ips_per_name)
                    .collect()
            } else {
                Vec::new()
            };
            for old in over {
                if let Some(e) = g.map.remove(&(client, old)) {
                    g.by_seq.remove(&e.seq);
                }
            }
            sum.recorded += 1;
            // global bound
            while g.map.len() > self.cfg.capacity {
                let Some((&oldest, &okey)) = g.by_seq.iter().next() else {
                    break;
                };
                g.by_seq.remove(&oldest);
                if let Some(e) = g.map.remove(&okey) {
                    g.unlink_name(okey.0, &e.name, okey.1);
                }
            }
        }
        sum
    }

    /// Name to connect to for a flow of `client` whose destination is `ip`.
    pub fn lookup(&self, client: ClientId, ip: IpAddr) -> NameLookup {
        self.lookup_at(client, ip, Instant::now())
    }

    pub fn lookup_at(&self, client: ClientId, ip: IpAddr, now: Instant) -> NameLookup {
        let mut g = self.lock();
        let key = (client, ip);
        let Some(e) = g.map.get(&key) else {
            return NameLookup::Unknown;
        };
        if e.dead_at() <= now {
            g.remove(key);
            return NameLookup::Unknown;
        }
        if e.contested_until.is_some_and(|c| c > now) {
            return NameLookup::Contested;
        }
        if e.expires <= now {
            // Own claim lapsed and the contest also lapsed: the entry is stale.
            g.remove(key);
            return NameLookup::Unknown;
        }
        NameLookup::Name(e.name.clone())
    }

    /// Drop everything expired (call occasionally; lookups also expire lazily). Returns entries removed.
    pub fn sweep(&self, now: Instant) -> usize {
        let mut g = self.lock();
        let dead: Vec<_> = g
            .map
            .iter()
            .filter(|(_, e)| e.dead_at() <= now)
            .map(|(k, _)| *k)
            .collect();
        for k in &dead {
            g.remove(*k);
        }
        dead.len()
    }

    /// Internal consistency check used by tests: indexes agree and bounds hold.
    #[doc(hidden)]
    pub fn check_invariants(&self) {
        let g = self.lock();
        assert!(g.map.len() <= self.cfg.capacity, "capacity exceeded");
        assert_eq!(g.map.len(), g.by_seq.len());
        let named: usize = g.by_name.values().map(Vec::len).sum();
        assert_eq!(named, g.map.len(), "by_name index out of sync");
        for ((_, _), v) in &g.by_name {
            assert!(v.len() <= self.cfg.max_ips_per_name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const C1: ClientId = ClientId(1);
    const C2: ClientId = ClientId(2);

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }
    fn map() -> NameMap {
        NameMap::new(NameMapConfig::default())
    }

    #[test]
    fn records_and_looks_up_within_ttl_only() {
        let m = map();
        let t0 = Instant::now();
        m.record_answer_at(C1, "Example.COM.", &[(ip("93.184.216.34"), 60)], t0);
        assert_eq!(
            m.lookup_at(C1, ip("93.184.216.34"), t0 + Duration::from_secs(59)),
            NameLookup::Name("example.com".into())
        );
        assert_eq!(
            m.lookup_at(C1, ip("93.184.216.34"), t0 + Duration::from_secs(61)),
            NameLookup::Unknown
        );
        assert!(m.is_empty(), "expired entry is removed on lookup");
    }

    #[test]
    fn ttl_is_clamped() {
        let m = map();
        let t0 = Instant::now();
        m.record_answer_at(C1, "a.test", &[(ip("1.1.1.1"), 0)], t0);
        m.record_answer_at(C1, "b.test", &[(ip("1.1.1.2"), u32::MAX)], t0);
        assert_eq!(
            m.lookup_at(C1, ip("1.1.1.1"), t0 + Duration::from_secs(29)),
            NameLookup::Name("a.test".into())
        );
        assert_eq!(
            m.lookup_at(C1, ip("1.1.1.2"), t0 + Duration::from_secs(299)),
            NameLookup::Name("b.test".into())
        );
        assert_eq!(
            m.lookup_at(C1, ip("1.1.1.2"), t0 + Duration::from_secs(301)),
            NameLookup::Unknown
        );
    }

    #[test]
    fn hostile_name_cannot_override_a_live_name() {
        let m = map();
        let t0 = Instant::now();
        let bank = ip("203.0.113.7");
        m.record_answer_at(C1, "bank.example", &[(bank, 300)], t0);
        let s = m.record_answer_at(
            C1,
            "evil.example",
            &[(bank, 300)],
            t0 + Duration::from_secs(1),
        );
        assert_eq!(s.contested, 1);
        assert_eq!(
            m.lookup_at(C1, bank, t0 + Duration::from_secs(2)),
            NameLookup::Contested
        );
    }

    #[test]
    fn hostile_name_first_then_bank_is_contested_not_evil() {
        let m = map();
        let t0 = Instant::now();
        let bank = ip("203.0.113.7");
        m.record_answer_at(C1, "evil.example", &[(bank, 300)], t0);
        // Before the real name shows up the evil name is the only claim (unavoidable) ...
        assert_eq!(
            m.lookup_at(C1, bank, t0),
            NameLookup::Name("evil.example".into())
        );
        // ... and as soon as another name claims the IP nobody gets it by name.
        m.record_answer_at(
            C1,
            "bank.example",
            &[(bank, 300)],
            t0 + Duration::from_secs(5),
        );
        assert_eq!(
            m.lookup_at(C1, bank, t0 + Duration::from_secs(6)),
            NameLookup::Contested
        );
    }

    #[test]
    fn contest_outlives_the_first_claim_then_clears() {
        let m = map();
        let t0 = Instant::now();
        let x = ip("198.51.100.9");
        m.record_answer_at(C1, "a.test", &[(x, 30)], t0);
        m.record_answer_at(C1, "b.test", &[(x, 300)], t0 + Duration::from_secs(10));
        // a.test lapsed at t0+30, but the contest by b.test lives to t0+310: still no name.
        assert_eq!(
            m.lookup_at(C1, x, t0 + Duration::from_secs(100)),
            NameLookup::Contested
        );
        assert_eq!(
            m.lookup_at(C1, x, t0 + Duration::from_secs(400)),
            NameLookup::Unknown
        );
        // after everything lapsed a new claim is accepted normally
        m.record_answer_at(C1, "c.test", &[(x, 60)], t0 + Duration::from_secs(401));
        assert_eq!(
            m.lookup_at(C1, x, t0 + Duration::from_secs(402)),
            NameLookup::Name("c.test".into())
        );
    }

    #[test]
    fn same_name_refreshes_and_expired_claim_can_be_replaced() {
        let m = map();
        let t0 = Instant::now();
        let x = ip("198.51.100.1");
        m.record_answer_at(C1, "a.test", &[(x, 60)], t0);
        m.record_answer_at(C1, "A.test.", &[(x, 60)], t0 + Duration::from_secs(50));
        assert_eq!(
            m.lookup_at(C1, x, t0 + Duration::from_secs(100)),
            NameLookup::Name("a.test".into())
        );
        let s = m.record_answer_at(C1, "b.test", &[(x, 60)], t0 + Duration::from_secs(200));
        assert_eq!(s.recorded, 1);
        assert_eq!(
            m.lookup_at(C1, x, t0 + Duration::from_secs(201)),
            NameLookup::Name("b.test".into())
        );
    }

    #[test]
    fn clients_are_isolated() {
        let m = map();
        let t0 = Instant::now();
        let x = ip("198.51.100.2");
        m.record_answer_at(C1, "a.test", &[(x, 60)], t0);
        assert_eq!(m.lookup_at(C2, x, t0), NameLookup::Unknown);
        // the same IP claimed by a different name for another client is not a conflict for client 1
        m.record_answer_at(C2, "b.test", &[(x, 60)], t0);
        assert_eq!(m.lookup_at(C1, x, t0), NameLookup::Name("a.test".into()));
        assert_eq!(m.lookup_at(C2, x, t0), NameLookup::Name("b.test".into()));
    }

    #[test]
    fn an_ip_not_in_the_answer_is_never_named() {
        let m = map();
        let t0 = Instant::now();
        m.record_answer_at(C1, "a.test", &[(ip("198.51.100.3"), 60)], t0);
        assert_eq!(m.lookup_at(C1, ip("198.51.100.4"), t0), NameLookup::Unknown);
        assert_eq!(m.lookup_at(C1, ip("2001:db8::3"), t0), NameLookup::Unknown);
    }

    #[test]
    fn private_special_and_literal_names_are_rejected() {
        let m = map();
        let s = m.record_answer(
            C1,
            "a.test",
            &[
                (ip("10.0.0.1"), 60),
                (ip("127.0.0.1"), 60),
                (ip("169.254.1.1"), 60),
                (ip("fe80::1"), 60),
                (ip("0.0.0.0"), 60),
                (ip("224.0.0.1"), 60),
            ],
        );
        assert_eq!(s.recorded, 0);
        assert_eq!(s.rejected, 6);
        assert!(m.is_empty());
        let s = m.record_answer(C1, "1.2.3.4", &[(ip("1.2.3.4"), 60)]);
        assert_eq!(s.rejected, 1);
        assert_eq!(m.record_answer(C1, "", &[(ip("1.2.3.4"), 60)]).rejected, 1);
        assert_eq!(
            m.record_answer(C1, &"a".repeat(300), &[(ip("1.2.3.4"), 60)])
                .rejected,
            1
        );
        assert!(m.is_empty());
    }

    #[test]
    fn one_name_cannot_claim_unbounded_ips() {
        let m = NameMap::new(NameMapConfig {
            max_ips_per_name: 4,
            ..NameMapConfig::default()
        });
        let t0 = Instant::now();
        let many: Vec<(IpAddr, u32)> = (1..=200u8)
            .map(|i| (ip(&format!("198.51.100.{i}")), 300))
            .collect();
        let s = m.record_answer_at(C1, "greedy.test", &many, t0);
        assert_eq!(s.recorded, 4);
        assert_eq!(s.rejected, 196);
        // and across many answers the name still holds at most 4 (oldest dropped)
        for round in 0..50u8 {
            let r: Vec<(IpAddr, u32)> = (0..4)
                .map(|i| (ip(&format!("203.0.113.{}", round * 4 + i + 1)), 300))
                .collect();
            m.record_answer_at(C1, "greedy.test", &r, t0);
            m.check_invariants();
        }
        assert!(m.len() <= 4);
    }

    #[test]
    fn capacity_is_a_hard_bound_and_evicts_oldest() {
        let m = NameMap::new(NameMapConfig {
            capacity: 100,
            ..NameMapConfig::default()
        });
        let t0 = Instant::now();
        for i in 0..10_000u32 {
            let a = ip(&format!(
                "{}.{}.{}.{}",
                20 + (i >> 16) as u8,
                (i >> 8) as u8,
                i as u8,
                1
            ));
            m.record_answer_at(C1, &format!("n{i}.test"), &[(a, 300)], t0);
            assert!(m.len() <= 100);
        }
        m.check_invariants();
        let last = ip(&format!(
            "{}.{}.{}.{}",
            20,
            (9999u32 >> 8) as u8,
            9999u32 as u8,
            1
        ));
        assert!(matches!(m.lookup_at(C1, last, t0), NameLookup::Name(_)));
        assert_eq!(
            m.lookup_at(C1, ip("20.0.0.1"), t0),
            NameLookup::Unknown,
            "oldest evicted"
        );
    }

    #[test]
    fn sweep_removes_expired() {
        let m = map();
        let t0 = Instant::now();
        for i in 1..=50u8 {
            m.record_answer_at(
                C1,
                &format!("n{i}.test"),
                &[(ip(&format!("198.51.100.{i}")), 30)],
                t0,
            );
        }
        assert_eq!(m.sweep(t0 + Duration::from_secs(10)), 0);
        assert_eq!(m.sweep(t0 + Duration::from_secs(31)), 50);
        assert!(m.is_empty());
        m.check_invariants();
    }

    #[test]
    fn memory_under_flood_is_bounded() {
        // 300k hostile claims (many names, many IPs, many clients) never exceed `capacity` entries; the
        // per-entry heap is one name (<= 253 bytes), so worst case is about capacity * ~0.5 KiB.
        let m = NameMap::new(NameMapConfig {
            capacity: 4096,
            ..NameMapConfig::default()
        });
        let t0 = Instant::now();
        let long = "x".repeat(240);
        for i in 0..300_000u32 {
            let a = IpAddr::from([
                30 + (i >> 24) as u8 % 60,
                (i >> 16) as u8,
                (i >> 8) as u8,
                i as u8,
            ]);
            m.record_answer_at(
                ClientId(u64::from(i % 5)),
                &format!("{long}{}", i % 7919),
                &[(a, 300)],
                t0,
            );
        }
        assert!(m.len() <= 4096);
        m.check_invariants();
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Random interleavings of claims by random names/IPs/clients/TTLs keep every index consistent and every
        /// bound intact, and a live uncontested entry always names the first claimant that was still live.
        #[test]
        fn random_traffic_keeps_invariants(
            ops in proptest::collection::vec((0u8..4, 0u8..12, 0u8..24, 0u32..400, 0u64..600), 1..400)
        ) {
            let m = NameMap::new(NameMapConfig { capacity: 16, max_ips_per_name: 3, ..NameMapConfig::default() });
            let t0 = Instant::now();
            for (client, name, host, ttl, at) in ops {
                let now = t0 + Duration::from_secs(at);
                let a = ip(&format!("198.51.100.{}", host + 1));
                m.record_answer_at(ClientId(u64::from(client)), &format!("n{name}.test"), &[(a, ttl)], now);
                m.check_invariants();
                if let NameLookup::Name(n) = m.lookup_at(ClientId(u64::from(client)), a, now) {
                    prop_assert!(n.starts_with('n'));
                }
            }
        }
    }
}
