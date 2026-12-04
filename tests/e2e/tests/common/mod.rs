#![allow(dead_code)]
//! Shared harness: builds and spawns the real `cirquora-daemon` and `cirquora` binaries.

use cirquora_core::{Profile, Protocol, ProxyConfig};
use cirquora_ipc::{Endpoint, IpcClient, ProxyView};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"))
}

/// Separate target dir for the product binaries built by the tests (mock-only daemon), so that
/// they never overwrite a developer's default-feature (Arti) build in the shared target dir.
fn bins_dir() -> PathBuf {
    target_dir().join("e2e-bins")
}

/// Path of a product binary. Built on first use (mock-capable, no Tor engine needed) unless
/// `CIRQUORA_E2E_BIN_DIR` points at a directory that already holds `cirquora-daemon`/`cirquora`.
pub fn bin(name: &str) -> PathBuf {
    static BUILD: Once = Once::new();
    if let Some(d) = std::env::var_os("CIRQUORA_E2E_BIN_DIR") {
        return PathBuf::from(d).join(name);
    }
    BUILD.call_once(|| {
        // Two invocations: `--features` is not applied reliably to a package that is only
        // selected with `-p` next to another one. `mock-engine` is the dev-only feature that
        // provides `--engine mock`; it is absent from every default/release build.
        let build = |extra: &[&str]| {
            let st = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
                .args([
                    "build",
                    "--quiet",
                    "--target-dir",
                    bins_dir().to_str().unwrap(),
                    "--manifest-path",
                    repo_root().join("Cargo.toml").to_str().unwrap(),
                ])
                .args(extra)
                .status()
                .expect("cargo build of product binaries");
            assert!(st.success(), "building daemon/cli failed");
        };
        build(&[
            "-p",
            "cirquora-daemon",
            "--no-default-features",
            "--features",
            "mock-engine",
        ]);
        build(&["-p", "cirquora-cli"]);
    });
    bins_dir().join("debug").join(name)
}

/// Short temp dir (Unix socket paths are limited to ~104 bytes).
pub fn short_tempdir() -> tempfile::TempDir {
    let base = if Path::new("/tmp").is_dir() {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let dir = tempfile::Builder::new()
        .prefix("cqe")
        .tempdir_in(base)
        .unwrap();
    // The IPC layer only accepts socket directories that are private (0700) and ours.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    dir
}

/// Next candidate in this process's private slice of the non-ephemeral port space.
static NEXT_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
static PORTS: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
/// Process-unique free loopback port (tests run in parallel, in several processes, next to other
/// programs). Ports come from below every OS ephemeral range (macOS 49152+, Linux 32768+; also clear of 10000-21000, where the benchmark scripts and local dev servers listen) so a
/// client socket cannot grab one between the probe and the daemon binding it; the starting point
/// depends on the pid so concurrent test processes do not walk the same sequence.
pub fn free_port() -> u16 {
    use std::sync::atomic::Ordering::SeqCst;
    let set = PORTS.get_or_init(|| Mutex::new(HashSet::new()));
    NEXT_PORT
        .compare_exchange(0, random_port_start(), SeqCst, SeqCst)
        .ok();
    loop {
        let mut p = NEXT_PORT.fetch_add(PORT_STRIDE, SeqCst);
        if p >= 32_000 {
            NEXT_PORT.store(23_000, SeqCst);
            p = 23_000;
        }
        if claim_port(p) && nothing_listens(p) && set.lock().unwrap().insert(p) {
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

pub struct CliOut {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct Daemon {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub sock: PathBuf,
    pub envs: Vec<(String, String)>,
    pub log: String,
    child: Option<Child>,
    starts: u32,
}

impl Daemon {
    pub fn new() -> Self {
        Self::in_dir(short_tempdir())
    }
    pub fn in_dir(dir: tempfile::TempDir) -> Self {
        let data = dir.path().join("data");
        let sock = dir.path().join("run").join("d.sock");
        Daemon {
            dir,
            data,
            sock,
            envs: vec![],
            log: "info".into(),
            child: None,
            starts: 0,
        }
    }
    pub fn db(&self) -> PathBuf {
        self.data.join("cirquora.db")
    }
    pub fn endpoint(&self) -> Endpoint {
        Endpoint::from_path(&self.sock)
    }
    pub fn pid(&self) -> u32 {
        self.child.as_ref().expect("daemon not running").id()
    }
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.as_mut().map(|c| c.try_wait()), Some(Ok(None)))
    }
    fn out_path(&self, which: &str) -> PathBuf {
        self.dir.path().join(format!("daemon-{which}.log"))
    }
    /// Everything the daemon printed so far, across restarts (stdout + stderr).
    pub fn logs(&self) -> String {
        let mut s = String::new();
        for w in ["out", "err"] {
            s += &std::fs::read_to_string(self.out_path(w)).unwrap_or_default();
        }
        s
    }
    /// Spawn the daemon process without waiting for readiness.
    pub fn spawn(&mut self) {
        assert!(self.child.is_none(), "already running");
        self.starts += 1;
        let open = |w: &str| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.out_path(w))
                .unwrap()
        };
        let mut c = Command::new(bin("cirquora-daemon"));
        c.args(["run", "--engine", "mock", "--data-dir"])
            .arg(&self.data)
            .arg("--socket")
            .arg(&self.sock)
            .env("RUST_LOG", &self.log)
            .env("CIRQUORA_DATA_DIR", &self.data)
            .stdout(Stdio::from(open("out")))
            .stderr(Stdio::from(open("err")));
        for (k, v) in &self.envs {
            c.env(k, v);
        }
        self.child = Some(c.spawn().expect("spawn daemon"));
    }
    pub async fn start(&mut self) -> IpcClient {
        self.spawn();
        self.wait_ready().await
    }
    pub async fn wait_ready(&mut self) -> IpcClient {
        let t = Instant::now();
        loop {
            if let Ok(c) = IpcClient::connect(&self.endpoint()).await {
                if c.ping().await.is_ok() {
                    return c;
                }
            }
            if let Some(Ok(Some(st))) = self.child.as_mut().map(|c| c.try_wait()) {
                panic!("daemon exited early: {st:?}\n{}", self.logs());
            }
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "daemon did not come up\n{}",
                self.logs()
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
    pub async fn client(&self) -> IpcClient {
        IpcClient::connect(&self.endpoint()).await.unwrap()
    }
    /// SIGKILL (crash simulation). Leaves the socket file behind like a real crash.
    pub fn kill9(&mut self) {
        let mut c = self.child.take().expect("daemon not running");
        c.kill().unwrap();
        let _ = c.wait();
    }
    /// SIGTERM and wait (bounded).
    pub fn terminate(&mut self) -> std::process::ExitStatus {
        let mut c = self.child.take().expect("daemon not running");
        let _ = Command::new("kill")
            .args(["-TERM", &c.id().to_string()])
            .status();
        let t = Instant::now();
        loop {
            if let Some(s) = c.try_wait().unwrap() {
                return s;
            }
            if t.elapsed() > Duration::from_secs(20) {
                let _ = c.kill();
                panic!("daemon ignored SIGTERM\n{}", self.logs());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    /// Wait for a daemon that is expected to exit by itself (startup refusal).
    pub fn wait_exit(&mut self, secs: u64) -> std::process::ExitStatus {
        let mut c = self.child.take().expect("daemon not running");
        let t = Instant::now();
        loop {
            if let Some(s) = c.try_wait().unwrap() {
                return s;
            }
            if t.elapsed() > Duration::from_secs(secs) {
                let _ = c.kill();
                panic!("daemon did not exit\n{}", self.logs());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    pub fn cli_command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(bin("cirquora"));
        c.arg("--json")
            .arg("--no-color")
            .arg("--socket")
            .arg(&self.sock)
            .args(args)
            .env("CIRQUORA_DATA_DIR", &self.data);
        c
    }
    pub fn cli(&self, args: &[&str]) -> CliOut {
        let o = self.cli_command(args).output().expect("run cli");
        CliOut {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }
    /// `cirquora config import <file>` of a profile holding `proxies`.
    pub fn import(&self, proxies: Vec<ProxyConfig>) -> CliOut {
        let mut p = Profile::empty();
        p.proxies = proxies;
        self.import_text(&serde_json::to_string_pretty(&p).unwrap(), "json")
    }
    pub fn import_text(&self, text: &str, ext: &str) -> CliOut {
        let f = self
            .dir
            .path()
            .join(format!("import-{}.{ext}", self.starts));
        std::fs::write(&f, text).unwrap();
        self.cli(&["config", "import", f.to_str().unwrap()])
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub fn proxy(name: &str, port: u16, auto_start: bool) -> ProxyConfig {
    let mut p = ProxyConfig::new(name, port, Protocol::Socks5);
    p.auto_start = auto_start;
    p
}

pub async fn list(c: &IpcClient) -> Vec<ProxyView> {
    c.call(cirquora_ipc::Command::ListProxies).await.unwrap()
}

pub async fn wait_for<F, Fut>(what: &str, secs: u64, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    // Upper bounds only decide when to give up; scale them (CIRQUORA_TEST_TIMEOUT_SCALE, default
    // 4) so a loaded machine does not fail a slow-but-correct run.
    let scale = std::env::var("CIRQUORA_TEST_TIMEOUT_SCALE")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(4)
        .max(1);
    let t = Instant::now();
    loop {
        if f().await {
            return;
        }
        assert!(
            t.elapsed() < Duration::from_secs(secs.saturating_mul(scale)),
            "timed out: {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// SOCKS5 CONNECT (domain target) through `port`; the mock engine answers with an in-memory echo.
pub async fn socks_connect(port: u16, user: Option<(&str, &str)>) -> Result<TcpStream, String> {
    let e = |e: std::io::Error| e.to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.map_err(e)?;
    s.write_all(if user.is_some() {
        &[5, 1, 2]
    } else {
        &[5, 1, 0]
    })
    .await
    .map_err(e)?;
    let mut r = [0u8; 2];
    tokio::time::timeout(Duration::from_secs(3), s.read_exact(&mut r))
        .await
        .map_err(|_| "handshake timeout")?
        .map_err(e)?;
    if r[1] == 2 {
        let (u, p) = user.ok_or("auth required")?;
        let mut m = vec![1, u.len() as u8];
        m.extend(u.as_bytes());
        m.push(p.len() as u8);
        m.extend(p.as_bytes());
        s.write_all(&m).await.map_err(e)?;
        let mut a = [0u8; 2];
        s.read_exact(&mut a).await.map_err(e)?;
        if a[1] != 0 {
            return Err("auth failed".into());
        }
    } else if r[1] != 0 {
        return Err(format!("method {}", r[1]));
    }
    let host = "echo.invalid";
    let mut req = vec![5, 1, 0, 3, host.len() as u8];
    req.extend(host.as_bytes());
    req.extend(80u16.to_be_bytes());
    s.write_all(&req).await.map_err(e)?;
    let mut h = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut h))
        .await
        .map_err(|_| "connect reply timeout")?
        .map_err(e)?;
    if h[1] != 0 {
        return Err(format!("reply {}", h[1]));
    }
    let skip = match h[3] {
        1 => 6,
        4 => 18,
        _ => 1,
    };
    let mut rest = vec![0u8; skip];
    s.read_exact(&mut rest).await.map_err(e)?;
    if h[3] == 3 {
        let mut d = vec![0u8; rest[0] as usize + 2];
        s.read_exact(&mut d).await.map_err(e)?;
    }
    Ok(s)
}

pub async fn echo_ok(s: &mut TcpStream) -> bool {
    if s.write_all(b"hello").await.is_err() {
        return false;
    }
    let mut b = [0u8; 5];
    matches!(
        tokio::time::timeout(Duration::from_secs(3), s.read_exact(&mut b)).await,
        Ok(Ok(_)) if &b == b"hello"
    )
}

/// True when a full SOCKS5 + echo round trip works through `port`.
pub async fn serves(port: u16) -> bool {
    match socks_connect(port, None).await {
        Ok(mut s) => echo_ok(&mut s).await,
        Err(_) => false,
    }
}
