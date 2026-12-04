//! Per-stream exit selection and isolation: Cirquora attaches every stream itself.
//!
//! C Tor has no per-SocksPort `ExitNodes`; `ExitNodes`/`StrictNodes` are process-global. To give
//! each endpoint its own country policy inside ONE tor process, Tor runs with
//! `__LeaveStreamsUnattached 1` and this module acts as the stream attacher:
//!
//! 1. A client connects to the SocksPort with a per-identity username (see [`Registry`]).
//!    The `STREAM ... NEW` event carries `SOCKS_USERNAME`, which maps back to the identity's
//!    isolation seed and `GeoPolicy`. Unknown usernames (any other local process talking to our
//!    SocksPort) are closed: no un-policied traffic ever flows.
//! 2. For each identity one controller-built circuit is kept. It is built under a global build
//!    lock with `SETCONF ExitNodes/ExcludeExitNodes/StrictNodes` followed by `EXTENDCIRCUIT 0`
//!    (Tor picks the whole path itself, honouring those options at launch time), then the lock is
//!    released. Tor's normal path selection (guards, families, subnets, bandwidth weights) stays
//!    in charge; Cirquora only chooses *which circuit a stream rides*.
//! 3. After BUILT the real exit is looked up (`circuit-status` -> `ns/id` -> `ip-to-country`).
//!    For STRICT policies a circuit whose exit does not satisfy the policy (or whose country is
//!    unknown while an allow-list is set) is closed and never used. Fail closed.
//! 4. `ATTACHSTREAM` binds the stream to that circuit. Streams of different identities never
//!    share a circuit => per-endpoint isolation independent of Tor's own isolation logic.

use crate::control::ControlConn;
use crate::netinfo::{
    exit_satisfies, geo_options, parse_circuit, parse_country, parse_ns_ip, parse_stream,
    valid_fingerprint, valid_id, Hop,
};
use crate::proto::{hex_encode, Event};
use cirquora_core::{CirquoraError, CountryCode, GeoPolicy, Result};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Mutex, Semaphore};

const MAX_BUILD_ATTEMPTS: usize = 3;
const MAX_ATTACH_ATTEMPTS: usize = 2;
const DONE_CAP: usize = 2048;
const DEAD_CAP: usize = 4096;
const FAILURE_CAP: usize = 1024;
const FAILURE_TTL: Duration = Duration::from_secs(120);

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// What a SOCKS username stands for.
#[derive(Debug, PartialEq, Eq)]
pub struct StreamSpec {
    /// Isolation identity (`IsolationKey::seed(generation)`).
    pub seed: String,
    pub geo: GeoPolicy,
}

struct RegInner {
    map: HashMap<String, Arc<StreamSpec>>,
    order: VecDeque<String>,
}

/// Bounded registry `SOCKS username -> StreamSpec`. Usernames are salted SHA-256 digests of
/// `(seed, canonical policy)`: unguessable by other local processes, stable per identity, and a
/// new generation or a changed policy automatically yields a new username (= new circuits).
pub struct Registry {
    salt: [u8; 16],
    cap: usize,
    inner: StdMutex<RegInner>,
}

fn canonical_geo(g: &GeoPolicy) -> String {
    let list = |v: &[CountryCode]| {
        let mut c: Vec<&str> = v.iter().map(|c| c.as_str()).collect();
        c.sort_unstable();
        c.dedup();
        c.join(",")
    };
    format!(
        "A:{}|X:{}|S:{}",
        list(&g.allow),
        list(&g.exclude),
        u8::from(g.strict && !g.is_unrestricted())
    )
}

impl Registry {
    pub fn new(cap: usize) -> Self {
        Self {
            salt: rand::random(),
            cap: cap.max(1),
            inner: StdMutex::new(RegInner {
                map: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }

    fn username(&self, seed: &str, geo: &GeoPolicy) -> String {
        let mut h = Sha256::new();
        h.update(self.salt);
        h.update((seed.len() as u64).to_be_bytes());
        h.update(seed.as_bytes());
        h.update(canonical_geo(geo).as_bytes());
        format!("cq-{}", hex_encode(&h.finalize()[..16]))
    }

    /// Register the identity and return its SOCKS `(username, password)`.
    pub fn credentials(&self, seed: &str, geo: &GeoPolicy) -> (String, String) {
        let user = self.username(seed, geo);
        let mut g = lock(&self.inner);
        if !g.map.contains_key(&user) {
            while g.map.len() >= self.cap {
                match g.order.pop_front() {
                    Some(old) => {
                        g.map.remove(&old);
                    }
                    None => break,
                }
            }
            g.map.insert(
                user.clone(),
                Arc::new(StreamSpec {
                    seed: seed.to_string(),
                    geo: geo.clone(),
                }),
            );
            g.order.push_back(user.clone());
        }
        (user, "cq".to_string())
    }

    pub fn lookup(&self, user: &str) -> Option<Arc<StreamSpec>> {
        lock(&self.inner).map.get(user).cloned()
    }

    /// Forget every identity of `seed`; returns their usernames.
    pub fn remove_seed(&self, seed: &str) -> Vec<String> {
        let mut g = lock(&self.inner);
        let users: Vec<String> = g
            .map
            .iter()
            .filter(|(_, s)| s.seed == seed)
            .map(|(u, _)| u.clone())
            .collect();
        for u in &users {
            g.map.remove(u);
        }
        g.order.retain(|u| !users.contains(u));
        users
    }

    pub fn len(&self) -> usize {
        lock(&self.inner).map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug)]
pub struct CircEntry {
    pub id: String,
    pub built_at: Instant,
    pub exit_country: Option<CountryCode>,
    pub exit_fingerprint: Option<String>,
}

#[derive(Clone, Debug)]
enum CircOutcome {
    Built(Vec<Hop>),
    Failed(String),
}

#[derive(Default)]
struct CircTable {
    waiting: HashMap<String, oneshot::Sender<CircOutcome>>,
    done: HashMap<String, CircOutcome>,
    done_order: VecDeque<String>,
    dead: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    NoExit,
    Timeout,
    Engine,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

impl Failure {
    pub fn into_error(self) -> CirquoraError {
        match self.kind {
            FailureKind::NoExit => CirquoraError::NoExitForPolicy(self.message),
            FailureKind::Timeout => CirquoraError::Timeout(self.message),
            FailureKind::Engine => CirquoraError::Engine(self.message),
        }
    }
    fn from_error(e: &CirquoraError) -> Self {
        let kind = match e {
            CirquoraError::NoExitForPolicy(_) => FailureKind::NoExit,
            CirquoraError::Timeout(_) => FailureKind::Timeout,
            _ => FailureKind::Engine,
        };
        let message = match e {
            CirquoraError::NoExitForPolicy(m)
            | CirquoraError::Timeout(m)
            | CirquoraError::Engine(m) => m.clone(),
            other => other.to_string(),
        };
        Self { kind, message }
    }
}

#[derive(Clone, Debug)]
pub struct AttachCfg {
    pub circuit_build_timeout: Duration,
    pub circuit_max_age: Duration,
    pub max_pending_streams: usize,
}

type Slot = Arc<Mutex<Option<CircEntry>>>;

pub struct Attacher {
    ctl: Arc<ControlConn>,
    registry: Arc<Registry>,
    cfg: AttachCfg,
    build_lock: Mutex<()>,
    slots: StdMutex<HashMap<String, Slot>>,
    table: StdMutex<CircTable>,
    failures: StdMutex<HashMap<String, (Instant, Failure)>>,
    permits: Arc<Semaphore>,
}

impl Attacher {
    pub fn new(ctl: Arc<ControlConn>, registry: Arc<Registry>, cfg: AttachCfg) -> Arc<Self> {
        let permits = Arc::new(Semaphore::new(cfg.max_pending_streams));
        Arc::new(Self {
            ctl,
            registry,
            cfg,
            build_lock: Mutex::new(()),
            slots: StdMutex::new(HashMap::new()),
            table: StdMutex::new(CircTable::default()),
            failures: StdMutex::new(HashMap::new()),
            permits,
        })
    }

    /// Event pump: runs until the event channel closes (control connection gone).
    pub async fn run(self: Arc<Self>, mut events: mpsc::UnboundedReceiver<Event>) {
        while let Some(ev) = events.recv().await {
            match ev.kind.as_str() {
                "CIRC" => self.on_circ(&ev.rest),
                "STREAM" => {
                    let Some(se) = parse_stream(&ev.rest) else {
                        continue;
                    };
                    if se.circuit != "0" || !valid_id(&se.id) {
                        continue;
                    }
                    match se.status.as_str() {
                        // SOCKS RESOLVE / RESOLVE_PTR (`NEWRESOLVE`) carry the same SOCKS
                        // identity as CONNECT: they are attached to the identity's circuit
                        // (same isolation, same exit policy). An unknown identity is closed
                        // in `handle_stream` exactly like a CONNECT from a foreign client.
                        "NEW" | "NEWRESOLVE" => {}
                        _ => continue,
                    }
                    let Ok(permit) = self.permits.clone().try_acquire_owned() else {
                        tracing::warn!("too many pending streams; refusing stream {}", se.id);
                        if let Some(u) = &se.username {
                            self.record_failure(
                                u,
                                Failure {
                                    kind: FailureKind::Engine,
                                    message: "too many pending streams".into(),
                                },
                            );
                        }
                        self.close_stream(&se.id).await;
                        continue;
                    };
                    let this = self.clone();
                    tokio::spawn(async move {
                        this.handle_stream(se.id, se.username).await;
                        drop(permit);
                    });
                }
                _ => {}
            }
        }
    }

    fn on_circ(&self, rest: &str) {
        let Some(c) = parse_circuit(rest) else { return };
        let outcome = match c.status.as_str() {
            "BUILT" => CircOutcome::Built(c.path),
            "FAILED" | "CLOSED" => {
                CircOutcome::Failed(c.reason.unwrap_or_else(|| c.status.to_ascii_uppercase()))
            }
            _ => return,
        };
        let mut t = lock(&self.table);
        if matches!(outcome, CircOutcome::Failed(_)) {
            if t.dead.len() >= DEAD_CAP {
                t.dead.clear();
            }
            t.dead.insert(c.id.clone());
        }
        if let Some(tx) = t.waiting.remove(&c.id) {
            let _ = tx.send(outcome);
        } else {
            if t.done_order.len() >= DONE_CAP {
                if let Some(old) = t.done_order.pop_front() {
                    t.done.remove(&old);
                }
            }
            t.done_order.push_back(c.id.clone());
            t.done.insert(c.id, outcome);
        }
    }

    async fn wait_built(&self, id: &str) -> CircOutcome {
        let rx = {
            let mut t = lock(&self.table);
            if let Some(o) = t.done.remove(id) {
                return o;
            }
            let (tx, rx) = oneshot::channel();
            t.waiting.insert(id.to_string(), tx);
            rx
        };
        match tokio::time::timeout(self.cfg.circuit_build_timeout, rx).await {
            Ok(Ok(o)) => o,
            Ok(Err(_)) => CircOutcome::Failed("CLOSED".into()),
            Err(_) => {
                lock(&self.table).waiting.remove(id);
                self.close_circuit(id).await;
                CircOutcome::Failed("TIMEOUT".into())
            }
        }
    }

    async fn close_circuit(&self, id: &str) {
        if valid_id(id) {
            let _ = self.ctl.command(&format!("CLOSECIRCUIT {id}")).await;
        }
    }

    async fn close_stream(&self, id: &str) {
        if valid_id(id) {
            // 1 = REASON_MISC
            let _ = self.ctl.command(&format!("CLOSESTREAM {id} 1")).await;
        }
    }

    pub fn take_failure(&self, user: &str) -> Option<Failure> {
        let mut f = lock(&self.failures);
        match f.remove(user) {
            Some((at, fail)) if at.elapsed() < FAILURE_TTL => Some(fail),
            _ => None,
        }
    }

    fn record_failure(&self, user: &str, f: Failure) {
        let mut m = lock(&self.failures);
        if m.len() >= FAILURE_CAP {
            m.retain(|_, (at, _)| at.elapsed() < FAILURE_TTL);
            if m.len() >= FAILURE_CAP {
                m.clear();
            }
        }
        m.insert(user.to_string(), (Instant::now(), f));
    }

    async fn handle_stream(self: Arc<Self>, stream_id: String, username: Option<String>) {
        let Some(user) = username else {
            tracing::warn!("stream {stream_id} without SOCKS_USERNAME (tor too old?); closing");
            self.close_stream(&stream_id).await;
            return;
        };
        let Some(spec) = self.registry.lookup(&user) else {
            tracing::warn!("stream {stream_id} from an unknown identity; closing (fail closed)");
            self.close_stream(&stream_id).await;
            return;
        };
        let mut err: Option<CirquoraError> = None;
        for _ in 0..MAX_ATTACH_ATTEMPTS {
            let circ = match self.circuit_for(&user, &spec).await {
                Ok(c) => c,
                Err(e) => {
                    err = Some(e);
                    break;
                }
            };
            match self
                .ctl
                .command(&format!("ATTACHSTREAM {stream_id} {}", circ.id))
                .await
            {
                Ok(r) if r.is_ok() => return,
                Ok(r) => {
                    err = Some(CirquoraError::Engine(format!(
                        "tor refused ATTACHSTREAM: {} {}",
                        r.status,
                        r.first()
                    )));
                    self.invalidate(&user, &circ.id).await;
                }
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = err {
            tracing::warn!("cannot attach stream {stream_id}: {e}");
            self.record_failure(&user, Failure::from_error(&e));
        }
        self.close_stream(&stream_id).await;
    }

    fn slot_for(&self, user: &str) -> Slot {
        let mut s = lock(&self.slots);
        if let Some(x) = s.get(user) {
            return x.clone();
        }
        if s.len() >= self.cfg.max_pending_streams.max(1) * 64 {
            // Drop slots nobody is waiting on (strong_count == 1: only the map holds it).
            s.retain(|_, v| Arc::strong_count(v) > 1);
        }
        let slot: Slot = Arc::new(Mutex::new(None));
        s.insert(user.to_string(), slot.clone());
        slot
    }

    async fn invalidate(&self, user: &str, circ_id: &str) {
        let slot = self.slot_for(user);
        let mut g = slot.lock().await;
        if g.as_ref().map(|e| e.id.as_str()) == Some(circ_id) {
            *g = None;
        }
    }

    /// Cached circuit of this identity, or a freshly built (and verified) one.
    pub async fn circuit_for(&self, user: &str, spec: &StreamSpec) -> Result<CircEntry> {
        let slot = self.slot_for(user);
        let mut g = slot.lock().await;
        if let Some(e) = g.as_ref() {
            let dead = lock(&self.table).dead.contains(&e.id);
            if !dead && e.built_at.elapsed() < self.cfg.circuit_max_age {
                return Ok(e.clone());
            }
        }
        if let Some(old) = g.take() {
            self.close_if_unused(&old.id).await;
        }
        let e = self.build(spec).await?;
        *g = Some(e.clone());
        Ok(e)
    }

    async fn close_if_unused(&self, id: &str) {
        if valid_id(id) {
            let _ = self
                .ctl
                .command(&format!("CLOSECIRCUIT {id} IfUnused"))
                .await;
        }
    }

    async fn exit_country(&self, fingerprint: &str) -> Option<CountryCode> {
        if !valid_fingerprint(fingerprint) {
            return None;
        }
        let ns = self
            .ctl
            .getinfo_one(&format!("ns/id/{fingerprint}"))
            .await
            .ok()?;
        let ip = parse_ns_ip(&ns)?;
        self.country_of_ip(ip).await
    }

    pub async fn country_of_ip(&self, ip: IpAddr) -> Option<CountryCode> {
        let key = format!("ip-to-country/{ip}");
        let v = self.ctl.getinfo_one(&key).await.ok()?;
        parse_country(&v)
    }

    async fn build(&self, spec: &StreamSpec) -> Result<CircEntry> {
        let opts = geo_options(&spec.geo);
        let restricted = !spec.geo.is_unrestricted();
        let verify = spec.geo.strict && restricted;
        let mut last: Option<CirquoraError> = None;
        for attempt in 0..MAX_BUILD_ATTEMPTS {
            let id = {
                // Options are process-global: set them and launch the circuit atomically with
                // respect to other builds. Tor fixes the exit at launch, so the lock is only
                // held for these two round trips.
                let _g = self.build_lock.lock().await;
                self.ctl.command_ok(&opts.setconf()).await?;
                let r = self.ctl.command("EXTENDCIRCUIT 0").await?;
                if !r.is_ok() {
                    let msg = format!("tor could not start a circuit ({} {})", r.status, r.first());
                    return Err(if restricted {
                        CirquoraError::NoExitForPolicy(msg)
                    } else {
                        CirquoraError::Engine(msg)
                    });
                }
                let id = r
                    .first()
                    .strip_prefix("EXTENDED ")
                    .map(str::trim)
                    .filter(|s| valid_id(s))
                    .ok_or_else(|| CirquoraError::Engine("malformed EXTENDCIRCUIT reply".into()))?
                    .to_string();
                id
            };
            match self.wait_built(&id).await {
                CircOutcome::Failed(reason) => {
                    tracing::debug!("circuit {id} failed ({reason}), attempt {attempt}");
                    last = Some(match reason.as_str() {
                        "TIMEOUT" => CirquoraError::Timeout("circuit build".into()),
                        r if restricted && r.contains("NOPATH") => CirquoraError::NoExitForPolicy(
                            "tor found no path for the geo policy".into(),
                        ),
                        r => CirquoraError::Engine(format!("circuit build failed: {r}")),
                    });
                }
                CircOutcome::Built(path) => {
                    let fp = path.last().map(|h| h.fingerprint.clone());
                    let country = match &fp {
                        Some(fp) => self.exit_country(fp).await,
                        None => None,
                    };
                    if verify && !exit_satisfies(&spec.geo, country.as_ref()) {
                        // Tor handed us an exit outside the policy (or one we cannot place).
                        self.close_circuit(&id).await;
                        last = Some(CirquoraError::NoExitForPolicy(format!(
                            "built exit country {} does not satisfy the strict policy",
                            country.as_ref().map(|c| c.as_str()).unwrap_or("unknown")
                        )));
                        continue;
                    }
                    return Ok(CircEntry {
                        id,
                        built_at: Instant::now(),
                        exit_country: country,
                        exit_fingerprint: fp,
                    });
                }
            }
        }
        Err(last.unwrap_or_else(|| CirquoraError::Engine("circuit build failed".into())))
    }

    /// Give `seed` a clean slate: forget its identities and retire their circuits (if unused;
    /// streams in flight keep running).
    pub async fn retire_seed(&self, seed: &str) {
        let users = self.registry.remove_seed(seed);
        let slots: Vec<Slot> = {
            let mut s = lock(&self.slots);
            users.iter().filter_map(|u| s.remove(u)).collect()
        };
        for slot in slots {
            if let Some(e) = slot.lock().await.take() {
                self.close_if_unused(&e.id).await;
            }
        }
    }

    /// Forget every cached circuit (NEWNYM semantics): new streams build new circuits.
    pub async fn reset_circuits(&self) {
        let slots: Vec<Slot> = {
            let mut s = lock(&self.slots);
            s.drain().map(|(_, v)| v).collect()
        };
        for slot in slots {
            if let Some(e) = slot.lock().await.take() {
                self.close_if_unused(&e.id).await;
            }
        }
        lock(&self.table).dead.clear();
    }

    pub fn cached_circuits(&self) -> usize {
        lock(&self.slots).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cc(s: &str) -> CountryCode {
        CountryCode::new(s).unwrap()
    }
    fn pol(allow: &[&str], exclude: &[&str], strict: bool) -> GeoPolicy {
        GeoPolicy {
            allow: allow.iter().map(|s| cc(s)).collect(),
            exclude: exclude.iter().map(|s| cc(s)).collect(),
            strict,
        }
    }

    #[test]
    fn credentials_are_stable_distinct_and_bounded_in_length() {
        let r = Registry::new(100);
        let g = GeoPolicy::default();
        let (u1, p1) = r.credentials("ep-1", &g);
        let (u1b, _) = r.credentials("ep-1", &g);
        let (u2, _) = r.credentials("ep-2", &g);
        let (u1g, _) = r.credentials("ep-1#g1", &g);
        let (u1de, _) = r.credentials("ep-1", &pol(&["DE"], &[], true));
        assert_eq!(u1, u1b);
        assert_ne!(u1, u2);
        assert_ne!(u1, u1g, "rotation must change the identity");
        assert_ne!(u1, u1de, "policy change must change the identity");
        assert!(u1.len() <= 255 && p1.len() <= 255);
        assert!(u1.starts_with("cq-") && !u1.contains(char::is_whitespace));
        // order of countries does not matter
        let a = r.credentials("k", &pol(&["DE", "NL"], &[], true)).0;
        let b = r.credentials("k", &pol(&["nl", "de"], &[], true)).0;
        assert_eq!(a, b);
        // salted: another registry yields another username for the same input
        assert_ne!(Registry::new(10).credentials("ep-1", &g).0, u1);
    }

    #[test]
    fn registry_lookup_eviction_and_removal() {
        let r = Registry::new(2);
        let g = GeoPolicy::default();
        let (u1, _) = r.credentials("a", &g);
        let (u2, _) = r.credentials("b", &g);
        let (u3, _) = r.credentials("c", &g);
        assert_eq!(r.len(), 2);
        assert!(r.lookup(&u1).is_none(), "oldest evicted");
        assert_eq!(r.lookup(&u2).unwrap().seed, "b");
        assert!(r.lookup("cq-unknown").is_none());
        assert_eq!(r.remove_seed("c"), vec![u3.clone()]);
        assert!(r.lookup(&u3).is_none());
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn failure_conversion() {
        let f = Failure::from_error(&CirquoraError::NoExitForPolicy("x".into()));
        assert_eq!(f.kind, FailureKind::NoExit);
        assert_eq!(f.into_error().code(), "no_exit_for_policy");
        let f = Failure::from_error(&CirquoraError::Timeout("t".into()));
        assert_eq!(f.into_error().code(), "timeout");
    }
}
