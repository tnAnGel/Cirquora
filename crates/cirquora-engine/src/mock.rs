//! Deterministic in-process engine for tests, benchmarks and UI development.
//! It performs no network access to the public internet.

use crate::*;
use cirquora_core::CirquoraError;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug)]
pub struct MockBehavior {
    pub bootstrap_delay: Duration,
    pub connect_delay: Duration,
    pub countries: Vec<CountryCode>,
}
impl Default for MockBehavior {
    fn default() -> Self {
        Self {
            bootstrap_delay: Duration::from_millis(10),
            connect_delay: Duration::ZERO,
            countries: ["DE", "NL", "SE", "US", "FR"]
                .iter()
                .filter_map(|c| CountryCode::new(c))
                .collect(),
        }
    }
}

/// Mock Tor client. Targets resolve to: registered loopback upstream (see `add_upstream`)
/// or, otherwise, an in-memory echo server.
pub struct MockEngine {
    behavior: MockBehavior,
    tx: watch::Sender<EngineState>,
    fail_start: AtomicBool,
    fail_connect: AtomicBool,
    upstreams: Mutex<HashMap<String, SocketAddr>>,
    pub connects: AtomicU64,
    /// Per-key isolation generation (see [`TorEngine::rotate_isolation`]).
    gens: Mutex<HashMap<String, u64>>,
    /// Optional restricted exit pool: exits are drawn from it (collisions then occur naturally).
    exit_pool: Mutex<Option<Vec<IpAddr>>>,
    /// Scripted exits per key: generation `g` exits at `ips[min(g, len-1)]` (collision injection).
    scripts: Mutex<HashMap<String, Vec<IpAddr>>>,
    pub rotations: AtomicU64,
    /// Number of `resolve`/`resolve_ptr` calls that reached the "network" (after validation).
    pub resolves: AtomicU64,
    fail_resolve: AtomicBool,
    resolve_delay_ms: AtomicU64,
    /// Scripted resolution results by canonical name (`Err(NotFound)` for NXDOMAIN).
    dns: Mutex<HashMap<String, Option<Vec<IpAddr>>>>,
    /// Scripted reverse lookups.
    ptrs: Mutex<HashMap<IpAddr, Vec<String>>>,
    /// Bumped by `refresh_circuits` (global new identity); added to every key's generation.
    epoch: AtomicU64,
    net_info: Mutex<NetworkInfo>,
    /// Number of `network_info` calls (the mock has nothing to cache; this is for callers' tests).
    pub net_info_calls: AtomicU64,
    relays: relays::RelayRegistry,
}

fn fnv(key: &str, gen: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.bytes().chain(gen.to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    // final avalanche
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51afd7ed558ccd);
    h ^ (h >> 33)
}

impl MockEngine {
    /// Constants returned by `network_info` (default: all `None`).
    pub fn set_network_info(&self, info: NetworkInfo) {
        *self.net_info.lock().unwrap() = info;
    }

    pub fn new(behavior: MockBehavior) -> Arc<Self> {
        let (tx, _) = watch::channel(EngineState::Stopped);
        Arc::new(Self {
            behavior,
            tx,
            fail_start: AtomicBool::new(false),
            fail_connect: AtomicBool::new(false),
            upstreams: Mutex::new(HashMap::new()),
            connects: AtomicU64::new(0),
            gens: Mutex::new(HashMap::new()),
            exit_pool: Mutex::new(None),
            scripts: Mutex::new(HashMap::new()),
            rotations: AtomicU64::new(0),
            resolves: AtomicU64::new(0),
            fail_resolve: AtomicBool::new(false),
            resolve_delay_ms: AtomicU64::new(0),
            dns: Mutex::new(HashMap::new()),
            ptrs: Mutex::new(HashMap::new()),
            epoch: AtomicU64::new(0),
            net_info: Mutex::new(NetworkInfo::default()),
            net_info_calls: AtomicU64::new(0),
            relays: relays::RelayRegistry::new(MAX_RELAY_ENDPOINTS),
        })
    }
    /// Configure the relay endpoints this mock reports (replaces the set; bumps the generation
    /// only if something changed).
    pub fn set_relay_endpoints(&self, endpoints: Vec<SocketAddr>, complete: bool) {
        self.relays.replace(endpoints, complete);
    }
    /// Change injection: the mock "connects to a new guard" (announced like the Arti gate does:
    /// waits for the acknowledgement when somebody subscribed). Returns whether it was acked in time.
    pub async fn inject_relay_dial(&self, addr: SocketAddr) -> bool {
        self.relays.announce(addr).await
    }
    /// Highest generation acknowledged through [`TorEngine::ack_relay_endpoints`].
    pub fn acked_relay_generation(&self) -> u64 {
        self.relays.acked()
    }
    /// Restrict the mock network to these exit IPs (`None` = effectively unlimited, a
    /// deterministic address in 198.18.0.0/15). Exits are chosen from the pool by
    /// hash(key, generation), so more endpoints than exits means unavoidable collisions.
    pub fn set_exit_pool(&self, pool: Option<Vec<IpAddr>>) {
        *self.exit_pool.lock().unwrap() = pool.filter(|p| !p.is_empty());
    }
    /// Script the exits of one endpoint key (its `proxy_id`): generation `g` exits at
    /// `ips[min(g, len-1)]`. Overrides the pool for that key.
    pub fn script_exits(&self, key: &str, ips: Vec<IpAddr>) {
        self.scripts.lock().unwrap().insert(key.to_string(), ips);
    }
    /// Current generation of `key` (0 before any rotation).
    pub fn generation(&self, key: &str) -> u64 {
        self.gens.lock().unwrap().get(key).copied().unwrap_or(0) + self.epoch.load(Ordering::SeqCst)
    }
    fn exit_ip(&self, key: &IsolationKey) -> IpAddr {
        let gen = self.generation(&key.0);
        if let Some(v) = self.scripts.lock().unwrap().get(&key.0) {
            return v[(gen as usize).min(v.len() - 1)];
        }
        let h = fnv(&key.0, gen);
        if let Some(p) = self.exit_pool.lock().unwrap().as_ref() {
            return p[(h % p.len() as u64) as usize];
        }
        // 198.18.0.0/15 (benchmarking range, never routable on the public internet)
        let n = (h % (2 * 65_536 - 2)) as u32 + 1;
        IpAddr::V4(Ipv4Addr::new(
            198,
            18 + (n >> 16) as u8,
            (n >> 8) as u8,
            n as u8,
        ))
    }
    /// Simulate the Tor client dying underneath the daemon (C Tor child killed, Arti runtime
    /// lost): the state becomes `Failed` and stays so until `start()` is called again.
    pub fn crash(&self, reason: &str) {
        self.tx.send_replace(EngineState::Failed {
            reason: reason.to_string(),
        });
    }
    /// Failure injection.
    pub fn set_fail_start(&self, v: bool) {
        self.fail_start.store(v, Ordering::SeqCst);
    }
    pub fn set_fail_connect(&self, v: bool) {
        self.fail_connect.store(v, Ordering::SeqCst);
    }
    /// Make every `resolve`/`resolve_ptr` fail with an engine error (SERVFAIL on the DNS side).
    pub fn set_fail_resolve(&self, v: bool) {
        self.fail_resolve.store(v, Ordering::SeqCst);
    }
    /// Delay every resolution (coalescing / timeout tests).
    pub fn set_resolve_delay(&self, d: Duration) {
        self.resolve_delay_ms
            .store(d.as_millis() as u64, Ordering::SeqCst);
    }
    /// Script the answer for `name` (canonical, lower-case): `Some(ips)` resolves, `None` is
    /// NXDOMAIN. Unscripted names resolve deterministically (see the `resolve` impl).
    pub fn script_dns(&self, name: &str, ips: Option<Vec<IpAddr>>) {
        self.dns.lock().unwrap().insert(name.to_string(), ips);
    }
    /// Script the PTR names of `ip`.
    pub fn script_ptr(&self, ip: IpAddr, names: Vec<String>) {
        self.ptrs.lock().unwrap().insert(ip, names);
    }
    async fn resolve_gate(&self, opts: &StreamOptions) -> Result<()> {
        if !matches!(*self.tx.borrow(), EngineState::Ready) {
            return Err(CirquoraError::Engine("engine not ready".into()));
        }
        // Same fail-closed geo behaviour as connect.
        self.pick_country(&opts.geo)?;
        self.resolves.fetch_add(1, Ordering::SeqCst);
        let d = self.resolve_delay_ms.load(Ordering::SeqCst);
        if d > 0 {
            tokio::time::sleep(Duration::from_millis(d)).await;
        }
        if self.fail_resolve.load(Ordering::SeqCst) {
            return Err(CirquoraError::Engine("injected resolve failure".into()));
        }
        Ok(())
    }
    /// Route `host:port` to a *loopback* test server. Non-loopback upstreams are refused.
    pub fn add_upstream(&self, target: &str, addr: SocketAddr) {
        assert!(addr.ip().is_loopback(), "mock upstream must be loopback");
        self.upstreams
            .lock()
            .unwrap()
            .insert(target.to_string(), addr);
    }
    fn pick_country(&self, geo: &GeoPolicy) -> Result<CountryCode> {
        self.behavior
            .countries
            .iter()
            .find(|c| geo.permits(c))
            .cloned()
            .ok_or_else(|| CirquoraError::NoExitForPolicy(format!("{geo:?}")))
    }
}

#[async_trait]
impl TorEngine for MockEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Mock
    }
    async fn relay_endpoints(&self) -> Result<RelayEndpoints> {
        Ok(self.relays.snapshot())
    }
    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        self.relays.subscribe()
    }
    fn ack_relay_endpoints(&self, generation: u64) {
        self.relays.ack(generation);
    }

    async fn start(&self) -> Result<()> {
        if matches!(*self.tx.borrow(), EngineState::Ready) {
            return Ok(());
        }
        let _ = self.tx.send(EngineState::Bootstrapping {
            percent: 0,
            note: "mock".into(),
        });
        tokio::time::sleep(self.behavior.bootstrap_delay).await;
        if self.fail_start.load(Ordering::SeqCst) {
            let reason = "injected bootstrap failure".to_string();
            let _ = self.tx.send(EngineState::Failed {
                reason: reason.clone(),
            });
            return Err(CirquoraError::Engine(reason));
        }
        self.tx.send_replace(EngineState::Ready);
        Ok(())
    }
    async fn stop(&self) -> Result<()> {
        self.tx.send_replace(EngineState::Stopping);
        self.tx.send_replace(EngineState::Stopped);
        Ok(())
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.tx.subscribe()
    }
    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream> {
        if !matches!(*self.tx.borrow(), EngineState::Ready) {
            return Err(CirquoraError::Engine("engine not ready".into()));
        }
        if self.fail_connect.load(Ordering::SeqCst) {
            return Err(CirquoraError::Engine("injected connect failure".into()));
        }
        self.pick_country(&opts.geo)?;
        self.connects.fetch_add(1, Ordering::SeqCst);
        if !self.behavior.connect_delay.is_zero() {
            tokio::time::sleep(self.behavior.connect_delay).await;
        }
        let up = self
            .upstreams
            .lock()
            .unwrap()
            .get(&target.to_string())
            .copied();
        if let Some(addr) = up {
            let s = tokio::net::TcpStream::connect(addr)
                .await
                .map_err(CirquoraError::from)?;
            return Ok(Box::new(s));
        }
        let (a, mut b) = duplex(16 * 1024);
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = b.read(&mut buf).await {
                if n == 0 || b.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(a))
    }
    async fn refresh_circuits(&self) -> Result<()> {
        // New identity for everybody.
        self.epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn rotate_isolation(&self, key: &IsolationKey) -> Result<u64> {
        if !matches!(*self.tx.borrow(), EngineState::Ready) {
            return Err(CirquoraError::Engine("engine not ready".into()));
        }
        self.rotations.fetch_add(1, Ordering::SeqCst);
        let mut g = self.gens.lock().unwrap();
        let e = g.entry(key.0.clone()).or_insert(0);
        *e += 1;
        Ok(*e + self.epoch.load(Ordering::SeqCst))
    }
    async fn resolve(&self, name: &str, opts: &StreamOptions) -> Result<Vec<IpAddr>> {
        use crate::resolve::{bound_answers, validate_name, ResolveName};
        let name = match validate_name(name)? {
            ResolveName::Ip(ip) => return Ok(vec![ip]),
            ResolveName::Host(h) => h,
        };
        self.resolve_gate(opts).await?;
        if let Some(v) = self.dns.lock().unwrap().get(&name) {
            return match v {
                Some(ips) => Ok(bound_answers(ips.clone())),
                None => Err(CirquoraError::NotFound(name)),
            };
        }
        // Deterministic per (name, isolation key, generation): documentation ranges only.
        let h = fnv(&name, 0);
        let v4 = IpAddr::V4(Ipv4Addr::new(
            198,
            18 + ((h >> 40) & 1) as u8,
            (h >> 8) as u8,
            ((h as u8) | 1).min(254),
        ));
        let v6 = IpAddr::V6(std::net::Ipv6Addr::new(
            0x2001,
            0xdb8,
            0,
            0,
            0,
            0,
            (h >> 16) as u16,
            h as u16,
        ));
        Ok(vec![v4, v6])
    }
    async fn resolve_ptr(&self, ip: IpAddr, opts: &StreamOptions) -> Result<Vec<String>> {
        self.resolve_gate(opts).await?;
        match self.ptrs.lock().unwrap().get(&ip) {
            Some(v) => Ok(v
                .iter()
                .take(crate::resolve::MAX_PTR_ANSWERS)
                .cloned()
                .collect()),
            None => Err(CirquoraError::NotFound(ip.to_string())),
        }
    }
    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        Ok(self.behavior.countries.clone())
    }
    async fn network_info(&self) -> Result<NetworkInfo> {
        self.net_info_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.net_info.lock().unwrap().clone())
    }
    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo> {
        if self.fail_connect.load(Ordering::SeqCst) {
            return Err(CirquoraError::Engine("injected probe failure".into()));
        }
        // Mock exit: country is the real policy outcome; the IP is deterministic per
        // (isolation key, generation) and never a public address.
        let c = self.pick_country(&opts.geo)?;
        Ok(ExitInfo {
            ip: Some(self.exit_ip(&opts.isolation)),
            country: Some(c),
            ..ExitInfo::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn opts() -> StreamOptions {
        StreamOptions {
            isolation: IsolationKey("a".into()),
            geo: GeoPolicy::default(),
        }
    }
    #[tokio::test]
    async fn lifecycle_and_echo() {
        let e = MockEngine::new(MockBehavior::default());
        assert!(e
            .connect(&TargetAddr::Domain("x".into(), 1), &opts())
            .await
            .is_err());
        e.start().await.unwrap();
        let mut s = e
            .connect(&TargetAddr::Domain("x".into(), 1), &opts())
            .await
            .unwrap();
        s.write_all(b"hi").await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"hi");
        e.stop().await.unwrap();
    }
    #[tokio::test]
    async fn strict_geo_fails_closed() {
        let e = MockEngine::new(MockBehavior::default());
        e.start().await.unwrap();
        let mut o = opts();
        o.geo = GeoPolicy {
            allow: vec![CountryCode::new("JP").unwrap()],
            exclude: vec![],
            strict: true,
        };
        assert!(e
            .connect(&TargetAddr::Domain("x".into(), 1), &o)
            .await
            .is_err());
    }
    #[tokio::test]
    async fn exits_are_per_key_and_rotatable_without_touching_others() {
        let e = MockEngine::new(MockBehavior::default());
        e.start().await.unwrap();
        let (a, b) = (
            opts(),
            StreamOptions {
                isolation: IsolationKey("b".into()),
                geo: GeoPolicy::default(),
            },
        );
        let a0 = e.probe_exit(&a).await.unwrap().ip.unwrap();
        let b0 = e.probe_exit(&b).await.unwrap().ip.unwrap();
        assert_ne!(a0, b0);
        assert_eq!(e.probe_exit(&a).await.unwrap().ip.unwrap(), a0, "stable");
        assert_eq!(e.rotate_isolation(&a.isolation).await.unwrap(), 1);
        let a1 = e.probe_exit(&a).await.unwrap().ip.unwrap();
        assert_ne!(a1, a0);
        assert_eq!(
            e.probe_exit(&b).await.unwrap().ip.unwrap(),
            b0,
            "other key unchanged"
        );
    }
    #[tokio::test]
    async fn scripted_collisions_and_pool() {
        let e = MockEngine::new(MockBehavior::default());
        e.start().await.unwrap();
        let ip = |s: &str| -> IpAddr { s.parse().unwrap() };
        e.script_exits("a", vec![ip("198.51.100.1"), ip("198.51.100.2")]);
        assert_eq!(
            e.probe_exit(&opts()).await.unwrap().ip,
            Some(ip("198.51.100.1"))
        );
        e.rotate_isolation(&IsolationKey("a".into())).await.unwrap();
        e.rotate_isolation(&IsolationKey("a".into())).await.unwrap();
        assert_eq!(
            e.probe_exit(&opts()).await.unwrap().ip,
            Some(ip("198.51.100.2")),
            "clamped to the last scripted exit"
        );
        e.set_exit_pool(Some(vec![ip("203.0.113.9")]));
        let o = StreamOptions {
            isolation: IsolationKey("zzz".into()),
            geo: GeoPolicy::default(),
        };
        assert_eq!(e.probe_exit(&o).await.unwrap().ip, Some(ip("203.0.113.9")));
    }
    #[tokio::test]
    async fn resolve_contract() {
        use cirquora_core::CirquoraError as E;
        let e = MockEngine::new(MockBehavior::default());
        assert!(
            e.resolve("example.com", &opts()).await.is_err(),
            "not ready"
        );
        e.start().await.unwrap();
        let a = e.resolve("Example.com.", &opts()).await.unwrap();
        assert_eq!(a, e.resolve("example.com", &opts()).await.unwrap());
        assert!(a.iter().any(|i| i.is_ipv4()) && a.iter().any(|i| i.is_ipv6()));
        assert_eq!(
            e.resolve("1.2.3.4", &opts()).await.unwrap(),
            vec!["1.2.3.4".parse::<IpAddr>().unwrap()]
        );
        assert!(matches!(
            e.resolve("bad name", &opts()).await,
            Err(E::InvalidConfig(_))
        ));
        e.script_dns("gone.test", None);
        assert!(matches!(
            e.resolve("gone.test", &opts()).await,
            Err(E::NotFound(_))
        ));
        e.set_fail_resolve(true);
        assert!(matches!(
            e.resolve("example.com", &opts()).await,
            Err(E::Engine(_))
        ));
        e.set_fail_resolve(false);
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        e.script_ptr(ip, vec!["h.example".into()]);
        assert_eq!(e.resolve_ptr(ip, &opts()).await.unwrap(), vec!["h.example"]);
        let mut o = opts();
        o.geo = GeoPolicy {
            allow: vec![CountryCode::new("JP").unwrap()],
            exclude: vec![],
            strict: true,
        };
        assert!(
            e.resolve("example.com", &o).await.is_err(),
            "strict geo fails closed"
        );
    }
    #[tokio::test]
    async fn default_resolve_is_unsupported() {
        struct Dummy;
        #[async_trait]
        impl TorEngine for Dummy {
            fn kind(&self) -> EngineKind {
                EngineKind::Mock
            }
            async fn start(&self) -> Result<()> {
                Ok(())
            }
            async fn stop(&self) -> Result<()> {
                Ok(())
            }
            fn state(&self) -> watch::Receiver<EngineState> {
                watch::channel(EngineState::Ready).1
            }
            async fn connect(&self, _: &TargetAddr, _: &StreamOptions) -> Result<BoxStream> {
                unreachable!()
            }
            async fn refresh_circuits(&self) -> Result<()> {
                Ok(())
            }
            async fn available_countries(&self) -> Result<Vec<CountryCode>> {
                Ok(vec![])
            }
            async fn probe_exit(&self, _: &StreamOptions) -> Result<ExitInfo> {
                unreachable!()
            }
        }
        let err = Dummy.resolve("a.b", &opts()).await.unwrap_err();
        assert!(err.to_string().contains("not supported"), "{err}");
        assert!(Dummy
            .resolve_ptr("1.1.1.1".parse().unwrap(), &opts())
            .await
            .is_err());
    }
    #[tokio::test]
    async fn network_info_is_configurable_and_defaults_to_unknown() {
        let e = MockEngine::new(MockBehavior::default());
        assert_eq!(e.network_info().await.unwrap(), NetworkInfo::default());
        let n = NetworkInfo {
            relays_known: Some(7000),
            exit_relays_known: Some(1200),
            exit_countries_known: Some(60),
            taken_at: Some(1),
        };
        e.set_network_info(n.clone());
        assert_eq!(e.network_info().await.unwrap(), n);
    }
    #[tokio::test]
    async fn relay_endpoints_default_is_safe_and_mock_is_configurable() {
        // an engine that does not implement it: empty and NOT complete
        struct Plain;
        #[async_trait]
        impl TorEngine for Plain {
            fn kind(&self) -> EngineKind {
                EngineKind::Mock
            }
            async fn start(&self) -> Result<()> {
                Ok(())
            }
            async fn stop(&self) -> Result<()> {
                Ok(())
            }
            fn state(&self) -> watch::Receiver<EngineState> {
                watch::channel(EngineState::Stopped).1
            }
            async fn connect(&self, _: &TargetAddr, _: &StreamOptions) -> Result<BoxStream> {
                unreachable!()
            }
            async fn refresh_circuits(&self) -> Result<()> {
                Ok(())
            }
            async fn available_countries(&self) -> Result<Vec<CountryCode>> {
                Ok(vec![])
            }
            async fn probe_exit(&self, _: &StreamOptions) -> Result<ExitInfo> {
                unreachable!()
            }
        }
        let r = Plain.relay_endpoints().await.unwrap();
        assert!(r.endpoints.is_empty() && !r.complete && r.generation == 0);
        let mut rx = Plain.relay_endpoints_changed();
        assert!(rx.changed().await.is_err(), "default never changes");

        let e = MockEngine::new(MockBehavior::default());
        assert_eq!(
            e.relay_endpoints().await.unwrap(),
            RelayEndpoints::default()
        );
        let g1: SocketAddr = "198.51.100.1:9001".parse().unwrap();
        let g2: SocketAddr = "198.51.100.2:443".parse().unwrap();
        let mut rx = e.relay_endpoints_changed();
        e.set_relay_endpoints(vec![g2, g1], true);
        rx.changed().await.unwrap();
        let r = e.relay_endpoints().await.unwrap();
        assert_eq!(r.endpoints, vec![g1, g2]);
        assert!(r.complete);
        assert_eq!(r.generation, *rx.borrow());
        // identical re-set: no change
        e.set_relay_endpoints(vec![g1, g2], true);
        assert_eq!(e.relay_endpoints().await.unwrap().generation, r.generation);
        // injected dial of a new guard is announced and waits for the ack
        let g3: SocketAddr = "198.51.100.3:443".parse().unwrap();
        let e2 = e.clone();
        let dial = tokio::spawn(async move { e2.inject_relay_dial(g3).await });
        rx.changed().await.unwrap();
        let snap = e.relay_endpoints().await.unwrap();
        assert!(snap.endpoints.contains(&g3));
        assert!(!dial.is_finished());
        e.ack_relay_endpoints(snap.generation);
        assert!(dial.await.unwrap());
        assert_eq!(e.acked_relay_generation(), snap.generation);
    }
    #[tokio::test]
    async fn failure_injection() {
        let e = MockEngine::new(MockBehavior::default());
        e.set_fail_start(true);
        assert!(e.start().await.is_err());
    }
}
