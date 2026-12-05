#![allow(dead_code)]
//! Shared rig: SystemController over the netd MOCK backend, a fault-injecting MockEngine and in-memory TUNs.
//! Nothing here touches the machine's network, firewall, routes or DNS.

use async_trait::async_trait;
use cirquora_core::{
    CirquoraError, EngineKind, EngineState, ExitInfo, Result, SystemSettings, SystemState,
    SystemStatus,
};
use cirquora_engine::{BoxStream, IsolationKey, StreamOptions, TargetAddr, TorEngine};
use cirquora_lanes::testkit::FaultEngine;
use cirquora_netd::{Engine, MockBackend};
use cirquora_system::{MemTunProvider, SystemConfig, SystemController, SystemEvent};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// FaultEngine + recording of connect targets + DNS through the inner MockEngine.
pub struct RecEngine {
    pub fault: Arc<FaultEngine>,
    pub targets: Mutex<Vec<TargetAddr>>,
}

impl RecEngine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            fault: FaultEngine::new(),
            targets: Mutex::new(vec![]),
        })
    }
    pub fn targets(&self) -> Vec<TargetAddr> {
        self.targets.lock().unwrap().clone()
    }
}

#[async_trait]
impl TorEngine for RecEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Mock
    }
    async fn start(&self) -> Result<()> {
        self.fault.start().await
    }
    async fn stop(&self) -> Result<()> {
        self.fault.stop().await
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.fault.state()
    }
    async fn connect(&self, t: &TargetAddr, o: &StreamOptions) -> Result<BoxStream> {
        self.targets.lock().unwrap().push(t.clone());
        self.fault.connect(t, o).await
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.fault.refresh_circuits().await
    }
    async fn rotate_isolation(&self, k: &IsolationKey) -> Result<u64> {
        self.fault.rotate_isolation(k).await
    }
    async fn forget_isolation(&self, k: &IsolationKey) {
        self.fault.forget_isolation(k).await
    }
    async fn resolve(&self, name: &str, o: &StreamOptions) -> Result<Vec<IpAddr>> {
        self.fault.inner.resolve(name, o).await
    }
    async fn available_countries(&self) -> Result<Vec<cirquora_core::CountryCode>> {
        self.fault.available_countries().await
    }
    async fn probe_exit(&self, o: &StreamOptions) -> Result<ExitInfo> {
        self.fault.probe_exit(o).await
    }
    async fn relay_endpoints(&self) -> Result<cirquora_engine::RelayEndpoints> {
        self.fault.inner.relay_endpoints().await
    }
    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        self.fault.inner.relay_endpoints_changed()
    }
    fn ack_relay_endpoints(&self, generation: u64) {
        self.fault.inner.ack_relay_endpoints(generation)
    }
}

/// The same engine, but reporting a real engine kind (a `Mock` engine dials nothing, so its relay list never
/// gates the tunnel; the relay-policy tests need the policy to apply).
pub struct Kinded {
    pub inner: Arc<RecEngine>,
    pub kind: EngineKind,
}

#[async_trait]
impl TorEngine for Kinded {
    fn kind(&self) -> EngineKind {
        self.kind
    }
    async fn start(&self) -> Result<()> {
        self.inner.start().await
    }
    async fn stop(&self) -> Result<()> {
        self.inner.stop().await
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.inner.state()
    }
    async fn connect(&self, t: &TargetAddr, o: &StreamOptions) -> Result<BoxStream> {
        self.inner.connect(t, o).await
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.inner.refresh_circuits().await
    }
    async fn rotate_isolation(&self, k: &IsolationKey) -> Result<u64> {
        self.inner.rotate_isolation(k).await
    }
    async fn forget_isolation(&self, k: &IsolationKey) {
        self.inner.forget_isolation(k).await
    }
    async fn resolve(&self, name: &str, o: &StreamOptions) -> Result<Vec<IpAddr>> {
        self.inner.resolve(name, o).await
    }
    async fn available_countries(&self) -> Result<Vec<cirquora_core::CountryCode>> {
        self.inner.available_countries().await
    }
    async fn probe_exit(&self, o: &StreamOptions) -> Result<ExitInfo> {
        self.inner.probe_exit(o).await
    }
    async fn relay_endpoints(&self) -> Result<cirquora_engine::RelayEndpoints> {
        self.inner.relay_endpoints().await
    }
    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        self.inner.relay_endpoints_changed()
    }
    fn ack_relay_endpoints(&self, generation: u64) {
        self.inner.ack_relay_endpoints(generation)
    }
}

pub struct Rig {
    pub ctl: SystemController,
    pub mock: Arc<MockBackend>,
    pub netd: Arc<Engine>,
    pub tor: Arc<RecEngine>,
    pub tun: Arc<MemTunProvider>,
    pub events: Arc<Mutex<Vec<SystemEvent>>>,
}

pub fn settings(protection: bool) -> SystemSettings {
    SystemSettings {
        lanes: 8,
        ip_protection: protection,
        ..Default::default()
    }
}

impl Rig {
    pub fn new(protection: bool) -> Self {
        Self::with(settings(protection), MockBackend::shared())
    }

    pub fn with(s: SystemSettings, mock: Arc<MockBackend>) -> Self {
        Self::build(s, mock, |rec, _| rec as Arc<dyn TorEngine>, |b| b)
    }

    /// `engine` wraps the recording engine into the engine the controller sees (a different kind, a probe, ...);
    /// `tweak` adjusts the builder (wall clock, flags).
    pub fn build(
        s: SystemSettings,
        mock: Arc<MockBackend>,
        engine: impl FnOnce(Arc<RecEngine>, &Arc<MockBackend>) -> Arc<dyn TorEngine>,
        tweak: impl FnOnce(cirquora_system::ControllerBuilder) -> cirquora_system::ControllerBuilder,
    ) -> Self {
        let netd = Arc::new(Engine::new(mock.clone()));
        let tor = RecEngine::new();
        let seen = engine(tor.clone(), &mock);
        let tun = MemTunProvider::new(1500);
        let b = SystemController::builder(netd.clone(), seen, tun.clone())
            .config(SystemConfig::for_tests())
            .settings(s);
        let ctl = tweak(b).build().unwrap();
        let events = collect(&ctl);
        Rig {
            ctl,
            mock,
            netd,
            tor,
            tun,
            events,
        }
    }

    /// Connect and wait until all lanes serve and the state is `Connected`.
    pub async fn up(&self) {
        self.ctl.connect().await.expect("connect");
        self.wait_connected().await;
    }

    pub async fn wait_connected(&self) -> SystemStatus {
        self.ctl
            .wait_for(Duration::from_secs(20), |s| {
                s.state == SystemState::Connected
            })
            .await
            .unwrap_or_else(|| panic!("never Connected: {:?}", self.ctl.status()))
    }

    pub async fn wait_state(&self, secs: u64, f: impl Fn(&SystemState) -> bool) -> SystemStatus {
        self.ctl
            .wait_for(Duration::from_secs(secs), |s| f(&s.state))
            .await
            .unwrap_or_else(|| panic!("state not reached: {:?}", self.ctl.status()))
    }

    pub fn ev(&self) -> Vec<SystemEvent> {
        self.events.lock().unwrap().clone()
    }

    pub fn count_ev(&self, f: impl Fn(&SystemEvent) -> bool) -> usize {
        self.ev().iter().filter(|e| f(e)).count()
    }

    /// Events are recorded a moment after the state they describe changes: wait (up to 5 s) until at least
    /// `at_least` events match, then return the count. Reading the log right after `wait_state` can miss them.
    pub async fn wait_events(&self, at_least: usize, f: impl Fn(&SystemEvent) -> bool) -> usize {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let n = self.count_ev(&f);
            if n >= at_least || std::time::Instant::now() >= deadline {
                return n;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    pub fn ops(&self, op: &str) -> usize {
        self.mock.ok_ops().iter().filter(|o| *o == op).count()
    }

    /// Block every lane identity forever (Tor unusable for the lanes).
    pub fn block_lanes(&self, n: u8) {
        for l in 0..n {
            self.tor.fault.block(l);
        }
    }

    pub fn unblock_lanes(&self, n: u8) {
        for l in 0..n {
            self.tor.fault.unblock(l);
        }
    }
}

/// Collects every event into a vector (own task).
pub fn collect(ctl: &SystemController) -> Arc<Mutex<Vec<SystemEvent>>> {
    let out = Arc::new(Mutex::new(vec![]));
    let mut rx = ctl.events();
    let o = out.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(e) => o.lock().unwrap().push(e),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    });
    out
}

/// Every consecutive pair of state events must be legal and chain without gaps.
pub fn assert_legal_chain(events: &[SystemEvent]) {
    let mut at = SystemState::Disconnected;
    for e in events {
        if let SystemEvent::StateChanged { from, to } = e {
            assert_eq!(*from, at, "gap in the state chain");
            assert!(
                cirquora_system::state::is_legal(from, to),
                "illegal transition {from:?} -> {to:?}"
            );
            at = to.clone();
        }
    }
}

pub fn clean(mock: &MockBackend) -> bool {
    let s = mock.state();
    s.fw == cirquora_netd::Posture::Disarmed && !s.tun_up && !s.routes && !s.dns
}

// ---- raw IPv4 / UDP / DNS helpers ---------------------------------------------------------

fn csum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for c in data.chunks(2) {
        sum += u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]) as u32;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

pub fn udp_packet(src: SocketAddrV4, dst: SocketAddrV4, payload: &[u8]) -> Vec<u8> {
    let ulen = 8 + payload.len();
    let mut udp = Vec::with_capacity(ulen);
    udp.extend_from_slice(&src.port().to_be_bytes());
    udp.extend_from_slice(&dst.port().to_be_bytes());
    udp.extend_from_slice(&(ulen as u16).to_be_bytes());
    udp.extend_from_slice(&[0, 0]);
    udp.extend_from_slice(payload);
    let mut pseudo = vec![];
    pseudo.extend_from_slice(&src.ip().octets());
    pseudo.extend_from_slice(&dst.ip().octets());
    pseudo.extend_from_slice(&[0, 17]);
    pseudo.extend_from_slice(&(ulen as u16).to_be_bytes());
    pseudo.extend_from_slice(&udp);
    let mut ck = csum(&pseudo);
    if ck == 0 {
        ck = 0xffff;
    }
    udp[6..8].copy_from_slice(&ck.to_be_bytes());
    let mut ip = vec![0x45, 0, 0, 0, 0, 0, 0x40, 0, 64, 17, 0, 0];
    ip[2..4].copy_from_slice(&((20 + ulen) as u16).to_be_bytes());
    ip.extend_from_slice(&src.ip().octets());
    ip.extend_from_slice(&dst.ip().octets());
    let c = csum(&ip);
    ip[10..12].copy_from_slice(&c.to_be_bytes());
    ip.extend_from_slice(&udp);
    ip
}

/// UDP payload of an IPv4/UDP packet, with source and destination.
pub fn parse_udp(pkt: &[u8]) -> Option<(SocketAddrV4, SocketAddrV4, Vec<u8>)> {
    if pkt.len() < 28 || pkt[0] >> 4 != 4 || pkt[9] != 17 {
        return None;
    }
    let ihl = (pkt[0] & 15) as usize * 4;
    let s = Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]);
    let d = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
    let u = &pkt[ihl..];
    let sp = u16::from_be_bytes([u[0], u[1]]);
    let dp = u16::from_be_bytes([u[2], u[3]]);
    Some((
        SocketAddrV4::new(s, sp),
        SocketAddrV4::new(d, dp),
        u[8..].to_vec(),
    ))
}

pub fn dns_query(name: &str, id: u16, qtype: u16) -> Vec<u8> {
    let mut m = vec![(id >> 8) as u8, id as u8, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for l in name.split('.') {
        m.push(l.len() as u8);
        m.extend_from_slice(l.as_bytes());
    }
    m.push(0);
    m.extend_from_slice(&qtype.to_be_bytes());
    m.extend_from_slice(&[0, 1]);
    m
}

pub fn fd_count() -> usize {
    std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0)
}

pub fn alive_tasks() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

pub fn _unused(_: CirquoraError) {}
