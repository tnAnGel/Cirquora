//! Test helpers (feature `testkit`): a fault-injecting wrapper around [`MockEngine`] that can
//! fail individual lanes. `MockEngine::set_fail_connect` is engine-wide; lanes need per-lane faults.

use crate::key::{lane_key, parse_lane_key};
use async_trait::async_trait;
use cirquora_core::{CirquoraError, CountryCode, EngineKind, EngineState, ExitInfo, Result};
use cirquora_engine::{
    BoxStream, IsolationKey, MockBehavior, MockEngine, StreamOptions, TargetAddr, TorEngine,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

pub struct FaultEngine {
    pub inner: Arc<MockEngine>,
    /// Every probe and connect fails (whole Tor client unusable).
    fail_all: AtomicBool,
    /// Identities `<= value` of the lane fail (probe, connect, rotate); newer ones work.
    killed_upto: Mutex<HashMap<u8, u64>>,
    /// Every identity of these lanes fails, forever.
    blocked: Mutex<Vec<u8>>,
    /// Only `connect` fails for these lanes (probes still work).
    connect_blocked: Mutex<Vec<u8>>,
    seen_gen: Mutex<HashMap<u8, u64>>,
    probe_delay_ms: AtomicU64,
    pub probes: AtomicU64,
    pub forgets: AtomicU64,
    inflight: AtomicUsize,
    pub max_inflight: AtomicUsize,
}

impl FaultEngine {
    pub fn new() -> Arc<Self> {
        Self::with_mock(MockEngine::new(MockBehavior::default()))
    }

    pub fn with_mock(inner: Arc<MockEngine>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            fail_all: AtomicBool::new(false),
            killed_upto: Mutex::new(HashMap::new()),
            blocked: Mutex::new(vec![]),
            connect_blocked: Mutex::new(vec![]),
            seen_gen: Mutex::new(HashMap::new()),
            probe_delay_ms: AtomicU64::new(0),
            probes: AtomicU64::new(0),
            forgets: AtomicU64::new(0),
            inflight: AtomicUsize::new(0),
            max_inflight: AtomicUsize::new(0),
        })
    }

    pub fn fail_all(&self, v: bool) {
        self.fail_all.store(v, Ordering::SeqCst);
    }
    /// Kill the lane's *current* identity (the lane must be replaced to work again).
    pub fn kill(&self, lane: u8) {
        let g = self
            .seen_gen
            .lock()
            .unwrap()
            .get(&lane)
            .copied()
            .unwrap_or(0);
        self.killed_upto.lock().unwrap().insert(lane, g);
    }
    pub fn block(&self, lane: u8) {
        self.blocked.lock().unwrap().push(lane);
    }
    pub fn unblock(&self, lane: u8) {
        self.blocked.lock().unwrap().retain(|l| *l != lane);
        self.killed_upto.lock().unwrap().remove(&lane);
        self.connect_blocked.lock().unwrap().retain(|l| *l != lane);
    }
    pub fn block_connect(&self, lane: u8) {
        self.connect_blocked.lock().unwrap().push(lane);
    }
    pub fn set_probe_delay(&self, d: Duration) {
        self.probe_delay_ms
            .store(d.as_millis() as u64, Ordering::SeqCst);
    }
    /// Script the exits of one lane: identity generation `g` exits at `ips[min(g, len-1)]`
    /// (as many generations as `ips`, the last one repeats). Collision injection.
    pub fn script_lane(&self, lane: u8, ips: &[IpAddr]) {
        for g in 0..ips.len() as u64 + 8 {
            let ip = ips[(g as usize).min(ips.len() - 1)];
            self.inner.script_exits(&lane_key(lane, g).0, vec![ip]);
        }
    }

    fn note_key(&self, key: &IsolationKey) -> Option<(u8, u64)> {
        let p = parse_lane_key(&key.0);
        if let Some((l, g)) = p {
            let mut m = self.seen_gen.lock().unwrap();
            let e = m.entry(l).or_insert(0);
            *e = (*e).max(g);
        }
        p
    }

    fn faulty(&self, key: &IsolationKey, connect: bool) -> bool {
        if self.fail_all.load(Ordering::SeqCst) {
            return true;
        }
        let Some((l, g)) = self.note_key(key) else {
            return false;
        };
        if self.blocked.lock().unwrap().contains(&l) {
            return true;
        }
        if connect && self.connect_blocked.lock().unwrap().contains(&l) {
            return true;
        }
        self.killed_upto
            .lock()
            .unwrap()
            .get(&l)
            .is_some_and(|k| g <= *k)
    }
}

#[async_trait]
impl TorEngine for FaultEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Mock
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
    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream> {
        if self.faulty(&opts.isolation, true) {
            return Err(CirquoraError::Engine(
                "injected lane connect failure".into(),
            ));
        }
        self.inner.connect(target, opts).await
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.inner.refresh_circuits().await
    }
    async fn rotate_isolation(&self, key: &IsolationKey) -> Result<u64> {
        if self.faulty(key, false) {
            return Err(CirquoraError::Engine("injected lane failure".into()));
        }
        self.inner.rotate_isolation(key).await
    }
    async fn forget_isolation(&self, key: &IsolationKey) {
        self.forgets.fetch_add(1, Ordering::SeqCst);
        self.inner.forget_isolation(key).await
    }
    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        self.inner.available_countries().await
    }
    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        let now = self.inflight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_inflight.fetch_max(now, Ordering::SeqCst);
        let d = self.probe_delay_ms.load(Ordering::SeqCst);
        if d > 0 {
            tokio::time::sleep(Duration::from_millis(d)).await;
        }
        let r = if self.faulty(&opts.isolation, false) {
            Err(CirquoraError::Engine("injected lane probe failure".into()))
        } else {
            self.inner.probe_exit(opts).await
        };
        self.inflight.fetch_sub(1, Ordering::SeqCst);
        r
    }
}
