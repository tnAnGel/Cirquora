#![forbid(unsafe_code)]
//! DNS answerer for system mode: every A/AAAA/PTR question is resolved **through Tor**
//! ([`cirquora_engine::TorEngine::resolve`]); this crate never touches the system resolver or
//! the network itself. It consumes raw DNS messages and produces raw DNS messages, so the
//! TUN stack (port-53 interception) or any socket front end can drive it:
//!
//! ```ignore
//! let dns = DnsService::new(engine, DnsConfig::new(isolation))?;
//! let reply: Option<Vec<u8>> = dns.answer(&datagram).await; // UDP, anonymous client
//! let reply = dns.answer_from(ClientId::from_ip(src), Transport::Tcp, &msg).await;
//! ```
//!
//! # Behaviour (what is promised, all covered by tests)
//!
//! * **A / AAAA**: one engine lookup per `(name, isolation key)` serves both families. AAAA is
//!   answered `NOERROR` + empty (NODATA) without touching Tor when [`Ipv6Policy::Block`] is set.
//!   Answers that point into private/loopback/link-local space are dropped (a hostile exit must
//!   not steer applications to LAN hosts).
//! * **PTR**: `in-addr.arpa` / `ip6.arpa` through [`TorEngine::resolve_ptr`]; engines without
//!   reverse support yield NXDOMAIN; reverse names of private addresses never leave the machine.
//! * **Other types** (MX, TXT, HTTPS, DNSKEY, ...): Tor cannot carry them, so the answer is
//!   `NOERROR` with no records and a synthetic SOA (RFC 2308 NODATA). Meta/obsolete types
//!   (ANY, AXFR, IXFR, MAILA, MAILB, TKEY, TSIG) get `NOTIMP` (RFC 8482 section 4.1 allows it for ANY).
//!   Non-IN classes get `REFUSED`; opcodes other than QUERY get `NOTIMP`.
//! * **Local names** (single labels, `.local`, `.lan`, `.home.arpa`, `.internal`, ..., `.onion`,
//!   `.invalid`, reverse names of private addresses, operator suffixes): never resolved through
//!   Tor; answered NXDOMAIN and reported through [`DnsConfig::blocked_hook`] so an orchestrator
//!   with `lan_exempt` can forward them to the LAN resolver. `localhost` and `*.localhost`
//!   are answered locally with loopback (RFC 6761).
//! * **Failures fail closed**: engine not ready, timeout, policy failure, busy or injected
//!   failure -> `SERVFAIL`. There is no fallback resolver of any kind.
//! * **EDNS0**: an OPT record is returned whenever the query had one (payload 1232, version 0,
//!   no options). Unsupported EDNS versions get `BADVERS`. UDP responses larger than the
//!   client's advertised size (512 without EDNS, at most 1232) are truncated (`TC=1`, no
//!   records) so the client retries over TCP; TCP framing helpers are in [`wire`].
//! * **DNSSEC**: this is a non-validating stub. The DO bit is read but never echoed, `AD` is
//!   never set, `CD` is copied, DNSKEY/DS/RRSIG/NSEC queries get NODATA. Tor exits resolve with
//!   their own resolvers and do not hand us signatures, so there is nothing to pass through.
//!   A validating resolver behind us will therefore see only insecure answers (and a client that
//!   *requires* validation fails closed). This is documented behaviour, not an oversight.
//! * **Cache**: positive and negative answers, bounded by entry count, soonest-expiring evicted
//!   first. TTLs are clamped to 30 s ..= 1 h; the TTL on the wire is the *remaining* lifetime.
//!   Transient failures are cached for a few seconds (`failure_ttl`) so a retrying client cannot
//!   hammer Tor. The cache key includes the isolation key: lanes never share cache entries.
//! * **Coalescing**: concurrent identical lookups share one engine call. The engine call runs
//!   in its own task, so a cancelled client request cannot strand the waiters.
//! * **Limits**: concurrent engine lookups (`max_inflight`, excess -> SERVFAIL, no queue),
//!   per-client token bucket (excess -> REFUSED), bounded client table, bounded message size
//!   (4 KiB), bounded record counts while parsing.
//! * **Privacy**: query names are never logged.
//!
//! # Wire codec
//! See [`wire`] for why it is hand-written (evidence against `simple-dns` and `hickory-proto`
//! for this use) and how it is cross-checked.

mod cache;
pub mod namemap;
pub mod policy;
pub mod wire;

pub use namemap::{NameLookup, NameMap, NameMapConfig, RecordSummary};
pub use policy::{is_private_ip, BlockReason};
pub use wire::Transport;

use cache::Cache;
use cirquora_core::{CirquoraError, Ipv6Policy, Result};
use cirquora_engine::{resolve, StreamOptions, TorEngine};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use wire::{Body, Query, Rdata};

/// Lower bound of every cached/served TTL.
pub const MIN_TTL: Duration = Duration::from_secs(30);
/// Upper bound of every cached/served TTL.
pub const MAX_TTL: Duration = Duration::from_secs(3600);

/// Opaque identity of the asking client (for rate limiting and isolation), e.g. derived from
/// the source address of the intercepted packet.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientId(pub u64);
impl ClientId {
    /// Used by [`DnsService::answer`], which carries no source information.
    pub const ANONYMOUS: ClientId = ClientId(0);
    /// Stable id for an IP address.
    pub fn from_ip(ip: IpAddr) -> Self {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let bytes: Vec<u8> = match ip {
            IpAddr::V4(a) => a.octets().to_vec(),
            IpAddr::V6(a) => a.octets().to_vec(),
        };
        for b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        ClientId(h | 1)
    }
}

/// Chooses the engine options (isolation key + geo policy) for a lookup. For consistent
/// behaviour pick the same key the TCP dispatcher would use for the same name/client, so the
/// lookup and the later connection ride the same circuit.
pub trait IsolationProvider: Send + Sync {
    fn options(&self, client: ClientId, name: &str) -> StreamOptions;
}

/// One fixed set of options for every query.
pub struct FixedIsolation(pub StreamOptions);
impl IsolationProvider for FixedIsolation {
    fn options(&self, _: ClientId, _: &str) -> StreamOptions {
        self.0.clone()
    }
}

/// A query that was answered locally (NXDOMAIN) instead of through Tor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedQuery {
    /// Canonical name (lower-case, no trailing dot). For PTR: the reverse name.
    pub name: String,
    pub qtype: u16,
    pub client: ClientId,
    pub reason: BlockReason,
}
/// Called synchronously on the answering path: it must be cheap and must not block.
pub type BlockedHook = Arc<dyn Fn(&BlockedQuery) + Send + Sync>;

#[derive(Clone)]
pub struct DnsConfig {
    pub ipv6: Ipv6Policy,
    /// Maximum cached entries (answers, negative answers and short failure markers).
    pub cache_entries: usize,
    /// TTL of positive answers, clamped to [`MIN_TTL`]..=[`MAX_TTL`].
    pub positive_ttl: Duration,
    /// TTL of NXDOMAIN/NODATA-style negative answers, clamped likewise.
    pub negative_ttl: Duration,
    /// How long a transient failure (SERVFAIL) is remembered. Not clamped.
    pub failure_ttl: Duration,
    /// Concurrent engine lookups. Further distinct lookups get SERVFAIL immediately.
    pub max_inflight: usize,
    /// Upper bound for one engine lookup (the engine has its own, this is the backstop).
    pub resolve_timeout: Duration,
    /// Per-client sustained rate (queries/second) and burst.
    pub rate_per_sec: u32,
    pub rate_burst: u32,
    /// Maximum distinct clients tracked by the limiter.
    pub max_clients: usize,
    /// Extra suffixes that must never go through Tor (case-insensitive, dots at the ends ignored).
    pub extra_blocked_suffixes: Vec<String>,
    pub blocked_hook: Option<BlockedHook>,
    pub isolation: Arc<dyn IsolationProvider>,
}

impl DnsConfig {
    pub fn new(isolation: Arc<dyn IsolationProvider>) -> Self {
        Self {
            ipv6: Ipv6Policy::Block,
            cache_entries: 4096,
            positive_ttl: Duration::from_secs(300),
            negative_ttl: Duration::from_secs(60),
            failure_ttl: Duration::from_secs(5),
            max_inflight: 128,
            resolve_timeout: Duration::from_secs(30),
            rate_per_sec: 50,
            rate_burst: 100,
            max_clients: 1024,
            extra_blocked_suffixes: vec![],
            blocked_hook: None,
            isolation,
        }
    }

    fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(CirquoraError::InvalidConfig(format!("dns: {m}")));
        if self.cache_entries == 0 || self.cache_entries > 1_000_000 {
            return bad("cache_entries must be 1..=1000000");
        }
        if self.max_inflight == 0 || self.max_inflight > 65_536 {
            return bad("max_inflight must be 1..=65536");
        }
        if self.rate_per_sec == 0 || self.rate_burst == 0 {
            return bad("rate_per_sec and rate_burst must be > 0");
        }
        if self.max_clients == 0 || self.max_clients > 1_000_000 {
            return bad("max_clients must be 1..=1000000");
        }
        if self.resolve_timeout.is_zero() || self.resolve_timeout > Duration::from_secs(300) {
            return bad("resolve_timeout must be 1ms..=300s");
        }
        Ok(())
    }
}

/// Counters since construction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DnsStats {
    pub queries: u64,
    pub dropped: u64,
    pub formerr: u64,
    pub rate_limited: u64,
    pub cache_hits: u64,
    pub engine_resolves: u64,
    pub coalesced: u64,
    pub busy: u64,
    pub servfail: u64,
    pub blocked_local: u64,
    pub truncated: u64,
    pub filtered_answers: u64,
}

#[derive(Default)]
struct Counters {
    queries: AtomicU64,
    dropped: AtomicU64,
    formerr: AtomicU64,
    rate_limited: AtomicU64,
    cache_hits: AtomicU64,
    engine_resolves: AtomicU64,
    coalesced: AtomicU64,
    busy: AtomicU64,
    servfail: AtomicU64,
    blocked_local: AtomicU64,
    truncated: AtomicU64,
    filtered_answers: AtomicU64,
}
fn bump(c: &AtomicU64) {
    c.fetch_add(1, Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Addr,
    Ptr,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    kind: Kind,
    name: String,
    iso: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    Addrs(Vec<IpAddr>),
    Ptr(Vec<String>),
    NxDomain,
    Failure,
}

/// Result slot of one in-flight lookup: answer and TTL in seconds.
type Flight = watch::Receiver<Option<(Answer, u32)>>;

struct Limiter {
    rate: f64,
    burst: f64,
    max_clients: usize,
    map: HashMap<ClientId, (f64, Instant)>,
}
impl Limiter {
    fn allow(&mut self, c: ClientId, now: Instant) -> bool {
        let (rate, burst) = (self.rate, self.burst);
        if let Some((tokens, last)) = self.map.get_mut(&c) {
            let el = now.saturating_duration_since(*last).as_secs_f64();
            *tokens = (*tokens + el * rate).min(burst);
            *last = now;
            if *tokens >= 1.0 {
                *tokens -= 1.0;
                return true;
            }
            return false;
        }
        if self.map.len() >= self.max_clients {
            // A client whose bucket is full again is indistinguishable from a new one: forget it.
            self.map.retain(|_, (t, last)| {
                let el = now.saturating_duration_since(*last).as_secs_f64();
                (*t + el * rate) < burst
            });
            if self.map.len() >= self.max_clients {
                return false; // table full of active clients: fail closed, stay bounded
            }
        }
        self.map.insert(c, (burst - 1.0, now));
        true
    }
}

struct Inner {
    engine: Arc<dyn TorEngine>,
    cfg: DnsConfig,
    extra: Vec<String>,
    pos_ttl: Duration,
    neg_ttl: Duration,
    cache: StdMutex<Cache<Key, (Answer, u32)>>,
    inflight: StdMutex<HashMap<Key, Flight>>,
    limiter: StdMutex<Limiter>,
    permits: Arc<Semaphore>,
    stats: Counters,
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn secs(d: Duration) -> u32 {
    d.as_secs().min(u64::from(u32::MAX)) as u32
}

/// The DNS front end. Cheap to clone (shared state).
#[derive(Clone)]
pub struct DnsService {
    inner: Arc<Inner>,
}

impl DnsService {
    pub fn new(engine: Arc<dyn TorEngine>, cfg: DnsConfig) -> Result<Self> {
        cfg.validate()?;
        let extra = cfg
            .extra_blocked_suffixes
            .iter()
            .map(|s| s.trim_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let clamp = |d: Duration| d.clamp(MIN_TTL, MAX_TTL);
        Ok(Self {
            inner: Arc::new(Inner {
                engine,
                extra,
                pos_ttl: clamp(cfg.positive_ttl),
                neg_ttl: clamp(cfg.negative_ttl),
                cache: StdMutex::new(Cache::new(cfg.cache_entries)),
                inflight: StdMutex::new(HashMap::new()),
                limiter: StdMutex::new(Limiter {
                    rate: f64::from(cfg.rate_per_sec),
                    burst: f64::from(cfg.rate_burst),
                    max_clients: cfg.max_clients,
                    map: HashMap::new(),
                }),
                permits: Arc::new(Semaphore::new(cfg.max_inflight)),
                stats: Counters::default(),
                cfg,
            }),
        })
    }

    /// Answer one UDP datagram from an unidentified client. `None` = send nothing
    /// (garbage or a response packet).
    pub async fn answer(&self, query: &[u8]) -> Option<Vec<u8>> {
        self.answer_from(ClientId::ANONYMOUS, Transport::Udp, query)
            .await
    }

    /// Answer one message from `client` received over `transport` (decides truncation limits).
    /// Never panics; `None` means "do not reply".
    pub async fn answer_from(
        &self,
        client: ClientId,
        transport: Transport,
        query: &[u8],
    ) -> Option<Vec<u8>> {
        let i = &*self.inner;
        bump(&i.stats.queries);
        let q = match wire::parse_query(query) {
            Ok(q) => q,
            Err(wire::Reject::Garbage | wire::Reject::IsResponse) => {
                bump(&i.stats.dropped);
                return None;
            }
            Err(wire::Reject::Error {
                id,
                opcode,
                rd,
                rcode,
            }) => {
                bump(&i.stats.formerr);
                return Some(wire::build_error(id, opcode, rd, rcode));
            }
        };
        if !lock(&i.limiter).allow(client, Instant::now()) {
            bump(&i.stats.rate_limited);
            return Some(wire::build_error(q.id, 0, q.rd, wire::RCODE_REFUSED));
        }
        let body = if q.edns.is_some_and(|e| e.version != 0) {
            Body {
                rcode: wire::RCODE_BADVERS,
                ..Body::default()
            }
        } else if q.qclass != wire::CLASS_IN {
            Body {
                rcode: wire::RCODE_REFUSED,
                ..Body::default()
            }
        } else {
            self.body_for(&q, client).await
        };
        if body.rcode == wire::RCODE_SERVFAIL {
            bump(&i.stats.servfail);
        }
        let out = wire::build_response(&q, &body, transport);
        if out.get(2).is_some_and(|b| b & 0x02 != 0) {
            bump(&i.stats.truncated);
        }
        Some(out)
    }

    /// Counters since construction.
    pub fn stats(&self) -> DnsStats {
        let c = &self.inner.stats;
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        DnsStats {
            queries: g(&c.queries),
            dropped: g(&c.dropped),
            formerr: g(&c.formerr),
            rate_limited: g(&c.rate_limited),
            cache_hits: g(&c.cache_hits),
            engine_resolves: g(&c.engine_resolves),
            coalesced: g(&c.coalesced),
            busy: g(&c.busy),
            servfail: g(&c.servfail),
            blocked_local: g(&c.blocked_local),
            truncated: g(&c.truncated),
            filtered_answers: g(&c.filtered_answers),
        }
    }

    /// Entries currently cached (never exceeds `cache_entries`).
    pub fn cache_len(&self) -> usize {
        lock(&self.inner.cache).len()
    }

    /// Distinct lookups currently running against the engine.
    pub fn inflight_len(&self) -> usize {
        lock(&self.inner.inflight).len()
    }

    /// Drop every cached answer (e.g. when lanes get new identities).
    pub fn clear_cache(&self) {
        *lock(&self.inner.cache) = Cache::new(self.inner.cfg.cache_entries);
    }

    fn nodata(&self) -> Body {
        Body {
            rcode: wire::RCODE_NOERROR,
            answers: vec![],
            negative_ttl: Some(secs(self.inner.neg_ttl)),
        }
    }
    fn nxdomain(&self) -> Body {
        Body {
            rcode: wire::RCODE_NXDOMAIN,
            answers: vec![],
            negative_ttl: Some(secs(self.inner.neg_ttl)),
        }
    }
    fn servfail() -> Body {
        Body {
            rcode: wire::RCODE_SERVFAIL,
            ..Body::default()
        }
    }
    fn blocked(&self, name: String, qtype: u16, client: ClientId, reason: BlockReason) -> Body {
        bump(&self.inner.stats.blocked_local);
        if let Some(h) = &self.inner.cfg.blocked_hook {
            h(&BlockedQuery {
                name,
                qtype,
                client,
                reason,
            });
        }
        self.nxdomain()
    }

    async fn body_for(&self, q: &Query, client: ClientId) -> Body {
        let qt = q.qtype;
        // Meta and obsolete types: not implemented (RFC 8482 4.1 for ANY).
        if matches!(qt, 0 | 41 | 249 | 250 | 251 | 252 | 253 | 254 | 255) {
            return Body {
                rcode: wire::RCODE_NOTIMP,
                ..Body::default()
            };
        }
        if q.is_root() {
            return self.nodata();
        }
        let Some(name) = q.qname_ascii() else {
            // Not a host name (bytes outside LDH+underscore): cannot be resolved, never sent out.
            return self.nxdomain();
        };
        if qt == wire::TYPE_PTR {
            return self.ptr_body(name, client).await;
        }
        match policy::classify_name(&name, &self.inner.extra) {
            policy::NameClass::Blocked(r) => return self.blocked(name, qt, client, r),
            policy::NameClass::Localhost => {
                return match qt {
                    wire::TYPE_A => Body {
                        answers: vec![(Rdata::A([127, 0, 0, 1]), 3600)],
                        ..Body::default()
                    },
                    wire::TYPE_AAAA if self.inner.cfg.ipv6 == Ipv6Policy::Route => {
                        let mut a = [0u8; 16];
                        a[15] = 1;
                        Body {
                            answers: vec![(Rdata::Aaaa(a), 3600)],
                            ..Body::default()
                        }
                    }
                    _ => self.nodata(),
                };
            }
            policy::NameClass::Tor => {}
        }
        if qt != wire::TYPE_A && qt != wire::TYPE_AAAA {
            return self.nodata();
        }
        if qt == wire::TYPE_AAAA && self.inner.cfg.ipv6 == Ipv6Policy::Block {
            return self.nodata();
        }
        // Final syntax/length/IDNA gate shared with the engines; IP-literal "names" are not names.
        match resolve::validate_name(&name) {
            Ok(resolve::ResolveName::Host(h)) => {
                let opts = self.inner.cfg.isolation.options(client, &h);
                let key = Key {
                    kind: Kind::Addr,
                    name: h,
                    iso: opts.isolation.0.clone(),
                };
                let (answer, ttl) = self.lookup(key, opts).await;
                match answer {
                    Answer::Addrs(ips) => {
                        let want_v6 = qt == wire::TYPE_AAAA;
                        let answers: Vec<(Rdata, u32)> = ips
                            .iter()
                            .filter_map(|ip| match (ip, want_v6) {
                                (IpAddr::V4(a), false) => Some((Rdata::A(a.octets()), ttl)),
                                (IpAddr::V6(a), true) => Some((Rdata::Aaaa(a.octets()), ttl)),
                                _ => None,
                            })
                            .collect();
                        if answers.is_empty() {
                            self.nodata()
                        } else {
                            Body {
                                answers,
                                ..Body::default()
                            }
                        }
                    }
                    Answer::NxDomain => Body {
                        negative_ttl: Some(ttl),
                        ..self.nxdomain()
                    },
                    Answer::Ptr(_) | Answer::Failure => Self::servfail(),
                }
            }
            Ok(resolve::ResolveName::Ip(_)) | Err(_) => self.nxdomain(),
        }
    }

    async fn ptr_body(&self, name: String, client: ClientId) -> Body {
        let Some(ip) = policy::parse_ptr_name(&name) else {
            return self.nxdomain();
        };
        if policy::is_private_ip(ip) {
            return self.blocked(name, wire::TYPE_PTR, client, BlockReason::PrivateReverse);
        }
        let opts = self.inner.cfg.isolation.options(client, &name);
        let key = Key {
            kind: Kind::Ptr,
            name: ip.to_string(),
            iso: opts.isolation.0.clone(),
        };
        let (answer, ttl) = self.lookup(key, opts).await;
        match answer {
            Answer::Ptr(names) => {
                let answers: Vec<(Rdata, u32)> = names
                    .into_iter()
                    .filter(|n| wire::encode_name(n).is_some())
                    .map(|n| (Rdata::Ptr(n), ttl))
                    .collect();
                if answers.is_empty() {
                    Body {
                        negative_ttl: Some(ttl),
                        ..self.nxdomain()
                    }
                } else {
                    Body {
                        answers,
                        ..Body::default()
                    }
                }
            }
            Answer::NxDomain => Body {
                negative_ttl: Some(ttl),
                ..self.nxdomain()
            },
            Answer::Addrs(_) | Answer::Failure => Self::servfail(),
        }
    }

    /// Cache -> coalesce -> engine. Returns the answer and the TTL (seconds) to put on the wire.
    async fn lookup(&self, key: Key, opts: StreamOptions) -> (Answer, u32) {
        let i = &self.inner;
        let now = Instant::now();
        if let Some(((a, _), exp)) = lock(&i.cache).get(&key, now) {
            bump(&i.stats.cache_hits);
            let remaining = exp.saturating_duration_since(now).as_secs_f64().ceil() as u32;
            return (a, remaining.max(1));
        }
        let mut rx = {
            let mut inflight = lock(&i.inflight);
            if let Some(rx) = inflight.get(&key) {
                bump(&i.stats.coalesced);
                rx.clone()
            } else {
                let Ok(permit) = i.permits.clone().try_acquire_owned() else {
                    bump(&i.stats.busy);
                    return (Answer::Failure, secs(i.cfg.failure_ttl).max(1));
                };
                let (tx, rx) = watch::channel(None);
                inflight.insert(key.clone(), rx.clone());
                bump(&i.stats.engine_resolves);
                tokio::spawn(run_lookup(i.clone(), key, opts, tx, permit));
                rx
            }
        };
        let out = match rx.wait_for(|v| v.is_some()).await {
            Ok(v) => v.clone(),
            Err(_) => None,
        };
        out.unwrap_or((Answer::Failure, secs(i.cfg.failure_ttl).max(1)))
    }
}

/// Removes the in-flight marker even if the task is aborted (runtime shutdown).
struct InflightGuard {
    inner: Arc<Inner>,
    key: Key,
}
impl Drop for InflightGuard {
    fn drop(&mut self) {
        lock(&self.inner.inflight).remove(&self.key);
    }
}

async fn run_lookup(
    inner: Arc<Inner>,
    key: Key,
    opts: StreamOptions,
    tx: watch::Sender<Option<(Answer, u32)>>,
    _permit: OwnedSemaphorePermit,
) {
    let guard = InflightGuard {
        inner: inner.clone(),
        key: key.clone(),
    };
    let engine = inner.engine.clone();
    let call = async {
        match key.kind {
            Kind::Addr => engine.resolve(&key.name, &opts).await.map(Answer::Addrs),
            Kind::Ptr => match key.name.parse::<IpAddr>() {
                Ok(ip) => engine.resolve_ptr(ip, &opts).await.map(Answer::Ptr),
                Err(_) => Ok(Answer::NxDomain),
            },
        }
    };
    let result: Result<Answer> = match tokio::time::timeout(inner.cfg.resolve_timeout, call).await {
        Ok(r) => r,
        Err(_) => Err(CirquoraError::Timeout("dns lookup".into())),
    };
    let fail_ttl = secs(inner.cfg.failure_ttl).max(1);
    let (answer, ttl) = match result {
        Ok(Answer::Addrs(ips)) => {
            let before = ips.len();
            let ips: Vec<IpAddr> = ips
                .into_iter()
                .filter(|ip| !policy::is_private_ip(*ip))
                .collect();
            if ips.len() != before {
                inner
                    .stats
                    .filtered_answers
                    .fetch_add((before - ips.len()) as u64, Ordering::Relaxed);
            }
            if ips.is_empty() {
                (Answer::NxDomain, secs(inner.neg_ttl))
            } else {
                (Answer::Addrs(ips), secs(inner.pos_ttl))
            }
        }
        Ok(Answer::Ptr(n)) if n.is_empty() => (Answer::NxDomain, secs(inner.neg_ttl)),
        Ok(Answer::NxDomain) => (Answer::NxDomain, secs(inner.neg_ttl)),
        Ok(a) => (a, secs(inner.pos_ttl)),
        Err(CirquoraError::NotFound(_)) => (Answer::NxDomain, secs(inner.neg_ttl)),
        // Engine cannot do reverse lookups: "no such name" (documented).
        Err(ref e) if key.kind == Kind::Ptr && resolve::is_unsupported(e) => {
            (Answer::NxDomain, secs(inner.neg_ttl))
        }
        Err(e) => {
            tracing::debug!(code = e.code(), "dns lookup failed");
            (Answer::Failure, fail_ttl)
        }
    };
    let now = Instant::now();
    lock(&inner.cache).insert(
        key,
        (answer.clone(), ttl),
        now + Duration::from_secs(u64::from(ttl)),
        now,
    );
    drop(guard);
    let _ = tx.send(Some((answer, ttl)));
}
