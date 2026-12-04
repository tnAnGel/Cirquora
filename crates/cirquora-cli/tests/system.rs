//! `cirquora system ...` against a real daemon library instance (mock engine, netd MOCK backend, in-memory
//! TUN). The machine's network is never touched: the only "restore" that runs is the daemon's, on the mock.
#![cfg(unix)]
use cirquora_core::{Protocol, ProxyConfig};
use cirquora_daemon::{IpcHandler, Manager, ManagerConfig, SystemOptions};
use cirquora_engine::{MockBehavior, MockEngine};
use cirquora_ipc::*;
use cirquora_netd::{MockBackend, Posture};
use cirquora_system::{MemTunProvider, SystemConfig};
use serde_json::Value;
use std::process::{Command as Proc, Stdio};
use std::sync::Arc;
use std::time::Duration;

/// A distinct loopback port per daemon (the tests run in parallel in one process).
fn next_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let base = 41000 + (std::process::id() % 2000) as u16 * 8;
    base + NEXT.fetch_add(1, Ordering::Relaxed)
}

struct TestDaemon {
    _dir: tempfile::TempDir,
    sock: std::path::PathBuf,
    mock: Arc<MockBackend>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestDaemon {
    /// `helper`: `None` = the netd mock backend; `Some(path)` = the real client pointed at a missing socket.
    fn start(helper: Option<&str>) -> Self {
        // The engine service (not subject to the interactive-user refusal), like the production daemon behind the gateway.
        Self::start_as(helper, Some(false))
    }

    /// `require_service`: `None` = the automatic rule (a user-run daemon talking to the real helper is refused with
    /// `requires_service`), `Some(false)` = behave like the engine service.
    fn start_as(helper: Option<&str>, require_service: Option<bool>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("run").join("d.sock");
        let db = dir.path().join("cirquora.db");
        let mock = MockBackend::shared();
        let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let s2 = sock.clone();
        let m2 = mock.clone();
        let missing = helper.map(|h| dir.path().join(h).to_string_lossy().into_owned());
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
                cfg.system = SystemOptions {
                    backend: missing.is_none().then_some(m2 as _),
                    helper_socket: missing,
                    tun: Some(MemTunProvider::new(1500)),
                    config: Some(SystemConfig::for_tests()),
                    require_service,
                    ..SystemOptions::default()
                };
                let mgr = Manager::open(cfg).await.unwrap();
                // The proxy-pool mode refuses an empty pool ("create a proxy first"), so every daemon has one endpoint.
                mgr.create_proxy(ProxyConfig::new("pool-1", next_port(), Protocol::Socks5))
                    .await
                    .unwrap();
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
            _dir: dir,
            sock,
            mock,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    fn cli(&self, args: &[&str]) -> Out {
        run_cli(Some(&self.sock), args)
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

fn json(o: &Out) -> Value {
    serde_json::from_str(&o.stdout).unwrap_or_else(|e| panic!("not json ({e}): {}", o.stdout))
}

#[test]
fn status_and_lanes_when_disconnected() {
    let d = TestDaemon::start(None);
    let o = d.cli(&["--no-color", "system", "status"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(
        o.stdout.contains("State:        disconnected"),
        "{}",
        o.stdout
    );
    assert!(
        o.stdout.contains("Protection:   on (rules not installed"),
        "{}",
        o.stdout
    );
    let o = d.cli(&["system", "status", "--json"]);
    assert_eq!(o.code, 0);
    let j = json(&o);
    assert_eq!(j["state"]["state"], "disconnected");
    assert_eq!(j["ip_protection_enabled"], true);
    let o = d.cli(&["system", "lanes"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("no lanes"), "{}", o.stdout);
    let o = d.cli(&["system", "lanes", "--json"]);
    assert_eq!(json(&o), serde_json::json!([]));
}

#[test]
fn connect_lanes_refresh_protection_disconnect() {
    let d = TestDaemon::start(None);
    let o = d.cli(&["--no-color", "system", "connect", "--lanes", "9"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("State:        connected"), "{}", o.stdout);
    assert!(o.stdout.contains("9 alive of 9"), "{}", o.stdout);
    assert_eq!(d.mock.state().fw, Posture::Armed);

    let j = json(&d.cli(&["system", "status", "--json"]));
    assert_eq!(j["state"]["state"], "connected");
    assert_eq!(j["lanes_alive"], 9);
    assert_eq!(j["mode"], "whole_system");

    let o = d.cli(&["--no-color", "system", "lanes"]);
    assert_eq!(o.code, 0);
    assert!(
        o.stdout.lines().next().unwrap().starts_with("LANE"),
        "{}",
        o.stdout
    );
    assert_eq!(
        o.stdout.lines().count(),
        10,
        "header + 9 lanes: {}",
        o.stdout
    );
    let lanes = json(&d.cli(&["system", "lanes", "--json"]));
    assert_eq!(lanes.as_array().unwrap().len(), 9);
    assert!(lanes[0]["exit"]["ip"].is_string(), "measured exit IP");

    let o = d.cli(&["system", "refresh", "0", "1"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("2 lane(s)"), "{}", o.stdout);
    let o = d.cli(&["system", "refresh"]);
    assert!(o.stdout.contains("9 lane(s)"), "{}", o.stdout);

    // switching protection off always needs a confirmation (never silently in a script)
    let o = d.cli(&["system", "protection", "off"]);
    assert_eq!(o.code, 2, "{}", o.stderr);
    assert!(o.stderr.contains("--yes"), "{}", o.stderr);
    assert_eq!(d.mock.state().fw, Posture::Armed, "nothing changed");
    let o = d.cli(&["--no-color", "system", "protection", "off", "--yes"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("protection: OFF"), "{}", o.stdout);
    assert_eq!(d.mock.state().fw, Posture::Disarmed);
    let o = d.cli(&["system", "protection", "on"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(
        json(&d.cli(&["system", "status", "--json"]))["ip_protection_enabled"],
        true
    );

    let o = d.cli(&["system", "disconnect"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let ms = d.mock.state();
    assert!(ms.fw == Posture::Disarmed && !ms.tun_up && !ms.routes && !ms.dns);
    assert_eq!(
        json(&d.cli(&["system", "status", "--json"]))["state"]["state"],
        "disconnected"
    );

    // connecting twice is a wrong_state (exit 13), never a second tunnel
    assert_eq!(d.cli(&["system", "connect"]).code, 0);
    let o = d.cli(&["system", "connect"]);
    assert_eq!(o.code, 13, "{}", o.stderr);
    let o = d.cli(&["system", "disconnect", "--restore-network"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(d.mock.ok_ops().iter().any(|o| o == "restore"));
}

#[test]
fn lanes_are_validated_8_to_22_by_the_cli() {
    // no daemon needed: the argument parser refuses first (exit 2)
    for bad in ["0", "7", "23", "255", "-1", "abc", "300"] {
        let o = run_cli(
            Some(std::path::Path::new("/nonexistent/d.sock")),
            &["system", "connect", "--lanes", bad],
        );
        assert_eq!(o.code, 2, "--lanes {bad}: {}", o.stderr);
    }
    let d = TestDaemon::start(None);
    for ok in ["8", "22"] {
        let o = d.cli(&["system", "connect", "--lanes", ok, "--no-wait"]);
        assert_eq!(o.code, 0, "--lanes {ok}: {}{}", o.stdout, o.stderr);
        assert_eq!(d.cli(&["system", "disconnect"]).code, 0);
    }
}

#[test]
fn no_protection_needs_confirmation_and_is_saved() {
    let d = TestDaemon::start(None);
    let o = d.cli(&["system", "connect", "--no-protection"]);
    assert_eq!(o.code, 2, "{}", o.stderr);
    assert!(o.stderr.contains("--yes"));
    assert_eq!(d.mock.state().fw, Posture::Disarmed);
    let o = d.cli(&["system", "connect", "--no-protection", "--yes"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    let j = json(&d.cli(&["system", "status", "--json"]));
    assert_eq!(j["protection"]["state"], "off");
    assert_eq!(j["ip_protection_enabled"], false);
    assert_eq!(
        d.mock.state().fw,
        Posture::Disarmed,
        "no kill switch was installed"
    );
}

#[test]
fn restore_through_the_daemon_and_the_dry_run_without_one() {
    let d = TestDaemon::start(None);
    assert_eq!(d.cli(&["system", "connect"]).code, 0);
    // non-interactive without --yes: refuses
    let o = d.cli(&["system", "restore"]);
    assert_eq!(o.code, 2, "{}", o.stderr);
    assert_eq!(d.mock.state().fw, Posture::Armed, "nothing changed");
    let o = d.cli(&["--no-color", "system", "restore", "--yes"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("through the daemon"), "{}", o.stdout);
    let ms = d.mock.state();
    assert!(ms.fw == Posture::Disarmed && !ms.tun_up && !ms.routes && !ms.dns);
    let o = d.cli(&["system", "restore", "--yes"]);
    assert!(o.stdout.contains("already clean"), "{}", o.stdout);

    // Without any daemon: the dry run prints the commands of the (other) platform and changes nothing.
    let none = std::path::Path::new("/nonexistent/d.sock");
    let o = run_cli(
        Some(none),
        &["system", "restore", "--dry-run", "--platform", "linux"],
    );
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("DRY RUN"), "{}", o.stdout);
    assert!(
        o.stdout.contains("nft"),
        "linux commands are shown: {}",
        o.stdout
    );
    let o = run_cli(
        Some(none),
        &["system", "restore", "--platform", "linux", "--yes"],
    );
    assert_eq!(o.code, 2, "--platform needs --dry-run: {}", o.stderr);
    let o = run_cli(
        Some(none),
        &[
            "--json",
            "system",
            "restore",
            "--dry-run",
            "--platform",
            "macos",
        ],
    );
    assert_eq!(o.code, 0);
    let j = json(&o);
    assert_eq!(j["dry_run"], true);
    assert!(j["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c.as_str().unwrap().contains("pfctl")));
}

#[test]
fn no_daemon_exits_3_and_missing_helper_exits_11() {
    let none = std::path::Path::new("/nonexistent/d.sock");
    for args in [
        &["system", "status"][..],
        &["system", "lanes"],
        &["system", "connect"],
        &["system", "disconnect"],
        &["system", "refresh"],
        &["system", "protection", "on"],
    ] {
        let o = run_cli(Some(none), args);
        assert_eq!(o.code, 3, "{args:?}: {}", o.stderr);
    }
    let d = TestDaemon::start(Some("no-such-dir/netd.sock"));
    let o = d.cli(&["system", "connect"]);
    assert_eq!(o.code, 11, "{}{}", o.stdout, o.stderr);
    assert!(o.stderr.contains("helper"), "{}", o.stderr);
    assert!(o.stderr.contains("nothing was changed"), "{}", o.stderr);
    let o = d.cli(&["--json", "system", "connect"]);
    assert_eq!(o.code, 11);
    let e: Value = serde_json::from_str(o.stderr.trim()).unwrap();
    assert_eq!(e["code"], "helper_missing");
    // status still works without a helper
    assert_eq!(d.cli(&["system", "status"]).code, 0);
}

#[test]
fn a_daemon_run_by_the_user_refuses_whole_system_with_requires_service_exit_15() {
    // a daemon that is not the engine service runs as the interactive user; whole-system mode is refused.
    let d = TestDaemon::start_as(Some("no-such-dir/netd.sock"), None);
    let o = d.cli(&["system", "connect"]);
    assert_eq!(o.code, 15, "{}{}", o.stdout, o.stderr);
    assert!(o.stderr.contains("background service"), "{}", o.stderr);
    assert!(o.stderr.contains("Nothing was changed"), "{}", o.stderr);
    let o = d.cli(&["--json", "system", "connect"]);
    assert_eq!(o.code, 15);
    let e: Value = serde_json::from_str(o.stderr.trim()).unwrap();
    assert_eq!(e["code"], "requires_service");
    // the proxy pool and status still work
    assert_eq!(d.cli(&["system", "status"]).code, 0);
    let o = d.cli(&["system", "connect", "--mode", "proxy-pool"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
}

#[test]
fn proxy_pool_mode_starts_the_endpoints_and_keeps_system_mode_off() {
    let d = TestDaemon::start(None);
    let o = d.cli(&["system", "connect", "--mode", "proxy-pool"]);
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(o.stdout.contains("proxy-pool"), "{}", o.stdout);
    let j = json(&d.cli(&["system", "status", "--json"]));
    // The proxy pool is the connection in this mode: the state follows the real pool (the engine and its endpoints).
    assert_eq!(j["state"]["state"], "connected", "{j}");
    assert_eq!(j["mode"], "proxy_pool");
    assert_eq!(
        d.mock.state().fw,
        Posture::Disarmed,
        "the helper was not involved"
    );
    // the chosen mode is saved
    let c = d.cli(&["config", "get", "system.mode"]);
    assert_eq!(c.stdout.trim().trim_matches('"'), "proxy_pool");
}
