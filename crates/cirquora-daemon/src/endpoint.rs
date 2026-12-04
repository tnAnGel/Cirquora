//! Per-endpoint runtime: supervisor controller, active prober and the fail-closed engine guard.

use crate::manager::Inner;
use crate::stats::StatsFeed;
use async_trait::async_trait;
use cirquora_core::{
    CirquoraError, CountryCode, EngineKind, EngineState, ExitInfo, GeoPolicy, HealthState, ProxyId,
    RecoverySettings, Result,
};
use cirquora_engine::{BoxStream, IsolationKey, StreamOptions, TargetAddr, TorEngine};
use cirquora_health::{
    Controller, HealthSnapshot, ProbeError, ProbeResult, Prober, SupervisorHandle,
};
use cirquora_metrics::EndpointMetrics;
use cirquora_proxy::{ProxyServer, ProxyStats};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{watch, Mutex as AsyncMutex};

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn clone_err(e: &CirquoraError) -> CirquoraError {
    use CirquoraError::*;
    match e {
        InvalidConfig(s) => InvalidConfig(s.clone()),
        NotFound(s) => NotFound(s.clone()),
        PortInUse(s) => PortInUse(s.clone()),
        Engine(s) => Engine(s.clone()),
        NoExitForPolicy(s) => NoExitForPolicy(s.clone()),
        LimitExceeded(s) => LimitExceeded(s.clone()),
        Storage(s) => Storage(s.clone()),
        Ipc(s) => Ipc(s.clone()),
        Cancelled => Cancelled,
        Timeout(s) => Timeout(s.clone()),
        Io(s) => Io(s.clone()),
    }
}

/// Atomically subtract up to `n` from `a`; returns how much was subtracted.
fn take_up_to(a: &std::sync::atomic::AtomicU64, n: u64) -> u64 {
    use std::sync::atomic::Ordering::SeqCst;
    let mut cur = a.load(SeqCst);
    loop {
        let t = cur.min(n);
        match a.compare_exchange_weak(cur, cur - t, SeqCst, SeqCst) {
            Ok(_) => return t,
            Err(v) => cur = v,
        }
    }
}

#[derive(Default)]
pub(crate) struct Acct {
    pub last: ProxyStats,
    pub reg_active: u64,
    pub last_state: Option<HealthState>,
    pub last_error: Option<String>,
    pub last_retry: Option<i64>,
    /// Traffic deltas folded into the metrics but not yet handed to the statistics recorder.
    pub pend: PendingTraffic,
}

/// Byte/connection deltas waiting to be reported to the statistics recorder (coalesced so a busy
/// endpoint produces about one event per interval, not one per sampler tick).
#[derive(Default)]
pub(crate) struct PendingTraffic {
    bytes_in: u64,
    bytes_out: u64,
    connections: u64,
    last_sent: Option<Instant>,
}

impl PendingTraffic {
    fn add(&mut self, bytes_in: u64, bytes_out: u64, connections: u64) {
        self.bytes_in += bytes_in;
        self.bytes_out += bytes_out;
        self.connections += connections;
    }

    /// Hand the pending deltas over. `min_gap` = `None` forces it; otherwise it is skipped while the
    /// previous hand-over is younger than the gap.
    pub fn flush(&mut self, source: &ProxyId, feed: &StatsFeed, min_gap: Option<Duration>) {
        if self.bytes_in == 0 && self.bytes_out == 0 && self.connections == 0 {
            return;
        }
        if let (Some(gap), Some(at)) = (min_gap, self.last_sent) {
            if at.elapsed() < gap {
                return;
            }
        }
        feed.traffic_delta(
            source.as_str(),
            self.bytes_in,
            self.bytes_out,
            self.connections,
        );
        self.bytes_in = 0;
        self.bytes_out = 0;
        self.connections = 0;
        self.last_sent = Some(Instant::now());
    }
}

/// Runtime half of one proxy endpoint (config lives in the catalog).
pub(crate) struct Endpoint {
    pub id: ProxyId,
    /// Supervisor handle; `None` only transiently during construction/teardown.
    pub sup: AsyncMutex<Option<SupervisorHandle>>,
    pub snap: OnceLock<watch::Receiver<HealthSnapshot>>,
    pub server: Mutex<Option<Arc<ProxyServer>>>,
    pub geo_tx: watch::Sender<GeoPolicy>,
    pub metrics: EndpointMetrics,
    pub recovery: RecoverySettings,
    pub acct: Mutex<Acct>,
    pub start_seq: watch::Sender<u64>,
    pub last_start: Mutex<Option<std::result::Result<(), CirquoraError>>>,
    /// Serialises user-level operations (start/stop/restart/update/delete) on this endpoint.
    pub op: Arc<AsyncMutex<()>>,
    /// Held for the duration of one rotation / uniqueness-convergence run (single flight).
    pub rot: Arc<AsyncMutex<()>>,
    /// Next planned automatic rotation `(when, interval_secs)`.
    pub next_auto: Mutex<Option<(Instant, u64)>>,
    /// When the last uniqueness convergence gave up (cooldown before retrying).
    pub last_exhausted: Mutex<Option<Instant>>,
    /// Connections our own liveness check opened on this endpoint's listener that the proxy server
    /// has not been seen to accept yet. They are subtracted from the *statistics* connection count
    /// (they are not client connections); the metrics' `accepted` counter still includes them.
    pub self_conns: std::sync::atomic::AtomicU64,
}

impl Endpoint {
    pub fn state(&self) -> HealthState {
        self.snap
            .get()
            .map(|r| r.borrow().state)
            .unwrap_or(HealthState::Stopped)
    }
    pub fn snapshot(&self) -> Option<HealthSnapshot> {
        self.snap.get().map(|r| r.borrow().clone())
    }
    pub fn local_addr(&self) -> Option<SocketAddr> {
        lock(&self.server).as_ref().map(|s| s.local_addr())
    }
    fn record_start(&self, r: &Result<()>) {
        *lock(&self.last_start) = Some(match r {
            Ok(()) => Ok(()),
            Err(e) => Err(clone_err(e)),
        });
        self.start_seq.send_modify(|v| *v += 1);
    }

    /// Push proxy-server counters and supervisor facts into the metrics registry.
    pub fn sync(&self, inner: &Inner) {
        let snap = self.snapshot();
        let mut a = lock(&self.acct);
        if let Some(s) = &snap {
            if a.last_state != Some(s.state) {
                a.last_state = Some(s.state);
                inner.registry.set_state(&self.id, s.state);
                if !s.state.is_serving() {
                    inner.exit_gone(self);
                }
            }
            let retry = s.next_retry_unix_ms.map(|ms| (ms + 999) / 1000);
            if a.last_retry != retry {
                a.last_retry = retry;
                inner.registry.set_next_retry(&self.id, retry);
            }
            if a.last_error != s.last_error {
                a.last_error = s.last_error.clone();
                inner
                    .registry
                    .set_last_error(&self.id, s.last_error.clone());
            }
        }
        let server = lock(&self.server).clone();
        if let Some(srv) = server {
            let st = srv.stats();
            self.apply_stats(&mut a, st);
        }
        a.pend.flush(
            &self.id,
            &inner.feed,
            Some(inner.cfg.stats_traffic_interval),
        );
    }

    /// Hand every pending traffic delta to the statistics recorder now (after folding in the
    /// server's current counters). Called before the endpoint's exit changes, so bytes are
    /// attributed to the exit they actually went through.
    pub fn flush_stats(&self, inner: &Inner) {
        let mut a = lock(&self.acct);
        let server = lock(&self.server).clone();
        if let Some(srv) = server {
            self.apply_stats(&mut a, srv.stats());
        }
        a.pend.flush(&self.id, &inner.feed, None);
    }

    fn apply_stats(&self, a: &mut Acct, st: ProxyStats) {
        let m = &self.metrics;
        let d_in = st.bytes_in.saturating_sub(a.last.bytes_in);
        let d_out = st.bytes_out.saturating_sub(a.last.bytes_out);
        m.add_bytes_in(d_in);
        m.add_bytes_out(d_out);
        let opened = st.total_accepted.saturating_sub(a.last.total_accepted);
        let internal = take_up_to(&self.self_conns, opened);
        a.pend.add(d_in, d_out, opened - internal);
        for _ in 0..opened.min(100_000) {
            m.connection_opened();
        }
        a.reg_active += opened;
        while a.reg_active > st.active_connections {
            m.connection_closed();
            a.reg_active -= 1;
        }
        for _ in 0..st
            .connect_failures
            .saturating_sub(a.last.connect_failures)
            .min(100_000)
        {
            m.error();
        }
        a.last = st;
    }

    /// Final flush after the server was shut down: close every tracked connection.
    pub fn finish_server(&self, final_stats: ProxyStats, feed: &StatsFeed) {
        let mut a = lock(&self.acct);
        let st = ProxyStats {
            active_connections: 0,
            ..final_stats
        };
        self.apply_stats(&mut a, st);
        a.pend.flush(&self.id, feed, None);
        a.last = ProxyStats::default();
        a.reg_active = 0;
    }
}

// ---------------------------------------------------------------- controller

pub(crate) struct EndpointController {
    pub inner: Weak<Inner>,
    pub ep: Weak<Endpoint>,
}

#[async_trait]
impl Controller for EndpointController {
    async fn start(&self) -> std::result::Result<(), String> {
        let (Some(inner), Some(ep)) = (self.inner.upgrade(), self.ep.upgrade()) else {
            return Err("manager is gone".into());
        };
        let permit = inner
            .start_sem
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "manager is shutting down".to_string())?;
        let r = inner.controller_start(&ep).await;
        drop(permit);
        ep.record_start(&r);
        r.map_err(|e| e.to_string())
    }

    async fn stop(&self) -> std::result::Result<(), String> {
        let Some(ep) = self.ep.upgrade() else {
            return Ok(());
        };
        let server = lock(&ep.server).take();
        if let Some(srv) = server {
            srv.shutdown().await;
            if let Some(inner) = self.inner.upgrade() {
                ep.finish_server(srv.stats(), &inner.feed);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- fail-closed guard

/// What the proxy server sees as "the engine". It refuses (never bypasses) when the shared
/// Tor client is not Ready, cannot be started/stopped by an endpoint, and feeds stream
/// outcomes to the endpoint's passive health monitor.
pub(crate) struct GuardedEngine {
    pub inner: Arc<dyn TorEngine>,
    pub ep: Weak<Endpoint>,
}

#[async_trait]
impl TorEngine for GuardedEngine {
    fn kind(&self) -> EngineKind {
        self.inner.kind()
    }
    async fn start(&self) -> Result<()> {
        Err(CirquoraError::Engine(
            "endpoints cannot control the shared Tor client".into(),
        ))
    }
    async fn stop(&self) -> Result<()> {
        self.start().await
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.inner.state()
    }
    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream> {
        if *self.inner.state().borrow() != EngineState::Ready {
            return Err(CirquoraError::Engine(
                "tor client not ready (failing closed)".into(),
            ));
        }
        let r = self.inner.connect(target, opts).await;
        if let Some(ep) = self.ep.upgrade() {
            if let Ok(g) = ep.sup.try_lock() {
                if let Some(h) = g.as_ref() {
                    h.report_stream_outcome(r.is_ok());
                }
            }
        }
        r
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.inner.refresh_circuits().await
    }
    async fn rotate_isolation(&self, key: &IsolationKey) -> Result<u64> {
        self.inner.rotate_isolation(key).await
    }
    async fn forget_isolation(&self, key: &IsolationKey) {
        self.inner.forget_isolation(key).await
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
    async fn resolve(&self, name: &str, opts: &StreamOptions) -> Result<Vec<std::net::IpAddr>> {
        if *self.inner.state().borrow() != EngineState::Ready {
            return Err(CirquoraError::Engine(
                "tor client not ready (failing closed)".into(),
            ));
        }
        self.inner.resolve(name, opts).await
    }
    async fn resolve_ptr(&self, ip: std::net::IpAddr, opts: &StreamOptions) -> Result<Vec<String>> {
        if *self.inner.state().borrow() != EngineState::Ready {
            return Err(CirquoraError::Engine(
                "tor client not ready (failing closed)".into(),
            ));
        }
        self.inner.resolve_ptr(ip, opts).await
    }
    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        self.inner.available_countries().await
    }
    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo> {
        self.inner.probe_exit(opts).await
    }
}

// ---------------------------------------------------------------- prober

pub(crate) struct EngineProber {
    pub engine: Arc<dyn TorEngine>,
    pub isolation: IsolationKey,
    pub geo: watch::Receiver<GeoPolicy>,
    pub ep: Weak<Endpoint>,
    pub registry: Arc<cirquora_metrics::MetricsRegistry>,
    pub id: ProxyId,
    pub timeout: Duration,
    pub owner: Weak<Inner>,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Is something accepting on our own listener? (No traffic leaves the machine.)
async fn listener_alive(addr: SocketAddr, timeout: Duration) -> std::result::Result<(), String> {
    let ip = if addr.ip().is_unspecified() {
        match addr.ip() {
            IpAddr::V4(_) => IpAddr::from([127, 0, 0, 1]),
            IpAddr::V6(_) => IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1]),
        }
    } else {
        addr.ip()
    };
    let target = SocketAddr::new(ip, addr.port());
    match tokio::time::timeout(timeout, async {
        let mut s = tokio::net::TcpStream::connect(target).await?;
        // A SOCKS5 greeting gets a 2-byte method answer from a live SOCKS5 listener; an HTTP
        // CONNECT listener just waits. Either way, a successful connect proves liveness.
        s.write_all(&[5, 1, 0]).await.ok();
        let mut b = [0u8; 2];
        let _ = tokio::time::timeout(Duration::from_millis(200), s.read_exact(&mut b)).await;
        Ok::<(), std::io::Error>(())
    })
    .await
    {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("local listener check failed: {e}")),
        Err(_) => Err("local listener check timed out".into()),
    }
}

#[async_trait]
impl Prober for EngineProber {
    async fn probe(&self) -> std::result::Result<ProbeResult, ProbeError> {
        let r = self.probe_inner().await;
        match &r {
            Ok(p) => {
                self.registry.set_probe(
                    &self.id,
                    Some(p.latency.as_millis().min(u32::MAX as u128) as u32),
                    p.exit.clone(),
                    Some(now_unix()),
                );
                if let (Some(exit), Some(inner), Some(ep)) =
                    (&p.exit, self.owner.upgrade(), self.ep.upgrade())
                {
                    inner.on_probe_exit(
                        &ep,
                        exit,
                        Some(p.latency.as_millis().min(u32::MAX as u128) as u32),
                    );
                }
            }
            Err(_) => self
                .registry
                .set_probe(&self.id, None, None, Some(now_unix())),
        }
        r
    }
}

impl EngineProber {
    async fn probe_inner(&self) -> std::result::Result<ProbeResult, ProbeError> {
        if *self.engine.state().borrow() != EngineState::Ready {
            return Err(ProbeError("tor client not ready".into()));
        }
        if let Some((ep, addr)) = self
            .ep
            .upgrade()
            .and_then(|e| e.local_addr().map(|a| (e, a)))
        {
            use std::sync::atomic::Ordering::SeqCst;
            // Announce first (the debt is consumed when the server's accept counter shows up).
            ep.self_conns.fetch_add(1, SeqCst);
            if let Err(e) = listener_alive(addr, Duration::from_secs(2)).await {
                take_up_to(&ep.self_conns, 1);
                return Err(ProbeError(e));
            }
        } else {
            return Err(ProbeError("endpoint listener is not bound".into()));
        }
        let opts = StreamOptions {
            isolation: self.isolation.clone(),
            geo: self.geo.borrow().clone(),
        };
        let t0 = Instant::now();
        // Statistics count only probes that were actually attempted (not "engine not ready" /
        // "listener not bound" pre-checks).
        let attempt = tokio::time::timeout(self.timeout, self.engine.probe_exit(&opts)).await;
        let stat = |ok: bool, ms: Option<u32>| {
            if let Some(inner) = self.owner.upgrade() {
                inner.feed.probe(ok, ms);
            }
        };
        let exit = match attempt {
            Err(_) => {
                stat(false, None);
                return Err(ProbeError("exit probe timed out".into()));
            }
            Ok(Err(e)) => {
                stat(false, None);
                return Err(ProbeError(e.to_string()));
            }
            Ok(Ok(exit)) => exit,
        };
        let latency = t0.elapsed();
        stat(true, Some(latency.as_millis().min(u32::MAX as u128) as u32));
        Ok(ProbeResult {
            latency,
            exit: Some(exit),
        })
    }
}
