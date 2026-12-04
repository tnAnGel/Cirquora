#![allow(dead_code)]

use cirquora_core::{
    CirquoraError, HealthState, Protocol, ProxyConfig, ProxyId, RecoverySettings, Result,
};
use cirquora_daemon::{Manager, ManagerConfig};
use cirquora_engine::{MockBehavior, MockEngine};
use cirquora_health::{IntervalConfig, PassiveConfig, SupervisorConfig};
use cirquora_ipc::ProxyView;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub struct Env {
    pub dir: tempfile::TempDir,
    pub mgr: Manager,
    pub engine: Arc<MockEngine>,
}

impl Env {
    pub fn db(&self) -> PathBuf {
        self.dir.path().join("cirquora.db")
    }
}

pub fn fast_supervisor() -> SupervisorConfig {
    SupervisorConfig {
        interval: IntervalConfig {
            fast: Duration::from_millis(30),
            normal: Duration::from_millis(50),
            max: Duration::from_millis(100),
            growth: 1.2,
            jitter_ratio: 0.1,
        },
        passive: PassiveConfig::default(),
        probe_timeout: Duration::from_secs(2),
        start_timeout: Duration::from_secs(10),
        stop_timeout: Duration::from_secs(3),
        failure_threshold: 2,
        healthy_reset_after: Duration::from_secs(1),
        // Long-tail auto-recovery cadence, scaled down for tests.
        long_tail_min: Duration::from_millis(150),
        long_tail_max: Duration::from_millis(250),
        ..SupervisorConfig::default()
    }
}

pub fn test_config(db: &Path, engine: Arc<MockEngine>) -> ManagerConfig {
    let mut c = ManagerConfig::new(db, engine);
    c.supervisor = Some(fast_supervisor());
    c.engine_retry_cooldown = Duration::from_millis(10);
    c.proxy_shutdown_grace = Duration::from_millis(300);
    c.shutdown_deadline = Duration::from_secs(10);
    c.sample_interval = Duration::from_millis(50);
    c
}

pub fn mock() -> Arc<MockEngine> {
    MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_millis(5),
        ..MockBehavior::default()
    })
}

pub async fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mgr = Manager::open(test_config(&dir.path().join("cirquora.db"), engine.clone()))
        .await
        .unwrap();
    Env { dir, mgr, engine }
}

pub async fn reopen(env: Env) -> Env {
    let Env { dir, mgr, .. } = env;
    mgr.shutdown().await;
    drop(mgr);
    let engine = mock();
    let mgr = Manager::open(test_config(&dir.path().join("cirquora.db"), engine.clone()))
        .await
        .unwrap();
    Env { dir, mgr, engine }
}

/// Bounded recovery WITHOUT auto-recover: `Failed` stays failed (the legacy, sticky behaviour).
pub fn fast_recovery(max_attempts: u32) -> RecoverySettings {
    RecoverySettings {
        enabled: true,
        max_attempts,
        base_backoff_ms: 30,
        max_backoff_ms: 100,
        auto_recover: false,
    }
}

/// Same fast attempts, then the (test-scaled) long-tail auto-recovery.
pub fn auto_recovery(max_attempts: u32) -> RecoverySettings {
    RecoverySettings {
        auto_recover: true,
        ..fast_recovery(max_attempts)
    }
}

static NEXT_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// Process-unique, currently free loopback port (tests run in parallel, also across processes).
/// Taken from below every OS ephemeral range (macOS 49152+, Linux 32768+; also clear of 10000-21000, where the benchmark scripts and local dev servers listen) so client sockets
/// cannot grab it before the endpoint binds it; the start depends on the pid so concurrent test
/// processes do not walk the same sequence.
pub async fn fresh_port() -> u16 {
    use std::sync::atomic::Ordering::SeqCst;
    NEXT_PORT
        .compare_exchange(0, random_port_start(), SeqCst, SeqCst)
        .ok();
    loop {
        let mut p = NEXT_PORT.fetch_add(PORT_STRIDE, SeqCst);
        if p >= 32_000 {
            NEXT_PORT.store(23_000, SeqCst);
            p = 23_000;
        }
        if claim_port(p) && nothing_listens(p) {
            return p;
        }
    }
}

/// Distance between consecutive handed-out ports. `Manager::suggest_port` (and anything else that
/// scans upward for "the next free port") momentarily binds neighbours; with adjacent numbers it
/// would grab a port another parallel test has probed but not yet bound.
const PORT_STRIDE: u16 = 16;

/// Per-process pseudo-random start inside 23000..32000 (pid and clock mixed; consecutive pids
/// must not map to adjacent slices).
fn random_port_start() -> u16 {
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let h = (std::process::id() as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(ns.wrapping_mul(0xD6E8_FEB8_6659_FD93));
    23_000 + ((h >> 33) % 8_500) as u16
}

/// "Is something listening on this port?" without creating a listening socket of our own: a probe
/// listener is briefly visible to concurrently spawned child processes (descriptor inheritance
/// window), which would keep the port busy after the probe was dropped. A refused connection
/// means free.
fn nothing_listens(p: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
        std::time::Duration::from_millis(200),
    )
    .is_err()
}

/// Cross-process claim on a port: tests of several processes (parallel runs, CI shards) must
/// not hand out the same number. The claim is a file named after the port that holds the owner's
/// pid. A claim stays valid for 90 s (and for the whole run of the process that made it), so a
/// port that just served connections (TIME_WAIT: a plain bind by the daemon fails with "address in use")
/// is not recycled by the next test process.
fn claim_port(p: u16) -> bool {
    use std::io::Write;
    // A fixed location, not `temp_dir()`: sessions of the same user can have different TMPDIRs.
    #[cfg(unix)]
    let base = std::path::PathBuf::from("/tmp");
    #[cfg(not(unix))]
    let base = std::env::temp_dir();
    let dir = base.join("cirquora-test-ports");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(p.to_string());
    for _ in 0..3 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                let _ = write!(f, "{}", std::process::id());
                return true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let fresh = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .map(|e| e < std::time::Duration::from_secs(90))
                    .unwrap_or(true);
                // No process spawn here (e.g. `kill -0`): a fork copies every open descriptor
                // until exec, which keeps a just-closed probe listener's port busy for a moment.
                let ours = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    == Some(std::process::id());
                if fresh || ours {
                    return false;
                }
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => return true, // cannot claim (read-only tmp): fall back to the bind probe
        }
    }
    false
}

pub async fn new_proxy(_mgr: &Manager, name: &str) -> ProxyConfig {
    ProxyConfig::new(name, fresh_port().await, Protocol::Socks5)
}

pub async fn create(mgr: &Manager, name: &str) -> ProxyView {
    let p = new_proxy(mgr, name).await;
    mgr.create_proxy(p).await.unwrap()
}

/// Upper bounds in tests are generous by default and scalable (`CIRQUORA_TEST_TIMEOUT_SCALE`,
/// default 4): they only decide when to give up, so a loaded CI machine or many parallel
/// builds must not turn a slow-but-correct run into a failure.
pub fn scaled(secs: u64) -> u64 {
    let k = std::env::var("CIRQUORA_TEST_TIMEOUT_SCALE")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(4)
        .max(1);
    secs.saturating_mul(k)
}

pub async fn wait_state(
    mgr: &Manager,
    id: &ProxyId,
    want: impl Fn(HealthState) -> bool,
    secs: u64,
) -> HealthState {
    let secs = scaled(secs);
    let t = Instant::now();
    loop {
        let s = mgr.get_proxy(id).unwrap().status.state;
        if want(s) {
            return s;
        }
        if t.elapsed() > Duration::from_secs(secs) {
            panic!("timed out waiting for state, last = {s:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Poll states at high rate until `want` is observed; returns every distinct state seen.
pub async fn observe_until(
    mgr: &Manager,
    id: &ProxyId,
    want: impl Fn(HealthState) -> bool,
    secs: u64,
) -> Vec<HealthState> {
    let secs = scaled(secs);
    let t = Instant::now();
    let mut seen: Vec<HealthState> = vec![];
    loop {
        let s = mgr.get_proxy(id).unwrap().status.state;
        if seen.last() != Some(&s) {
            seen.push(s);
        }
        if want(s) {
            return seen;
        }
        if t.elapsed() > Duration::from_secs(secs) {
            panic!("timed out; saw {seen:?}");
        }
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
}

pub async fn port_is_free(port: u16) -> bool {
    tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .is_ok()
}

pub fn is_code(r: &Result<impl std::fmt::Debug>, code: &str) -> bool {
    matches!(r, Err(e) if e.code() == code)
}

pub fn err_code<T: std::fmt::Debug>(r: Result<T>) -> &'static str {
    match r {
        Err(e) => e.code(),
        Ok(v) => panic!("expected error, got {v:?}"),
    }
}

/// SOCKS5 CONNECT to a domain through the proxy. Returns the stream when the reply is success.
pub async fn socks_connect(
    addr: std::net::SocketAddr,
    domain: &str,
    port: u16,
    auth: Option<(&str, &str)>,
) -> std::result::Result<TcpStream, String> {
    let mut s = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
    let methods: &[u8] = if auth.is_some() {
        &[5, 1, 2]
    } else {
        &[5, 1, 0]
    };
    s.write_all(methods).await.map_err(|e| e.to_string())?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r).await.map_err(|e| e.to_string())?;
    if r[1] == 2 {
        let (u, p) = auth.ok_or("auth required")?;
        let mut m = vec![1, u.len() as u8];
        m.extend(u.as_bytes());
        m.push(p.len() as u8);
        m.extend(p.as_bytes());
        s.write_all(&m).await.map_err(|e| e.to_string())?;
        let mut a = [0u8; 2];
        s.read_exact(&mut a).await.map_err(|e| e.to_string())?;
        if a[1] != 0 {
            return Err("auth failed".into());
        }
    } else if r[1] != 0 {
        return Err(format!("method {}", r[1]));
    }
    let mut req = vec![5, 1, 0, 3, domain.len() as u8];
    req.extend(domain.as_bytes());
    req.extend(port.to_be_bytes());
    s.write_all(&req).await.map_err(|e| e.to_string())?;
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await.map_err(|e| e.to_string())?;
    if h[1] != 0 {
        return Err(format!("reply {}", h[1]));
    }
    let skip = match h[3] {
        1 => 6,
        4 => 18,
        _ => 1,
    };
    let mut rest = vec![0u8; skip];
    s.read_exact(&mut rest).await.map_err(|e| e.to_string())?;
    if h[3] == 3 {
        let mut d = vec![0u8; rest[0] as usize + 2];
        s.read_exact(&mut d).await.map_err(|e| e.to_string())?;
    }
    Ok(s)
}

pub async fn echo_roundtrip(s: &mut TcpStream) -> bool {
    if s.write_all(b"hello").await.is_err() {
        return false;
    }
    let mut b = [0u8; 5];
    matches!(
        tokio::time::timeout(Duration::from_secs(2), s.read_exact(&mut b)).await,
        Ok(Ok(_)) if &b == b"hello"
    )
}

pub fn fd_count() -> Option<usize> {
    for d in ["/proc/self/fd", "/dev/fd"] {
        if let Ok(rd) = std::fs::read_dir(d) {
            return Some(rd.count());
        }
    }
    None
}

#[allow(unused)]
pub fn _e(_: CirquoraError) {}
