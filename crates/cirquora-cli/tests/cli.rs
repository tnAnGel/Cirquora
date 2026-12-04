#![cfg(unix)]
use cirquora_core::*;
use cirquora_daemon::{IpcHandler, Manager, ManagerConfig};
use cirquora_engine::{MockBehavior, MockEngine};
use cirquora_ipc::*;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::{Command as Proc, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct TestDaemon {
    dir: tempfile::TempDir,
    sock: std::path::PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestDaemon {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("run").join("d.sock");
        let db = dir.path().join("cirquora.db");
        let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let s2 = sock.clone();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let engine = MockEngine::new(MockBehavior {
                    bootstrap_delay: Duration::from_millis(5),
                    ..Default::default()
                });
                let mut cfg = ManagerConfig::new(&db, engine);
                cfg.proxy_shutdown_grace = Duration::from_millis(200);
                let mgr = Manager::open(cfg).await.unwrap();
                let handler = IpcHandler::new(mgr.clone());
                let requested = handler.shutdown_requested();
                let server = IpcServer::bind(
                    Endpoint::from_path(&s2),
                    Arc::new(handler),
                    ServerConfig::default(),
                )
                .await
                .unwrap();
                ready_tx.send(()).unwrap();
                tokio::select! {
                    _ = stop_rx => {}
                    _ = requested.cancelled() => {}
                }
                server.shutdown(Duration::from_secs(1)).await;
                mgr.shutdown().await;
            });
        });
        ready_rx.recv_timeout(Duration::from_secs(20)).unwrap();
        TestDaemon {
            dir,
            sock,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    fn cli(&self, args: &[&str]) -> Out {
        run_cli(Some(&self.sock), args)
    }

    /// Run an async IPC call from the test thread.
    fn ipc<T>(
        &self,
        f: impl FnOnce(IpcClient) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>,
    ) -> T
    where
        T: Send,
    {
        let sock = self.sock.clone();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let c = IpcClient::connect(&Endpoint::from_path(sock))
                .await
                .unwrap();
            f(c).await
        })
    }

    fn create(&self, name: &str, port: u16, tweak: impl FnOnce(&mut ProxyConfig)) -> ProxyConfig {
        let mut cfg = ProxyConfig::new(name, port, Protocol::Socks5);
        tweak(&mut cfg);
        let c2 = cfg.clone();
        let _: ProxyView = self.ipc(move |c| {
            Box::pin(async move { c.call(Command::CreateProxy { config: c2 }).await.unwrap() })
        });
        cfg
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = &self.dir;
    }
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_cli(sock: Option<&std::path::Path>, args: &[&str]) -> Out {
    let mut c = Proc::new(env!("CARGO_BIN_EXE_cirquora"));
    if let Some(s) = sock {
        c.arg("--socket").arg(s);
    }
    let o = c
        .args(args)
        .stdin(Stdio::null())
        .env_remove("NO_COLOR")
        .output()
        .unwrap();
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).to_string(),
        stderr: String::from_utf8_lossy(&o.stderr).to_string(),
    }
}

/// A free loopback port outside the OS ephemeral ranges (macOS 49152+, Linux 32768+; also clear of 10000-21000, where the benchmark scripts and local dev servers listen): client
/// sockets of parallel tests/processes can grab an ephemeral port between "probe" and "daemon
/// binds it". The starting point is derived from the pid so concurrently running test processes
/// (several workspaces on one machine) do not walk the same sequence.
fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    loop {
        let mut p = NEXT.load(Ordering::SeqCst);
        if p == 0 {
            let start = random_port_start();
            let _ = NEXT.compare_exchange(0, start, Ordering::SeqCst, Ordering::SeqCst);
            continue;
        }
        p = NEXT.fetch_add(PORT_STRIDE, Ordering::SeqCst);
        if p >= 32_000 {
            NEXT.store(23_000, Ordering::SeqCst);
            continue;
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

#[test]
fn daemon_not_running_exits_3_with_clear_message() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("nope.sock");
    for args in [
        &["status"][..],
        &["list"],
        &["logs"],
        &["start", "x"],
        &["config", "get"],
    ] {
        let o = run_cli(Some(&sock), args);
        assert_eq!(o.code, 3, "{args:?}: {}", o.stderr);
        assert!(o.stderr.contains("daemon"), "{}", o.stderr);
    }
    let o = run_cli(Some(&sock), &["--json", "status"]);
    assert_eq!(o.code, 3);
    let v: Value = serde_json::from_str(o.stderr.trim()).unwrap();
    assert_eq!(v["code"], "daemon_not_running");
}

#[test]
fn version_works_without_and_with_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let o = run_cli(Some(&dir.path().join("nope.sock")), &["version"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("not running"));
    let o = run_cli(Some(&dir.path().join("nope.sock")), &["--json", "version"]);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(v["client"]["version"].is_string());
    assert!(v.get("daemon").is_none());

    let d = TestDaemon::start();
    let o = d.cli(&["--json", "version"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["daemon"]["engine_kind"], "mock");
    assert!(d.cli(&["version"]).stdout.contains("engine mock"));
}

#[test]
fn usage_errors_exit_2() {
    let o = run_cli(None, &["frobnicate"]);
    assert_eq!(o.code, 2);
    let d = TestDaemon::start();
    assert_eq!(d.cli(&["list", "--state", "bogus"]).code, 2);
    assert_eq!(d.cli(&["start"]).code, 2);
    assert_eq!(d.cli(&["list", "--sort", "nope"]).code, 2);
}

#[test]
fn status_list_start_stop_lifecycle() {
    let d = TestDaemon::start();
    let p1 = d.create("alpha", free_port(), |_| {});
    let p2 = d.create("beta", free_port(), |_| {});

    let o = d.cli(&["status"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("2 total"), "{}", o.stdout);
    let o = d.cli(&["--json", "status"]);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["endpoints"]["total"], 2);
    assert_eq!(v["endpoints"]["stopped"], 2);
    assert!(v["engine"]["kind"] == "mock" && v["connections"] == 0 && v["traffic"].is_object());

    let o = d.cli(&["list"]);
    assert!(o.stdout.lines().next().unwrap().starts_with("ID"));
    assert!(o.stdout.contains("alpha") && o.stdout.contains("beta"));
    assert!(!o.stdout.contains('\x1b'), "no ANSI when piped");
    let o = d.cli(&["list", "--no-header", "--sort", "port"]);
    assert_eq!(o.stdout.lines().count(), 2);
    assert!(o.stdout.contains(" -"), "unknown values print '-'");

    // start by name; JSON result
    let o = d.cli(&["--json", "start", "alpha"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["results"][0]["ok"], true);
    let o = d.cli(&["list", "--json"]);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    let alpha = v
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["config"]["name"] == "alpha")
        .unwrap();
    assert!(["ready", "healthy"].contains(&alpha["status"]["state"].as_str().unwrap()));
    assert_eq!(
        d.cli(&["list", "--state", "stopped"])
            .stdout
            .lines()
            .count(),
        2
    ); // header + beta

    // start by id prefix, group-less; inspect
    let o = d.cli(&["start", &p2.id.as_str()[..8]]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let o = d.cli(&["inspect", "alpha"]);
    assert_eq!(o.code, 0);
    assert!(
        o.stdout.contains("Geo policy") && o.stdout.contains("Observed exit"),
        "{}",
        o.stdout
    );
    let o = d.cli(&["--json", "inspect", &p1.id.to_string()]);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["endpoint"]["config"]["name"], "alpha");
    assert!(v["events"].is_array());

    // stop: --all needs --yes when non-interactive
    assert_eq!(d.cli(&["stop", "--all"]).code, 2);
    let o = d.cli(&["stop", "--all", "--yes"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(
        d.cli(&["list", "--state", "stopped", "--no-header"])
            .stdout
            .lines()
            .count(),
        2
    );
    // not found
    assert_eq!(d.cli(&["start", "does-not-exist"]).code, 4);
    assert_eq!(d.cli(&["inspect", "nope"]).code, 4);
}

#[test]
fn exit_codes_port_conflict_geo_and_partial() {
    let d = TestDaemon::start();
    // Acquire the busy port by binding it (no probe-then-bind window), keep it bound for the test.
    let (busy, hold) = loop {
        let p = free_port();
        if let Ok(l) = std::net::TcpListener::bind(("127.0.0.1", p)) {
            break (p, l);
        }
    };
    d.create("busy", busy, |_| {});
    d.create("fine", free_port(), |_| {});
    d.create("jp", free_port(), |c| {
        c.overrides.geo = Some(GeoPolicy {
            allow: vec![CountryCode::new("JP").unwrap()],
            exclude: vec![],
            strict: true,
        });
    });
    assert_eq!(d.cli(&["start", "busy"]).code, 6);
    assert_eq!(d.cli(&["start", "jp"]).code, 8);
    let o = d.cli(&["start", "busy", "fine"]);
    assert_eq!(o.code, 10, "{}{}", o.stdout, o.stderr);
    assert!(o.stderr.contains("busy"));
    drop(hold);
    assert_eq!(d.cli(&["start", "busy"]).code, 0);
    // --timeout is honoured as a flag (accepted)
    assert_eq!(d.cli(&["--timeout", "5", "status"]).code, 0);
}

#[test]
fn config_get_set_export_import() {
    let d = TestDaemon::start();
    d.create("one", free_port(), |_| {});
    let o = d.cli(&["config", "get", "limits.max_endpoints"]);
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout.trim(), "1000");
    assert_eq!(
        d.cli(&["config", "set", "limits.max_endpoints", "50"]).code,
        0
    );
    assert_eq!(
        d.cli(&["config", "get", "limits.max_endpoints"])
            .stdout
            .trim(),
        "50"
    );
    assert_eq!(d.cli(&["config", "set", "language", "ru"]).code, 0);
    assert_eq!(d.cli(&["config", "get", "language"]).stdout.trim(), "ru");
    let v: Value = serde_json::from_str(&d.cli(&["config", "get"]).stdout).unwrap();
    assert_eq!(v["language"], "ru");
    // invalid
    assert_eq!(d.cli(&["config", "set", "nonexistent.key", "1"]).code, 5);
    assert_eq!(d.cli(&["config", "set", "telemetry", "true"]).code, 5);
    assert_eq!(
        d.cli(&["config", "set", "health_interval_secs", "\"abc\""])
            .code,
        5
    );
    assert_eq!(d.cli(&["config", "get", "nope"]).code, 5);

    // export / import
    let dir = d.dir.path();
    let jf = dir.join("p.json");
    let tf = dir.join("p.toml");
    assert_eq!(
        d.cli(&["config", "export", "-o", jf.to_str().unwrap()])
            .code,
        0
    );
    assert_eq!(
        d.cli(&[
            "config",
            "export",
            "--format",
            "toml",
            "-o",
            tf.to_str().unwrap()
        ])
        .code,
        0
    );
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&jf).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let out = d.cli(&["config", "export"]);
    assert!(serde_json::from_str::<Value>(&out.stdout).unwrap()["schema_version"].is_number());
    assert_eq!(d.cli(&["config", "validate", jf.to_str().unwrap()]).code, 0);
    assert_eq!(d.cli(&["config", "validate", tf.to_str().unwrap()]).code, 0);
    let o = d.cli(&[
        "config",
        "import",
        tf.to_str().unwrap(),
        "--dry-run",
        "--replace",
    ]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    // merge import of the same data conflicts (duplicate ids) -> exit 5, nothing changed
    let o = d.cli(&["config", "import", jf.to_str().unwrap()]);
    assert_eq!(o.code, 5, "{}{}", o.stdout, o.stderr);
    assert_eq!(
        d.cli(&["config", "import", jf.to_str().unwrap(), "--replace"])
            .code,
        0
    );
    // garbage
    let bad = dir.join("bad.json");
    std::fs::write(&bad, "{ definitely not json").unwrap();
    assert_eq!(
        d.cli(&["config", "validate", bad.to_str().unwrap()]).code,
        5
    );
    assert_eq!(d.cli(&["config", "import", bad.to_str().unwrap()]).code, 5);
    assert_eq!(
        d.cli(&["config", "import", "/nonexistent/file.json"]).code,
        2
    );
    // path (no daemon needed)
    let o = run_cli(None, &["config", "path"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("data:"));
}

#[test]
fn groups_commands() {
    let d = TestDaemon::start();
    let p = d.create("m1", free_port(), |_| {});
    assert_eq!(d.cli(&["groups", "create", "team"]).code, 0);
    let list: Value = serde_json::from_str(&d.cli(&["--json", "groups", "list"]).stdout).unwrap();
    let gid = list[0]["id"].as_str().unwrap().to_string();
    // put the endpoint into the group via IPC
    let mut cfg = p.clone();
    cfg.group = Some(GroupId(gid.clone()));
    let _: ProxyView = d.ipc(move |c| {
        Box::pin(async move { c.call(Command::UpdateProxy { config: cfg }).await.unwrap() })
    });
    assert!(d.cli(&["groups", "list"]).stdout.contains("team"));
    assert!(d.cli(&["groups", "show", "team"]).stdout.contains("m1"));
    assert_eq!(d.cli(&["groups", "start", "team"]).code, 0);
    assert!(
        d.cli(&["list", "--group", "team", "--no-header"])
            .stdout
            .contains("ready")
            || d.cli(&["list", "--group", "team", "--no-header"])
                .stdout
                .contains("healthy")
    );
    assert_eq!(d.cli(&["start", "--group", "team"]).code, 0);
    assert_eq!(d.cli(&["groups", "stop", "team"]).code, 0);
    assert!(d.cli(&["list", "--no-header"]).stdout.contains("stopped"));
    assert_eq!(d.cli(&["groups", "delete", "team"]).code, 2, "needs --yes");
    assert_eq!(d.cli(&["groups", "delete", "team", "--yes"]).code, 0);
    assert_eq!(d.cli(&["groups", "show", "team"]).code, 4);
    assert_eq!(
        d.cli(&["list", "--no-header"]).stdout.lines().count(),
        1,
        "endpoint kept"
    );
}

#[test]
fn logs_show_filter_and_follow() {
    let d = TestDaemon::start();
    let p = d.create("logme", free_port(), |_| {});
    let o = d.cli(&["logs"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("logme"), "{}", o.stdout);
    let o = d.cli(&["logs", "--grep", "logme", "-n", "1"]);
    assert_eq!(o.stdout.lines().count(), 1);
    assert_eq!(d.cli(&["logs", "--level", "error"]).stdout.trim(), "");
    assert_eq!(d.cli(&["logs", "--since", "garbage"]).code, 2);
    assert_eq!(
        d.cli(&["logs", "--since", "1h", "--component", "config"])
            .code,
        0
    );
    let j: Value = serde_json::from_str(&d.cli(&["--json", "logs", "-n", "5"]).stdout).unwrap();
    assert!(j.is_array());

    // follow: start streaming, then cause new activity
    let mut child = Proc::new(env!("CARGO_BIN_EXE_cirquora"))
        .arg("--socket")
        .arg(&d.sock)
        .args(["logs", "-f", "-n", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(l);
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    let id = p.id.clone();
    let _: ProxyView = d.ipc(move |c| {
        Box::pin(async move {
            c.call(Command::StartProxy { id, wait: true })
                .await
                .unwrap()
        })
    });
    let t = Instant::now();
    let mut found = false;
    while t.elapsed() < Duration::from_secs(5) {
        if let Ok(l) = rx.recv_timeout(Duration::from_millis(200)) {
            if l.contains("logme") && l.contains("listening") {
                found = true;
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(found, "followed log line not seen");
}

#[test]
fn sec_cli_does_not_accept_secrets_on_the_command_line_and_exports_none() {
    let d = TestDaemon::start();
    d.create("auth", free_port(), |c| {
        c.auth = Some(ListenAuth {
            username: "u".into(),
            secret_ref: "keychain-entry".into(),
        });
    });
    let o = d.cli(&["config", "export"]);
    assert!(o.stdout.contains("keychain-entry"));
    assert!(!o.stdout.to_lowercase().contains("password"));
    let o = d.cli(&["--json", "list"]);
    assert!(!o.stdout.to_lowercase().contains("\"password\""));
}

#[test]
fn daemon_stop_without_daemon_exits_3() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("none.sock");
    let o = run_cli(Some(&sock), &["daemon", "stop"]);
    assert_eq!(o.code, 3, "{}", o.stderr);
}

#[test]
fn daemon_stop_stops_the_daemon_gracefully() {
    let d = TestDaemon::start();
    let o = d.cli(&["daemon", "stop"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("stopped"), "{}", o.stdout);
    assert!(!d.sock.exists(), "socket must be removed");
    let o = d.cli(&["status"]);
    assert_eq!(o.code, 3);
    let o = d.cli(&["--json", "daemon", "stop"]);
    assert_eq!(o.code, 3);
}

#[test]
fn rotate_gives_new_ips_and_list_shows_uniqueness() {
    let d = TestDaemon::start();
    d.create("alpha", free_port(), |_| {});
    d.create("beta", free_port(), |_| {});
    d.create("idle", free_port(), |_| {});
    let o = d.cli(&["start", "alpha", "beta"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);

    let exit_ip = |name: &str| -> String {
        let o = d.cli(&["list", "--json"]);
        let v: Value = serde_json::from_str(&o.stdout).unwrap();
        let e = v
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["config"]["name"] == name)
            .unwrap();
        e["status"]["exit"]["ip"].as_str().unwrap_or("").to_string()
    };
    // wait for the first exit probes
    let t = Instant::now();
    while exit_ip("alpha").is_empty() || exit_ip("beta").is_empty() {
        assert!(t.elapsed() < Duration::from_secs(20), "no exit observed");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (a0, b0) = (exit_ip("alpha"), exit_ip("beta"));
    let o = d.cli(&["list"]);
    assert!(
        o.stdout.lines().next().unwrap().contains("UNIQUE"),
        "{}",
        o.stdout
    );

    let o = d.cli(&["--json", "rotate", "alpha"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["results"][0]["ok"], true);
    assert_eq!(v["results"][0]["old_ip"], a0);
    assert_ne!(v["results"][0]["new_ip"], a0.as_str());
    assert_eq!(
        exit_ip("alpha"),
        v["results"][0]["new_ip"].as_str().unwrap()
    );
    assert_eq!(exit_ip("beta"), b0, "other endpoints keep their exit");

    let o = d.cli(&["rotate", "--all"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(
        o.stdout.contains("ok    alpha") && o.stdout.contains("ok    beta"),
        "{}",
        o.stdout
    );
    assert_ne!(exit_ip("beta"), b0);

    // a stopped endpoint cannot rotate; usage errors
    let o = d.cli(&["rotate", "idle"]);
    assert_ne!(o.code, 0);
    assert!(o.stderr.contains("not running"), "{}", o.stderr);
    assert_eq!(d.cli(&["rotate"]).code, 2);
    assert_eq!(d.cli(&["rotate", "nope"]).code, 4);
    let o = d.cli(&["inspect", "alpha"]);
    assert!(
        o.stdout.contains("Exit unique:") && o.stdout.contains("Rotation:"),
        "{}",
        o.stdout
    );
}

/// Wait until the exits of `n` endpoints are known (the stats come from probes).
fn wait_exits(d: &TestDaemon, n: usize) {
    let t = Instant::now();
    loop {
        let o = d.cli(&["--json", "stats", "exits", "--limit", "1000"]);
        if o.code == 0 {
            let v: Value = serde_json::from_str(&o.stdout).unwrap();
            if v["total"].as_u64().unwrap() >= n as u64 {
                return;
            }
        }
        assert!(t.elapsed() < Duration::from_secs(20), "no exits recorded");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn stats_summary_exits_export_and_reset() {
    let d = TestDaemon::start();
    d.create("alpha", free_port(), |_| {});
    d.create("beta", free_port(), |_| {});
    assert_eq!(d.cli(&["start", "alpha", "beta"]).code, 0);
    wait_exits(&d, 2);
    let o = d.cli(&["rotate", "--all"]);
    assert_eq!(
        o.code, 0,
        "rotate --all: stdout={} stderr={}",
        o.stdout, o.stderr
    );
    wait_exits(&d, 4);

    // summary: human table and JSON
    let o = d.cli(&["stats"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    for want in ["last 7 days", "exit IPs", "Top exit IPs", "approximately"] {
        assert!(o.stdout.contains(want), "{}", o.stdout);
    }
    let o = d.cli(&["--json", "stats", "--range", "all"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["range"], "all");
    assert!(v["overview"]["totals"]["exit_ips_seen"].as_u64().unwrap() >= 4);
    assert_eq!(v["overview"]["collecting"], true);
    assert!(v["top_exits"].as_array().unwrap().len() <= 10);
    // `--json` may also come after the subcommand
    assert_eq!(d.cli(&["stats", "--json"]).code, 0);
    for r in ["day", "week", "month", "year", "all"] {
        assert_eq!(d.cli(&["stats", "--range", r]).code, 0, "{r}");
    }

    // exits: sort, limit/offset paging, search
    let o = d.cli(&["--json", "stats", "exits", "--sort", "last", "--limit", "2"]);
    let p1: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(p1["rows"].as_array().unwrap().len(), 2);
    let total = p1["total"].as_u64().unwrap();
    assert!(total >= 4);
    let o = d.cli(&[
        "--json", "stats", "exits", "--sort", "last", "--limit", "2", "--offset", "2",
    ]);
    let p2: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_ne!(p1["rows"][0]["ip"], p2["rows"][0]["ip"]);
    for s in ["traffic", "used", "time", "last"] {
        assert_eq!(d.cli(&["stats", "exits", "--sort", s]).code, 0, "{s}");
    }
    let o = d.cli(&["stats", "exits"]);
    assert!(
        o.stdout.lines().next().unwrap().starts_with("IP"),
        "{}",
        o.stdout
    );
    assert!(
        o.stdout.contains(&format!("of {total} rows")),
        "{}",
        o.stdout
    );
    let ip = p1["rows"][0]["ip"].as_str().unwrap();
    let o = d.cli(&["--json", "stats", "exits", "--search", ip]);
    let hit: Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(hit["total"].as_u64().unwrap() >= 1);
    let o = d.cli(&["stats", "exits", "--search", "no-such-exit"]);
    assert!(
        o.stdout.contains("no exit IPs recorded yet"),
        "{}",
        o.stdout
    );

    // export: stdout and file
    let o = d.cli(&["stats", "export", "--format", "csv"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.starts_with("ip,country,asn,"), "{}", o.stdout);
    assert!(o.stdout.lines().count() as u64 > total);
    let o = d.cli(&["stats", "export"]);
    let j: Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(j["exit_ips"].as_array().unwrap().len() as u64 >= total);
    let out = d.dir.path().join("exits.csv");
    let o = d.cli(&[
        "stats",
        "export",
        "--format",
        "csv",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(std::fs::read_to_string(&out)
        .unwrap()
        .starts_with("ip,country"));
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // privacy: nothing but exit IPs and aggregates (the listeners are on 127.0.0.1)
    assert!(!std::fs::read_to_string(&out).unwrap().contains("127.0.0.1"));

    // reset: refuses without --yes when not interactive; then deletes
    let o = d.cli(&["stats", "reset"]);
    assert_eq!(o.code, 2, "{}", o.stderr);
    assert!(o.stderr.contains("--yes"), "{}", o.stderr);
    assert!(d
        .cli(&["--json", "stats", "exits"])
        .stdout
        .contains("\"total\""));
    let o = d.cli(&["stats", "reset", "--yes"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("statistics deleted"));
    let o = d.cli(&["--json", "stats", "exits"]);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(v["total"].as_u64().unwrap() < total, "{v}");
}

#[test]
fn stats_settings_usage_errors_and_no_daemon() {
    // no daemon: exit 3 for every subcommand
    let s = std::path::PathBuf::from("/tmp/cirquora-cli-test-no-such.sock");
    for a in [
        vec!["stats"],
        vec!["stats", "exits"],
        vec!["stats", "export"],
        vec!["stats", "reset", "--yes"],
    ] {
        let o = run_cli(Some(&s), &a);
        assert_eq!(o.code, 3, "{a:?}: {}", o.stderr);
    }
    let d = TestDaemon::start();
    for a in [
        vec!["stats", "--range", "decade"],
        vec!["stats", "exits", "--sort", "nope"],
        vec!["stats", "exits", "--limit", "0"],
        vec!["stats", "exits", "--limit", "1001"],
        vec!["stats", "export", "--format", "xml"],
        vec!["stats", "bogus"],
    ] {
        assert_eq!(d.cli(&a).code, 2, "{a:?}");
    }
    // collection switch and retention are ordinary settings; invalid retention is rejected
    assert_eq!(
        d.cli(&["config", "set", "stats.retention_days", "3"]).code,
        5
    );
    assert_eq!(
        d.cli(&["config", "set", "stats.retention_days", "90"]).code,
        0
    );
    assert_eq!(d.cli(&["config", "set", "stats.enabled", "false"]).code, 0);
    let o = d.cli(&["stats"]);
    assert!(o.stdout.contains("collection is OFF"), "{}", o.stdout);
    let v: Value =
        serde_json::from_str(&d.cli(&["--json", "config", "get", "stats"]).stdout).unwrap();
    assert_eq!(v["retention_days"], 90);
    assert_eq!(v["enabled"], false);
}

#[test]
fn bulk_start_stop_of_100_endpoints_respects_the_inflight_cap() {
    let d = TestDaemon::start();
    // create through one connection (batched) to keep the test quick
    let cfgs: Vec<ProxyConfig> = (0..100)
        .map(|i| ProxyConfig::new(format!("bulk{i:03}"), free_port(), Protocol::Socks5))
        .collect();
    let c2 = cfgs.clone();
    d.ipc(move |c| {
        Box::pin(async move {
            for cfg in c2 {
                let _: ProxyView = c.call(Command::CreateProxy { config: cfg }).await.unwrap();
            }
        })
    });
    let o = d.cli(&["--timeout", "240", "--json", "start", "--all"]);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    let res = v["results"].as_array().unwrap();
    assert_eq!(res.len(), 100, "every endpoint got an answer");
    // The machine may be busy with other test processes: a local port taken in the meantime is the
    // only acceptable failure. The in-flight cap must never show.
    let bad: Vec<&Value> = res.iter().filter(|r| r["ok"] != true).collect();
    for r in &bad {
        let m = r["error"]["message"].as_str().unwrap();
        assert!(m.contains("port"), "unexpected failure: {m}");
    }
    assert!(!o.stdout.contains("in-flight") && !o.stderr.contains("in-flight"));
    assert_eq!(o.code, if bad.is_empty() { 0 } else { 10 }, "{}", o.stderr);
    assert!(res.len() - bad.len() >= 90, "{} failed", bad.len());
    let o = d.cli(&["--timeout", "240", "stop", "--all", "--yes"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(!o.stderr.contains("in-flight"));
}
