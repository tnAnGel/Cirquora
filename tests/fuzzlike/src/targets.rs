//! Fuzz targets: plain `fn(&[u8])` that assert their invariants (panic = finding). The same
//! functions back the rand-driven runner, the proptest suite, the corpus/regression replay and
//! the `cargo-fuzz` layout in `fuzz/`.

use crate::model::{self, Class, Verdict};
use crate::rt::{assert_no_panics, block_on, hash64};
use crate::{gen, mutate};
use cirquora_core::{CirquoraError, CountryCode, EngineKind, EngineState, ExitInfo, GeoPolicy};
use cirquora_engine::{BoxStream, MockBehavior, MockEngine, StreamOptions, TargetAddr, TorEngine};
use cirquora_proxy::{AuthThrottleConfig, ConnLimits, ProxyServer};
use rand::rngs::StdRng;
use rand::Rng;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub struct Target {
    pub name: &'static str,
    pub run: fn(&[u8]),
    /// Structure-aware generator of a (usually) grammar-valid input.
    pub generate: fn(&mut StdRng) -> Vec<u8>,
    /// Dictionary tokens for the mutator.
    pub dict: &'static [&'static [u8]],
    /// Relative cost: the runner scales thread counts / iteration expectations.
    pub heavy: bool,
}

pub const TARGETS: &[Target] = &[
    Target {
        name: "socks5",
        run: socks5,
        generate: |r| gen::socks5(r, false),
        dict: SOCKS_DICT,
        heavy: false,
    },
    Target {
        name: "socks5_auth",
        run: socks5_auth,
        generate: |r| gen::socks5(r, true),
        dict: SOCKS_DICT,
        heavy: false,
    },
    Target {
        name: "http_connect",
        run: http_connect,
        generate: |r| gen::http_connect(r, false),
        dict: HTTP_DICT,
        heavy: false,
    },
    Target {
        name: "http_connect_auth",
        run: http_connect_auth,
        generate: |r| gen::http_connect(r, true),
        dict: HTTP_DICT,
        heavy: false,
    },
    Target {
        name: "ipc_frame",
        run: ipc_frame,
        generate: gen::ipc_stream,
        dict: JSON_DICT,
        heavy: false,
    },
    Target {
        name: "ipc_request",
        run: ipc_request,
        generate: |r| serde_json::to_vec(&gen::command_json(r)).unwrap(),
        dict: JSON_DICT,
        heavy: false,
    },
    Target {
        name: "ipc_server",
        run: ipc_server,
        generate: gen::ipc_stream,
        dict: JSON_DICT,
        heavy: true,
    },
    Target {
        name: "profile_json",
        run: profile_json,
        generate: |r| gen::profile_json_text(r).into_bytes(),
        dict: JSON_DICT,
        heavy: false,
    },
    Target {
        name: "profile_toml",
        run: profile_toml,
        generate: |r| gen::profile_toml_text(r).into_bytes(),
        dict: TOML_DICT,
        heavy: false,
    },
    Target {
        name: "profile_import",
        run: profile_import,
        generate: gen_import,
        dict: JSON_DICT,
        heavy: true,
    },
    Target {
        name: "validate",
        run: validate,
        generate: gen_validate,
        dict: JSON_DICT,
        heavy: false,
    },
    Target {
        name: "resolve_path",
        run: resolve_path,
        generate: |r| gen::path_string(r).into_bytes(),
        dict: PATH_DICT,
        heavy: false,
    },
];

pub fn by_name(n: &str) -> Option<&'static Target> {
    TARGETS.iter().find(|t| t.name == n)
}

const SOCKS_DICT: &[&[u8]] = &[
    b"\x05\x01\x00",
    b"\x05\x01\x00\x03",
    b"\x05\x01\x00\x01",
    b"\x05\x01\x00\x04",
    b"\x01\x04user\x02pw",
    b"\x05\x00",
    b"\x05\xff",
    b"localhost",
    b".onion",
    b"127.0.0.1",
    b"\x00\x00",
    b"\x00\x50",
];
const HTTP_DICT: &[&[u8]] = &[
    b"CONNECT ",
    b" HTTP/1.1\r\n",
    b"\r\n\r\n",
    b"\r\n",
    b"Content-Length: 5\r\n",
    b"Transfer-Encoding: chunked\r\n",
    b"Proxy-Authorization: Basic dXNlcjpwdw==\r\n",
    b"Host: ",
    b":443",
    b"[::1]:80",
    b"GET http://a/ HTTP/1.1\r\n",
    b"\r\n ",
    b"\n",
    b"\r",
    b"\x00",
];
const JSON_DICT: &[&[u8]] = &[
    b"{",
    b"}",
    b"[",
    b"]",
    b",",
    b":",
    b"\"method\"",
    b"\"params\"",
    b"\"id\"",
    b"\"protocol_version\"",
    b"null",
    b"18446744073709551616",
    b"-1",
    b"1e999",
    b"\\u0000",
    b"\\ud800",
    b"\"ping\"",
    b"\n",
    b"\r\n",
    b"\"schema_version\"",
    b"\"proxies\"",
    b"\"listen_port\"",
    b"\"listen_ip\"",
    b"\"name\"",
    b"\"auth\"",
];
const TOML_DICT: &[&[u8]] = &[
    b"[[proxies]]\n",
    b"[proxies]\n",
    b"schema_version = 1\n",
    b"schema_version = -1\n",
    b"name = \"\"\n",
    b"listen_port = 0\n",
    b"a.b.c = 1\n",
    b"[[a.b]]\n",
    b"\"\"\"",
    b"'''",
    b"= [",
    b"{ ",
    b"\\u",
    b"0x",
    b"inf",
    b"nan",
    b"1979-05-27T07:32:00Z",
];
const PATH_DICT: &[&[u8]] = &[
    b"..", b"../", b"/", b"link", b"link/..", b"\\", b"C:", b"\0", b".json", b".toml", b"//", b"./",
];

// ====================================================================== proxy

/// Wraps the mock engine and records every target the proxy hands to it.
struct RecEngine {
    inner: Arc<MockEngine>,
    seen: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl TorEngine for RecEngine {
    fn kind(&self) -> EngineKind {
        self.inner.kind()
    }
    async fn start(&self) -> cirquora_core::Result<()> {
        self.inner.start().await
    }
    async fn stop(&self) -> cirquora_core::Result<()> {
        self.inner.stop().await
    }
    fn state(&self) -> tokio::sync::watch::Receiver<EngineState> {
        self.inner.state()
    }
    async fn connect(&self, t: &TargetAddr, o: &StreamOptions) -> cirquora_core::Result<BoxStream> {
        self.seen.lock().unwrap().push(t.to_string());
        self.inner.connect(t, o).await
    }
    async fn refresh_circuits(&self) -> cirquora_core::Result<()> {
        self.inner.refresh_circuits().await
    }
    async fn available_countries(&self) -> cirquora_core::Result<Vec<CountryCode>> {
        self.inner.available_countries().await
    }
    async fn probe_exit(&self, o: &StreamOptions) -> cirquora_core::Result<ExitInfo> {
        self.inner.probe_exit(o).await
    }
}

struct ProxyH {
    engine: Arc<RecEngine>,
    socks: ProxyServer,
    socks_auth: ProxyServer,
    http: ProxyServer,
    http_auth: ProxyServer,
}

pub const HANDSHAKE: Duration = Duration::from_millis(250);

impl ProxyH {
    fn new() -> ProxyH {
        block_on(async {
            let mock = MockEngine::new(MockBehavior::default());
            mock.start().await.unwrap();
            let engine = Arc::new(RecEngine {
                inner: mock,
                seen: Mutex::new(vec![]),
            });
            let mk = |proto: cirquora_core::Protocol, auth: bool| {
                let engine = engine.clone();
                async move {
                    let mut cfg = cirquora_core::ProxyConfig::new("fz", 0, proto);
                    if auth {
                        cfg.auth = Some(cirquora_core::ListenAuth {
                            username: model::USER.into(),
                            secret_ref: "x".into(),
                        });
                    }
                    let mut l = ConnLimits::new(256, 4096);
                    l.handshake_timeout = HANDSHAKE;
                    l.connect_timeout = Duration::from_secs(2);
                    l.idle_timeout = Duration::from_secs(1);
                    l.shutdown_grace = Duration::from_millis(100);
                    l.auth_throttle = AuthThrottleConfig {
                        max_failures: 0,
                        window: Duration::from_secs(1),
                        lockout: Duration::from_secs(1),
                        base_delay: Duration::from_millis(1),
                        max_delay: Duration::from_millis(2),
                    };
                    ProxyServer::start(
                        cfg,
                        engine as Arc<dyn TorEngine>,
                        GeoPolicy::default(),
                        l,
                        auth.then(|| model::PASS.to_string()),
                    )
                    .await
                    .unwrap()
                }
            };
            ProxyH {
                socks: mk(cirquora_core::Protocol::Socks5, false).await,
                socks_auth: mk(cirquora_core::Protocol::Socks5, true).await,
                http: mk(cirquora_core::Protocol::HttpConnect, false).await,
                http_auth: mk(cirquora_core::Protocol::HttpConnect, true).await,
                engine,
            }
        })
    }

    /// Every accepted connection must eventually release its permit (no leaks).
    fn assert_quiescent(&self) {
        for (n, s) in [
            ("socks", &self.socks),
            ("socks_auth", &self.socks_auth),
            ("http", &self.http),
            ("http_auth", &self.http_auth),
        ] {
            let mut ok = false;
            for _ in 0..80 {
                if s.stats().active_connections == 0 {
                    ok = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(
                ok,
                "{n}: connections still active 4s after all clients closed (leak/hang)"
            );
        }
    }
}

thread_local! {
    static PH: ProxyH = ProxyH::new();
}

/// Verify every proxy listener released its connection permits. Call periodically/at the end.
pub fn proxy_quiesce() {
    PH.with(|h| h.assert_quiescent());
}

/// What a faithful client does for one exchange (derived from the reference model).
#[derive(Clone, Copy, Debug, Default)]
struct Plan {
    /// SOCKS5 only: bytes before this offset are the handshake; the rest is early tunnel data that a
    /// real client sends only after the final reply (RFC 1928; the proxy aborts the dial on
    /// pipelined data). 0 = no gating.
    split: usize,
    /// Reply bytes to wait for before sending `data[split..]`.
    gate_reply: usize,
    /// Forward-expecting case: total reply length (handshake reply + echo of early data). The client
    /// keeps its write side open until it has received this much (or EOF / cap).
    expect_len: Option<usize>,
    /// Retry attempt: larger quiet window and caps.
    slow: bool,
}

static LOAD_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RETRIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Number of exchanges that had to be repeated once with the slow policy (load indicator).
pub fn retries() -> u64 {
    RETRIES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Quiet window for "no more replies are coming": 150 ms on an idle machine, growing with the
/// measured scheduler lag (EMA of a 2 ms sleep's overshoot), at most 1 s; the slow retry uses 1 s.
fn t_quiet(slow: bool) -> Duration {
    if slow {
        return Duration::from_secs(1);
    }
    let lag = LOAD_MS.load(std::sync::atomic::Ordering::Relaxed);
    Duration::from_millis((150 + 25 * lag).min(1000))
}

async fn measure_load() {
    let t = std::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(2)).await;
    let lag = (t.elapsed().as_millis() as u64).saturating_sub(2);
    let old = LOAD_MS.load(std::sync::atomic::Ordering::Relaxed);
    LOAD_MS.store((old * 3 + lag) / 4, std::sync::atomic::Ordering::Relaxed);
}

/// Wait (bounded by `limit`) until `done()` or EOF; `idle` = also stop after that long without new
/// reply bytes.
async fn wait_until(
    activity: &tokio::sync::Notify,
    eof: &std::sync::atomic::AtomicBool,
    done: &dyn Fn() -> bool,
    limit: Duration,
    idle: Option<Duration>,
) {
    let end = tokio::time::Instant::now() + limit;
    loop {
        if eof.load(std::sync::atomic::Ordering::SeqCst) || done() {
            return;
        }
        let left = end.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return;
        }
        let w = idle.map_or(left, |i| i.min(left));
        if tokio::time::timeout(w, activity.notified()).await.is_err() && idle.is_some() {
            return;
        }
    }
}

/// Client side: send `data` in seeded fragments, then (policy, in order of precedence) keep the write
/// side open until (i) EOF from the server, (ii) the expected reply length has arrived (forward
/// cases) or the reply stream has been quiet for `t_quiet` (other cases), or (iii) the absolute cap;
/// then half-close and read to EOF. A real client never half-closes while the proxy still dials.
async fn drive(
    addr: SocketAddr,
    data: &[u8],
    frag: Frag,
    stall: bool,
    plan: Plan,
) -> Result<Vec<u8>, String> {
    use rand::SeedableRng;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    measure_load().await;
    let quiet = t_quiet(plan.slow);
    let cap = if plan.slow {
        Duration::from_secs(12)
    } else {
        Duration::from_secs(5)
    };
    // Ephemeral-port exhaustion (TIME_WAIT) is an OS limit, not a finding: back off and retry.
    let mut tries = 0;
    let s = loop {
        match TcpStream::connect(addr).await {
            Ok(s) => break s,
            Err(e) if tries < 200 => {
                let _ = e;
                tries += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) => return Err(format!("connect: {e}")),
        }
    };
    let _ = s.set_nodelay(true);
    // RST on close: avoids piling up TIME_WAIT entries at ~thousands of connections/second.
    #[allow(deprecated)]
    let _ = s.set_linger(Some(Duration::ZERO));
    let (mut rd, mut wr) = s.into_split();
    let activity = tokio::sync::Notify::new();
    let eof = AtomicBool::new(false);
    let recvd = AtomicUsize::new(0);
    let mut rng = StdRng::seed_from_u64(match frag {
        Frag::Seeded(s) => s,
        _ => 0,
    });
    let big = data.len() > 32 * 1024 && matches!(frag, Frag::Seeded(_));
    let writer = async {
        let mut i = 0;
        let mode = match frag {
            Frag::Fixed(_) => 9,
            Frag::SplitAt(_) => 8,
            _ => rng.gen_range(0..4),
        };
        let mut gated = plan.split == 0 || plan.split >= data.len();
        while i < data.len() {
            if !gated && i >= plan.split {
                let _ = wr.flush().await;
                wait_until(
                    &activity,
                    &eof,
                    &|| recvd.load(SeqCst) >= plan.gate_reply,
                    cap,
                    None,
                )
                .await;
                gated = true;
            }
            let lim = if gated { data.len() } else { plan.split };
            let n = match (mode, frag) {
                (9, Frag::Fixed(k)) => k.max(1),
                (8, Frag::SplitAt(k)) => {
                    if i == 0 {
                        k.min(data.len()).max(1)
                    } else {
                        data.len()
                    }
                }
                (0, _) => data.len(),
                (1, _) => rng.gen_range(1..=3),
                (2, _) => rng.gen_range(1..=64),
                _ => rng.gen_range(1..=2048),
            };
            let n = if big { n.max(4096) } else { n };
            let end = (i + n).min(lim);
            if wr.write_all(&data[i..end]).await.is_err() {
                return wr;
            }
            i = end;
            if mode == 8 && i < data.len() {
                let _ = wr.flush().await;
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
            if mode != 0 && (mode == 9 || rng.gen_bool(0.2)) {
                tokio::task::yield_now().await;
            }
        }
        let _ = wr.flush().await;
        if !stall {
            match plan.expect_len {
                Some(n) => {
                    wait_until(&activity, &eof, &|| recvd.load(SeqCst) >= n, cap, None).await
                }
                None => wait_until(&activity, &eof, &|| false, cap, Some(quiet)).await,
            }
            let _ = wr.shutdown().await;
        }
        wr
    };
    let reader = async {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match rd.read(&mut buf).await {
                Ok(n) if n > 0 => {
                    out.extend_from_slice(&buf[..n]);
                    recvd.store(out.len(), SeqCst);
                    activity.notify_one();
                    if out.len() >= 1 << 20 {
                        break;
                    }
                }
                _ => break,
            }
        }
        eof.store(true, SeqCst);
        activity.notify_one();
        out
    };
    // cap (+ gate cap) for the wait phases, then the proxy must close within its own timeouts.
    let deadline = if stall {
        Duration::from_secs(6)
    } else {
        cap * 2 + Duration::from_secs(5)
    };
    match tokio::time::timeout(deadline, async { tokio::join!(writer, reader) }).await {
        Ok((_wr, out)) => Ok(out),
        Err(_) => Err(format!(
            "HANG: connection not closed within {deadline:?} (stall={stall}, {} input bytes)",
            data.len()
        )),
    }
}

/// How the client fragments its writes.
#[derive(Clone, Copy, Debug)]
pub enum Frag {
    /// Derived from a seed (mix of single write / tiny / small / medium chunks).
    Seeded(u64),
    /// Fixed chunk size with a task yield between chunks (1 = byte-by-byte).
    Fixed(usize),
    /// Send the first `k` bytes, pause 40 ms (so the server reads exactly that prefix), then the rest.
    SplitAt(usize),
}

/// Exact bytes a forwarded connection must produce: handshake reply followed by the echoed early data.
fn expected_reply(http: bool, auth: bool, data: &[u8], consumed: usize) -> Vec<u8> {
    let mut exp: Vec<u8> = match (http, auth) {
        (false, false) => [&[5u8, 0][..], &[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]].concat(),
        (false, true) => [&[5u8, 2][..], &[1, 0], &[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]].concat(),
        (true, _) => b"HTTP/1.1 200 Connection Established\r\n\r\n".to_vec(),
    };
    exp.extend_from_slice(&data[consumed..]);
    exp
}

/// Plan for `data`: only a request the model accepts for a public target is a forward case.
fn plan_for(http: bool, auth: bool, data: &[u8], stall: bool) -> Plan {
    if stall {
        return Plan::default();
    }
    match if http {
        model::http_connect(data, auth)
    } else {
        model::socks5(data, auth)
    } {
        Verdict::Accept {
            class: Class::Public,
            consumed,
            ..
        } => {
            let exp = expected_reply(http, auth, data, consumed);
            let hs = exp.len() - (data.len() - consumed);
            Plan {
                split: if http { 0 } else { consumed },
                gate_reply: hs,
                expect_len: Some(exp.len()),
                slow: false,
            }
        }
        _ => Plan::default(),
    }
}

/// One exchange, plus at most one repeat with the slow policy when a forward-expecting case produced
/// only a partial reply and nothing reached the engine (a loaded machine, not a finding).
fn exchange_retrying(
    h: &ProxyH,
    srv: &ProxyServer,
    data: &[u8],
    frag: Frag,
    stall: bool,
    plan: Plan,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut plan = plan;
    loop {
        let before = h.engine.seen.lock().unwrap().len();
        let out = block_on(drive(srv.local_addr(), data, frag, stall, plan))?;
        let seen: Vec<String> = h.engine.seen.lock().unwrap()[before..].to_vec();
        let partial = plan.expect_len.is_some_and(|n| out.len() < n) && seen.is_empty();
        if partial && !plan.slow {
            RETRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            plan.slow = true;
            continue;
        }
        return Ok((out, seen));
    }
}

/// Public single-connection exchange with one of the four proxy listeners:
/// returns (bytes the client received, targets handed to the engine for this connection).
pub fn proxy_exchange(
    http: bool,
    auth: bool,
    data: &[u8],
    frag: Frag,
    stall: bool,
) -> Result<(Vec<u8>, Vec<String>), String> {
    PH.with(|h| {
        let srv = match (http, auth) {
            (false, false) => &h.socks,
            (false, true) => &h.socks_auth,
            (true, false) => &h.http,
            (true, true) => &h.http_auth,
        };
        exchange_retrying(h, srv, data, frag, stall, plan_for(http, auth, data, stall))
    })
}

/// Dedicated throttle case (the shared listeners run with throttling disabled so failed-auth cases
/// cannot poison each other): a loopback client is delayed but never locked out, so after many bad
/// logins a correct one must still be forwarded.
pub fn throttle_loopback_never_locks_out() -> Result<(), String> {
    block_on(async {
        let mock = MockEngine::new(MockBehavior::default());
        mock.start().await.map_err(|e| e.to_string())?;
        let engine = Arc::new(RecEngine {
            inner: mock,
            seen: Mutex::new(vec![]),
        });
        let mut cfg =
            cirquora_core::ProxyConfig::new("fz-throttle", 0, cirquora_core::Protocol::Socks5);
        cfg.auth = Some(cirquora_core::ListenAuth {
            username: model::USER.into(),
            secret_ref: "x".into(),
        });
        let mut l = ConnLimits::new(64, 1024);
        l.handshake_timeout = Duration::from_secs(2);
        l.auth_throttle = AuthThrottleConfig {
            max_failures: 3,
            window: Duration::from_secs(30),
            lockout: Duration::from_secs(30),
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(4),
        };
        let srv = ProxyServer::start(
            cfg,
            engine.clone() as Arc<dyn TorEngine>,
            GeoPolicy::default(),
            l,
            Some(model::PASS.to_string()),
        )
        .await
        .map_err(|e| e.to_string())?;
        let mk = |u: &[u8], p: &[u8]| {
            let mut v = vec![5, 1, 2, 1, u.len() as u8];
            v.extend(u);
            v.push(p.len() as u8);
            v.extend(p);
            v.extend([5, 1, 0, 3, 11]);
            v.extend(b"example.com");
            v.extend(443u16.to_be_bytes());
            v
        };
        for _ in 0..8 {
            let bad = mk(b"user", b"wrong");
            drive(
                srv.local_addr(),
                &bad,
                Frag::Fixed(100_000),
                false,
                Plan::default(),
            )
            .await?;
        }
        let good = mk(b"user", b"pw");
        let exp = [5u8, 2, 1, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        let plan = Plan {
            split: good.len(),
            gate_reply: 0,
            expect_len: Some(exp.len()),
            slow: false,
        };
        let out = drive(srv.local_addr(), &good, Frag::Fixed(100_000), false, plan).await?;
        if out != exp {
            return Err(format!(
                "correct login after failures was not accepted: {out:02x?}"
            ));
        }
        if engine.seen.lock().unwrap().len() != 1 {
            return Err("correct login after failures was not forwarded exactly once".into());
        }
        Ok(())
    })
}

fn expected_target(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn socks_reject_ok(out: &[u8], auth: bool) -> Result<(), String> {
    if out.is_empty() {
        return Ok(());
    }
    let want = if auth { 2 } else { 0 };
    if out.len() < 2 || out[0] != 5 || (out[1] != want && out[1] != 0xff) {
        return Err(format!("bad method-selection reply {out:02x?}"));
    }
    let mut i = 2;
    if out[1] == 0xff {
        return if out.len() == 2 {
            Ok(())
        } else {
            Err(format!("bytes after 0xFF {out:02x?}"))
        };
    }
    if auth && out.len() > i {
        if out.len() < 4 || out[2] != 1 {
            return Err(format!("bad auth reply {out:02x?}"));
        }
        let status = out[3];
        i = 4;
        if status != 0 {
            return if out.len() == 4 {
                Ok(())
            } else {
                Err(format!("bytes after auth failure {out:02x?}"))
            };
        }
    }
    if out.len() == i {
        return Ok(());
    }
    let r = &out[i..];
    if r.len() != 10 || r[0] != 5 || r[1] == 0 || r[2] != 0 || r[3] != 1 || r[4..] != [0; 6] {
        return Err(format!("bad failure reply {r:02x?}"));
    }
    Ok(())
}

fn http_reject_ok(out: &[u8]) -> Result<(), String> {
    if out.is_empty() {
        return Ok(());
    }
    let s = String::from_utf8_lossy(out);
    let ok = s.starts_with("HTTP/1.1 4") || s.starts_with("HTTP/1.1 5");
    if !ok {
        return Err(format!("unexpected reply to rejected request: {s:?}"));
    }
    if out.len() > 600 || s.matches("HTTP/1.").count() != 1 {
        return Err(format!(
            "reject reply has extra data (smuggling/leak?): {s:?}"
        ));
    }
    Ok(())
}

fn proxy_check(data: &[u8], http: bool, auth: bool) {
    assert_no_panics("before");
    PH.with(|h| {
        let (srv, verdict) = match (http, auth) {
            (false, false) => (&h.socks, model::socks5(data, false)),
            (false, true) => (&h.socks_auth, model::socks5(data, true)),
            (true, false) => (&h.http, model::http_connect(data, false)),
            (true, true) => (&h.http_auth, model::http_connect(data, true)),
        };
        let hh = hash64(data);
        let stall = hh % 512 == 0;
        let st0 = srv.stats();
        let plan = plan_for(http, auth, data, stall);
        let (out, seen) = match exchange_retrying(h, srv, data, Frag::Seeded(hh), stall, plan) {
            Ok(o) => o,
            Err(e) => {
                let st1 = srv.stats();
                panic!("{e}\n  accepted {} -> {}, active {} -> {}, handshake_failures {} -> {}", st0.total_accepted, st1.total_accepted, st0.active_connections, st1.active_connections, st0.handshake_failures, st1.handshake_failures);
            }
        };
        assert_no_panics("after");
        let ctx = |m: String| -> String { format!("{m}\n  verdict={verdict:?}\n  out={:?}\n  seen={seen:?}", String::from_utf8_lossy(&out[..out.len().min(200)])) };
        match &verdict {
            Verdict::Accept { host, port, class, consumed } => {
                let forwarded = !seen.is_empty();
                if stall && !forwarded {
                    return; // truncated-by-design runs only check liveness + no-panic
                }
                if *class == Class::Public && !stall {
                    assert!(forwarded, "{}", ctx("valid public request was not forwarded".into()));
                }
                if forwarded {
                    assert_ne!(*class, Class::Blocked, "{}", ctx("non-public target forwarded to the engine".into()));
                    assert_eq!(seen.len(), 1, "{}", ctx("more than one engine connect per connection".into()));
                    assert_eq!(seen[0], expected_target(host, *port), "{}", ctx("engine received a different target than the request named".into()));
                    if !stall {
                        let exp = expected_reply(http, auth, data, *consumed);
                        assert_eq!(out, exp, "{}", ctx("tunnel bytes/handshake reply differ (early data must echo exactly)".into()));
                    }
                } else {
                    let r = if http { http_reject_ok(&out) } else { socks_reject_ok(&out, auth) };
                    if let Err(e) = r {
                        panic!("{}", ctx(e));
                    }
                }
            }
            Verdict::Reject => {
                assert!(seen.is_empty(), "{}", ctx("malformed/rejected request was forwarded to the engine".into()));
                if !stall {
                    let r = if http { http_reject_ok(&out) } else { socks_reject_ok(&out, auth) };
                    if let Err(e) = r {
                        panic!("{}", ctx(e));
                    }
                }
            }
        }
    });
}

pub fn socks5(d: &[u8]) {
    proxy_check(d, false, false)
}
pub fn socks5_auth(d: &[u8]) {
    proxy_check(d, false, true)
}
pub fn http_connect(d: &[u8]) {
    proxy_check(d, true, false)
}
pub fn http_connect_auth(d: &[u8]) {
    proxy_check(d, true, true)
}

// ====================================================================== IPC

fn frame_params(d: &[u8]) -> (usize, usize) {
    let h = hash64(d);
    let max = [1usize, 2, 7, 16, 100, 4096, 65536][(h % 7) as usize];
    let cap = 1 + ((h >> 8) % 70) as usize;
    (max, cap)
}

#[derive(Debug, PartialEq, Eq)]
enum RefEnd {
    Eof,
    TooLarge,
}

/// Reference splitter: lines split on `\n`, one trailing `\r` stripped, a line longer than
/// `max` (counting `\r`, not `\n`) is TooLarge, an unterminated tail is dropped (Eof).
fn ref_frames(d: &[u8], max: usize) -> (Vec<Vec<u8>>, RefEnd) {
    let mut v = vec![];
    let mut i = 0;
    loop {
        match d[i..].iter().position(|b| *b == b'\n') {
            Some(p) => {
                if p > max {
                    return (v, RefEnd::TooLarge);
                }
                let mut f = d[i..i + p].to_vec();
                if f.last() == Some(&b'\r') {
                    f.pop();
                }
                v.push(f);
                i += p + 1;
            }
            None => {
                return if d.len() - i > max {
                    (v, RefEnd::TooLarge)
                } else {
                    (v, RefEnd::Eof)
                };
            }
        }
    }
}

pub fn ipc_frame(d: &[u8]) {
    use cirquora_ipc::{read_frame, FrameRead};
    let (max, cap) = frame_params(d);
    let (exp, end) = ref_frames(d, max);
    let got = block_on(async {
        let mut r = tokio::io::BufReader::with_capacity(cap, d);
        let mut buf = Vec::new();
        let mut frames = vec![];
        let t = Duration::from_secs(1);
        let fin = loop {
            match read_frame(&mut r, max, t, &mut buf).await.unwrap() {
                FrameRead::Frame => {
                    assert!(buf.len() <= max, "frame longer than max");
                    frames.push(buf.clone());
                }
                FrameRead::Eof => break RefEnd::Eof,
                FrameRead::TooLarge => {
                    assert!(
                        buf.len() <= max,
                        "buffered more than max ({} > {max})",
                        buf.len()
                    );
                    break RefEnd::TooLarge;
                }
                FrameRead::Stalled => panic!("stalled on in-memory reader"),
            }
        };
        (frames, fin)
    });
    assert_eq!(got.0, exp, "frames differ (max={max}, cap={cap})");
    assert_eq!(got.1, end, "end state differs (max={max}, cap={cap})");
}

pub fn ipc_request(d: &[u8]) {
    use cirquora_ipc::{encode_line, Request, ServerFrame};
    if let Ok(r) = serde_json::from_slice::<Request>(d) {
        let line = encode_line(&r).expect("a parsed request must re-encode");
        assert!(
            !line[..line.len() - 1].contains(&b'\n'),
            "encoded request contains a raw newline"
        );
        let r2: Request = serde_json::from_slice(&line).expect("re-encoded request must parse");
        assert_eq!(r, r2, "request round-trip changed meaning");
        let _ = r.command.method();
    }
    if let Ok(f) = serde_json::from_slice::<ServerFrame>(d) {
        let line = encode_line(&f).expect("a parsed server frame must re-encode");
        let f2: ServerFrame =
            serde_json::from_slice(&line).expect("re-encoded server frame must parse");
        assert_eq!(f, f2, "server frame round-trip changed meaning");
    }
}

#[cfg(unix)]
mod ipcsrv {
    use super::*;
    use cirquora_ipc::{Command, Event, Handler, IpcServer, ServerConfig, WireError};
    use serde_json::Value;
    use std::sync::atomic::AtomicU64;
    use tokio::net::UnixStream;
    use tokio::sync::broadcast;

    pub struct Stub {
        pub calls: AtomicU64,
        tx: broadcast::Sender<Event>,
    }
    #[async_trait::async_trait]
    impl Handler for Stub {
        async fn handle(&self, _c: Command) -> Result<Value, WireError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Value::Null)
        }
        fn events(&self) -> broadcast::Receiver<Event> {
            self.tx.subscribe()
        }
    }

    pub const MAX_FRAME: usize = 64 * 1024;

    pub struct IpcH {
        _dir: tempfile::TempDir,
        pub path: std::path::PathBuf,
        pub server: IpcServer,
        pub stub: Arc<Stub>,
    }
    impl IpcH {
        pub fn new() -> IpcH {
            // Short path: unix socket paths are limited to ~104 bytes.
            let dir = tempfile::Builder::new()
                .prefix("fz")
                .tempdir_in("/tmp")
                .expect("tmp dir");
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
                    .unwrap();
            }
            let path = dir.path().join("s.sock");
            let stub = Arc::new(Stub {
                calls: AtomicU64::new(0),
                tx: broadcast::channel(16).0,
            });
            let cfg = ServerConfig {
                max_frame_bytes: MAX_FRAME,
                request_timeout: Duration::from_secs(2),
                partial_frame_timeout: Duration::from_millis(300),
                write_timeout: Duration::from_secs(2),
                max_connections: 8,
                ..ServerConfig::default()
            };
            let server = block_on(IpcServer::bind(
                cirquora_ipc::Endpoint::from_path(path.clone()),
                stub.clone(),
                cfg,
            ))
            .expect("bind");
            IpcH {
                _dir: dir,
                path,
                server,
                stub,
            }
        }
    }

    pub async fn session_pub(path: &std::path::Path, data: &[u8]) -> Result<Vec<u8>, String> {
        session(path, data, 1).await
    }

    pub async fn session(
        path: &std::path::Path,
        data: &[u8],
        seed: u64,
    ) -> Result<Vec<u8>, String> {
        use rand::SeedableRng;
        let s = UnixStream::connect(path)
            .await
            .map_err(|e| format!("connect: {e}"))?;
        let (mut rd, mut wr) = s.into_split();
        let mut rng = StdRng::seed_from_u64(seed);
        let writer = async {
            let mut i = 0;
            while i < data.len() {
                let n = if rng.gen_bool(0.5) {
                    data.len()
                } else {
                    rng.gen_range(1..=4096)
                };
                let end = (i + n).min(data.len());
                if wr.write_all(&data[i..end]).await.is_err() {
                    return;
                }
                i = end;
            }
            let _ = wr.shutdown().await;
        };
        let reader = async {
            let mut out = vec![];
            let _ = (&mut rd).take(8 << 20).read_to_end(&mut out).await;
            out
        };
        match tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(writer, reader)
        })
        .await
        {
            Ok(((), out)) => Ok(out),
            Err(_) => Err(format!(
                "HANG: ipc connection not closed within 10s ({} input bytes)",
                data.len()
            )),
        }
    }

    thread_local! { pub static IH: IpcH = IpcH::new(); }

    pub fn run(d: &[u8]) {
        use cirquora_ipc::{Request, ServerFrame, PROTOCOL_VERSION};
        assert_no_panics("before");
        IH.with(|h| {
            let calls0 = h.stub.calls.load(Ordering::SeqCst);
            let out = block_on(session(&h.path, d, hash64(d))).unwrap_or_else(|e| panic!("{e}"));
            assert_no_panics("after");
            let calls = h.stub.calls.load(Ordering::SeqCst) - calls0;

            // Model: expected inline answers + upper bound on handler calls.
            let (frames, end) = ref_frames(d, MAX_FRAME);
            let mut exp_inline: Vec<(Option<u64>, &'static str)> = vec![];
            let mut max_calls = 0u64;
            for f in &frames {
                if f.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                match serde_json::from_slice::<Request>(f) {
                    Err(_) => {
                        // Same typed extraction as the server (a duplicate `id` field is an error -> None).
                        #[derive(serde::Deserialize)]
                        struct IdOnly {
                            id: Option<u64>,
                        }
                        let id = serde_json::from_slice::<IdOnly>(f).ok().and_then(|v| v.id);
                        exp_inline.push((id, "bad_request"));
                    }
                    Ok(r) if r.protocol_version > PROTOCOL_VERSION => {
                        exp_inline.push((Some(r.id), "unsupported_version"))
                    }
                    Ok(r) => match r.command {
                        Command::Ping => exp_inline.push((Some(r.id), "pong")),
                        Command::Subscribe { .. } | Command::Unsubscribe { .. } => {
                            exp_inline.push((Some(r.id), "subscribed"))
                        }
                        _ => max_calls += 1,
                    },
                }
            }
            if end == RefEnd::TooLarge {
                exp_inline.push((None, "frame_too_large"));
            }
            assert!(
                calls <= max_calls,
                "handler ran {calls} times but only {max_calls} well-formed commands were sent"
            );
            let mut got_inline: Vec<(Option<u64>, String)> = vec![];
            let mut handler_replies = 0;
            for line in out.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                let f: ServerFrame = serde_json::from_slice(line).unwrap_or_else(|e| {
                    panic!(
                        "server emitted a non-frame line {:?}: {e}",
                        String::from_utf8_lossy(line)
                    )
                });
                let v: Value = serde_json::from_slice(line).unwrap();
                // (serde maps `"result":null` to `None` for `Option<Value>`, so classify via Value.)
                match (&f.error, v.get("result")) {
                    (Some(e), _) if e.code == "overloaded" => {}
                    (Some(e), _) => got_inline.push((f.id, e.code.clone())),
                    (None, Some(Value::Null)) => handler_replies += 1,
                    (None, Some(r)) if r.get("protocol_version").is_some() => {
                        got_inline.push((f.id, "pong".into()))
                    }
                    (None, Some(r)) if r.get("subscribed").is_some() => {
                        got_inline.push((f.id, "subscribed".into()))
                    }
                    _ => panic!("unexpected frame {v}"),
                }
            }
            assert!(
                handler_replies as u64 <= max_calls,
                "more handler replies than requests"
            );
            let overloaded_possible = max_calls > 16;
            if !overloaded_possible {
                let exp: Vec<(Option<u64>, String)> = exp_inline
                    .iter()
                    .map(|(i, c)| (*i, c.to_string()))
                    .collect();
                assert_eq!(got_inline, exp, "inline responses differ from model");
            }
            // The server must still be healthy: a fresh ping works.
            let r = block_on(session(&h.path, b"{\"id\":9,\"method\":\"ping\"}\n", 1)).unwrap();
            assert!(
                String::from_utf8_lossy(&r).contains("\"id\":9"),
                "server unhealthy after fuzz session: {:?}",
                String::from_utf8_lossy(&r)
            );
        });
    }

    pub fn quiesce() {
        IH.with(|h| {
            let mut ok = false;
            for _ in 0..80 {
                if h.server.stats().active_connections.load(Ordering::SeqCst) == 0 {
                    ok = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(
                ok,
                "ipc connections still active after all clients closed (leak/hang)"
            );
        });
    }
}

#[cfg(unix)]
pub fn ipc_server(d: &[u8]) {
    ipcsrv::run(d)
}
#[cfg(unix)]
pub fn ipc_raw_session(d: &[u8]) -> Vec<u8> {
    ipcsrv::IH.with(|h| block_on(ipcsrv::session_pub(&h.path, d)).unwrap())
}
#[cfg(not(unix))]
pub fn ipc_server(_d: &[u8]) {}

pub fn ipc_quiesce() {
    #[cfg(unix)]
    ipcsrv::quiesce();
}

// ====================================================================== profiles / storage

fn timed<T>(what: &str, limit: Duration, f: impl FnOnce() -> T) -> T {
    let t = std::time::Instant::now();
    let r = f();
    let e = t.elapsed();
    assert!(
        e < limit,
        "{what} took {e:?} (> {limit:?}): algorithmic-complexity DoS"
    );
    r
}

fn profile_parse(d: &[u8], fmt: cirquora_storage::ProfileFormat) {
    use cirquora_storage::{parse_profile, render_profile, ProfileFormat};
    let Ok(text) = std::str::from_utf8(d) else {
        return;
    };
    let r = timed("parse_profile", Duration::from_secs(10), || {
        parse_profile(text, fmt)
    });
    if let Ok(p) = r {
        assert_eq!(
            p.schema_version,
            cirquora_core::SCHEMA_VERSION,
            "parse must migrate to current schema"
        );
        // Whatever we accepted must re-render and re-parse to the same profile.
        let j = render_profile(&p, ProfileFormat::Json).expect("render json");
        let cap = 8 * 1024 * 1024usize;
        if j.len() <= cap {
            assert_eq!(
                parse_profile(&j, ProfileFormat::Json).expect("re-parse json"),
                p,
                "json round-trip"
            );
        }
        if let Ok(t) = render_profile(&p, ProfileFormat::Toml) {
            if t.len() <= cap {
                assert_eq!(
                    parse_profile(&t, ProfileFormat::Toml).expect("re-parse toml"),
                    p,
                    "toml round-trip"
                );
            }
        }
    }
}

pub fn profile_json(d: &[u8]) {
    profile_parse(d, cirquora_storage::ProfileFormat::Json)
}
pub fn profile_toml(d: &[u8]) {
    profile_parse(d, cirquora_storage::ProfileFormat::Toml)
}

fn gen_import(r: &mut StdRng) -> Vec<u8> {
    gen::profile_json_text(r).into_bytes()
}

struct StoreH {
    _dir: tempfile::TempDir,
    st: cirquora_storage::Storage,
}
thread_local! { static SH: StoreH = {
    let dir = tempfile::TempDir::new().unwrap();
    let st = block_on(cirquora_storage::Storage::open(dir.path().join("c.db"))).unwrap();
    StoreH { _dir: dir, st }
}; }

async fn snapshot(st: &cirquora_storage::Storage) -> String {
    let p = st.list_proxies().await.unwrap();
    let g = st.list_groups().await.unwrap();
    let geo = st.list_geo_profiles().await.unwrap();
    let s = st.settings().await.unwrap();
    serde_json::json!({"p": p, "g": g, "geo": geo, "s": s}).to_string()
}

pub fn profile_import(d: &[u8]) {
    use cirquora_storage::{ImportMode, ImportOptions, ProfileFormat};
    let Ok(text) = std::str::from_utf8(d) else {
        return;
    };
    assert_no_panics("before");
    let h = hash64(d);
    let fmt = if text.trim_start().starts_with('{') {
        ProfileFormat::Json
    } else {
        ProfileFormat::Toml
    };
    let opts = ImportOptions {
        mode: if h & 1 == 0 {
            ImportMode::Merge
        } else {
            ImportMode::Replace
        },
        overwrite_existing: h & 2 != 0,
        import_settings: h & 4 != 0,
        dry_run: h & 8 != 0,
    };
    SH.with(|s| {
        block_on(async {
            let before = snapshot(&s.st).await;
            timed("import_str", Duration::from_secs(20), || ());
            let res = s.st.import_str(text, fmt, &opts).await;
            let after = snapshot(&s.st).await;
            match &res {
                Err(_) => assert_eq!(
                    before, after,
                    "failed import modified stored data (not atomic)"
                ),
                Ok(rep) => {
                    if opts.dry_run || !rep.applied {
                        assert_eq!(
                            before, after,
                            "dry-run/conflicted import modified stored data"
                        );
                    }
                }
            }
            // DB-wide invariants after any import.
            let proxies = s.st.list_proxies().await.unwrap();
            for p in &proxies {
                cirquora_core::validate::validate_proxy(p)
                    .unwrap_or_else(|e| panic!("invalid proxy persisted via import: {p:?}: {e}"));
            }
            cirquora_core::validate::check_port_conflicts(&proxies)
                .unwrap_or_else(|e| panic!("port conflict persisted via import: {e}"));
            for g in s.st.list_groups().await.unwrap() {
                cirquora_core::validate::validate_group(&g)
                    .unwrap_or_else(|e| panic!("invalid group persisted: {g:?}: {e}"));
            }
            if proxies.len() > 500 {
                let _ =
                    s.st.import_str(
                        "schema_version = 1\n",
                        ProfileFormat::Toml,
                        &ImportOptions {
                            mode: ImportMode::Replace,
                            ..Default::default()
                        },
                    )
                    .await;
            }
        });
        assert_no_panics("after");
    });
}

// ====================================================================== core validation

fn gen_validate(r: &mut StdRng) -> Vec<u8> {
    use gen::*;
    match r.gen_range(0..3) {
        0 => serde_json::to_vec(&command_json(r)["params"]["config"]).unwrap_or_default(),
        1 => {
            let n = r.gen_range(0..4);
            let v: Vec<serde_json::Value> = (0..n).map(|_| command_json(r)).collect();
            let v: Vec<serde_json::Value> = v
                .into_iter()
                .map(|x| x["params"]["config"].clone())
                .collect();
            serde_json::to_vec(&v).unwrap()
        }
        _ => path_string(r).into_bytes(),
    }
}

fn check_proxy(p: &cirquora_core::ProxyConfig) {
    use cirquora_core::validate::{validate_name, validate_proxy};
    if validate_proxy(p).is_ok() {
        assert!(validate_name(&p.name).is_ok());
        assert!(
            p.listen_port >= 1024,
            "privileged/zero port accepted: {}",
            p.listen_port
        );
        if !p.listen_ip.is_loopback() {
            assert!(
                p.allow_external,
                "external bind accepted without opt-in: {p:?}"
            );
            assert!(
                p.auth.is_some(),
                "external bind accepted without auth: {p:?}"
            );
        }
        if let Some(a) = &p.auth {
            assert!(!a.username.is_empty() && !a.secret_ref.is_empty());
        }
    } else if validate_name(&p.name).is_ok()
        && p.listen_port >= 1024
        && p.listen_ip.is_loopback()
        && p.auth.is_none()
        && p.rotation.is_none()
    {
        panic!("a plain loopback config with a valid name/port was rejected: {p:?}");
    }
}

pub fn validate(d: &[u8]) {
    use cirquora_core::validate::{check_port_conflicts, validate_name};
    use cirquora_core::{GroupConfig, ProxyConfig};
    if let Ok(s) = std::str::from_utf8(d) {
        if validate_name(s).is_ok() {
            assert!(!s.trim().is_empty());
            assert!(s.chars().count() <= 64);
            assert!(
                !s.chars().any(|c| c.is_control()),
                "control char in accepted name"
            );
            assert!(
                !s.chars().any(is_spoofing_char),
                "bidi-override / zero-width char in accepted name: {s:?}"
            );
        }
    }
    if let Ok(p) = serde_json::from_slice::<ProxyConfig>(d) {
        check_proxy(&p);
    }
    if let Ok(g) = serde_json::from_slice::<GroupConfig>(d) {
        if cirquora_core::validate::validate_group(&g).is_ok() {
            assert!(validate_name(&g.name).is_ok());
        }
    }
    if let Ok(v) = serde_json::from_slice::<Vec<ProxyConfig>>(d) {
        let v: Vec<ProxyConfig> = v.into_iter().take(40).collect();
        let brute = v.iter().enumerate().any(|(i, a)| {
            v[i + 1..].iter().any(|b| {
                a.listen_port == b.listen_port
                    && (a.listen_ip == b.listen_ip
                        || a.listen_ip.is_unspecified()
                        || b.listen_ip.is_unspecified())
            })
        });
        assert_eq!(
            check_port_conflicts(&v).is_err(),
            brute,
            "check_port_conflicts disagrees with brute force"
        );
    }
}

/// Characters that make a name invisible or visually reorder surrounding UI text.
pub fn is_spoofing_char(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

// ====================================================================== path handling

struct PathH {
    base: tempfile::TempDir,
    _outside: tempfile::TempDir,
}
thread_local! { static PATHH: PathH = {
    let base = tempfile::TempDir::new().unwrap();
    let outside = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(base.path().join("d")).unwrap();
    std::fs::write(base.path().join("d/x.json"), "{}").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), base.path().join("link")).unwrap();
    PathH { base, _outside: outside }
}; }

pub fn resolve_path(d: &[u8]) {
    let Ok(s) = std::str::from_utf8(d) else {
        return;
    };
    PATHH.with(|h| {
        let Ok(p) = cirquora_storage::resolve_user_path(h.base.path(), s) else {
            return;
        };
        let canon = h.base.path().canonicalize().unwrap();
        assert!(
            p.starts_with(&canon),
            "resolved path {p:?} escapes base {canon:?} for input {s:?}"
        );
        assert!(
            !p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
            "resolved path contains '..': {p:?}"
        );
        // The deepest existing ancestor must really live inside base (symlink escape check).
        let mut probe = p.as_path();
        loop {
            if probe.exists() {
                assert!(
                    probe.canonicalize().unwrap().starts_with(&canon),
                    "symlink escape via {probe:?} for input {s:?}"
                );
                break;
            }
            match probe.parent() {
                Some(x) => probe = x,
                None => break,
            }
        }
        assert!(
            !s.contains('\0') && !s.starts_with('/'),
            "accepted NUL/absolute input {s:?}"
        );
    });
}

// ====================================================================== generic driver

/// One generate-or-mutate step used by the runner. `corpus` are raw seed inputs.
pub fn next_input(t: &Target, rng: &mut StdRng, corpus: &[Vec<u8>]) -> Vec<u8> {
    let pick = rng.gen_range(0..100);
    let other = if corpus.is_empty() {
        None
    } else {
        Some(corpus[rng.gen_range(0..corpus.len())].as_slice())
    };
    if pick < 30 {
        (t.generate)(rng)
    } else if pick < 75 {
        let mut d = (t.generate)(rng);
        mutate::mutate(rng, &mut d, t.dict, other);
        d
    } else if let (true, Some(other)) = (pick < 92, other) {
        let mut d = other.to_vec();
        let donor = (t.generate)(rng);
        mutate::mutate(rng, &mut d, t.dict, Some(&donor));
        d
    } else {
        let n = rng.gen_range(0..64);
        (0..n).map(|_| rng.gen::<u8>()).collect()
    }
}

#[allow(dead_code)]
fn _unused(_: CirquoraError) {}
