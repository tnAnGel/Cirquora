//! Whole-system mode inside the daemon, end to end: Manager + SystemController + the netd MOCK backend +
//! in-memory TUN + a fault-injecting mock engine. Nothing here touches the machine's network, firewall,
//! routes or DNS (the helper is the mock backend; the "applications" are an in-process TCP stack on a MemTun).
#![cfg(feature = "system")]

use async_trait::async_trait;
use cirquora_core::{
    CirquoraError, ConnectMode, EngineKind, EngineState, ExitInfo, ExitSort, ProtectionState,
    Result, StatsRange, SystemSettings, SystemState, SystemStatus,
};
use cirquora_daemon::{IpcHandler, Manager, ManagerConfig, SystemOptions};
use cirquora_engine::{BoxStream, IsolationKey, StreamOptions, TargetAddr, TorEngine};
use cirquora_ipc::{
    ClientError, Command, Endpoint, Event, IpcClient, IpcServer, ServerConfig, SystemRefreshResult,
    SystemRestoreResult, Topic,
};
use cirquora_lanes::testkit::FaultEngine;
use cirquora_netd::{MockBackend, Posture};
use cirquora_system::{MemTunProvider, SystemConfig};
use cirquora_tunstack::testkit::ClientHost;
use cirquora_tunstack::TunDevice;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

// ---------------------------------------------------------------- rig

/// FaultEngine + recorded connect targets + DNS through the inner MockEngine (FaultEngine does not resolve).
struct RecEngine {
    fault: Arc<FaultEngine>,
    targets: Mutex<Vec<TargetAddr>>,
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
    async fn resolve_ptr(&self, ip: IpAddr, o: &StreamOptions) -> Result<Vec<String>> {
        self.fault.inner.resolve_ptr(ip, o).await
    }
    async fn available_countries(&self) -> Result<Vec<cirquora_core::CountryCode>> {
        self.fault.available_countries().await
    }
    async fn probe_exit(&self, o: &StreamOptions) -> Result<ExitInfo> {
        self.fault.probe_exit(o).await
    }
}

struct Rig {
    dir: tempfile::TempDir,
    mgr: Manager,
    mock: Arc<MockBackend>,
    tor: Arc<RecEngine>,
    tun: Arc<MemTunProvider>,
}

fn sys_settings(protection: bool) -> SystemSettings {
    SystemSettings {
        lanes: 8,
        ip_protection: protection,
        ..Default::default()
    }
}

fn base_cfg(db: &std::path::Path, tor: Arc<RecEngine>, opts: SystemOptions) -> ManagerConfig {
    let mut c = ManagerConfig::new(db, tor);
    c.proxy_shutdown_grace = Duration::from_millis(300);
    c.shutdown_deadline = Duration::from_secs(10);
    c.sample_interval = Duration::from_millis(50);
    c.engine_retry_cooldown = Duration::from_millis(10);
    c.system = opts;
    c
}

fn mock_opts(mock: &Arc<MockBackend>, tun: &Arc<MemTunProvider>) -> SystemOptions {
    SystemOptions {
        backend: Some(mock.clone()),
        tun: Some(tun.clone()),
        config: Some(SystemConfig::for_tests()),
        ..SystemOptions::default()
    }
}

impl Rig {
    async fn new(protection: bool) -> Rig {
        Self::with_dir(tempfile::tempdir().unwrap(), sys_settings(protection)).await
    }

    async fn with_dir(dir: tempfile::TempDir, system: SystemSettings) -> Rig {
        let mock = MockBackend::shared();
        let tun = MemTunProvider::new(1500);
        let tor = Arc::new(RecEngine {
            fault: FaultEngine::new(),
            targets: Mutex::new(vec![]),
        });
        let mgr = Manager::open(base_cfg(
            &dir.path().join("cirquora.db"),
            tor.clone(),
            mock_opts(&mock, &tun),
        ))
        .await
        .unwrap();
        let mut s = mgr.settings();
        s.system = system;
        mgr.set_settings(s).await.unwrap();
        Rig {
            dir,
            mgr,
            mock,
            tor,
            tun,
        }
    }

    async fn wait(&self, secs: u64, f: impl Fn(&SystemStatus) -> bool) -> SystemStatus {
        let end = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            let s = self.mgr.system_status();
            if f(&s) {
                return s;
            }
            assert!(
                tokio::time::Instant::now() < end,
                "condition not reached; status {s:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn up(&self) -> SystemStatus {
        self.mgr
            .system_connect(Some(ConnectMode::WholeSystem))
            .await
            .expect("connect");
        self.wait(20, |s| s.state == SystemState::Connected).await
    }

    fn block_lanes(&self) {
        for l in 0..8 {
            self.tor.fault.block(l);
        }
    }
    fn unblock_lanes(&self) {
        for l in 0..8 {
            self.tor.fault.unblock(l);
        }
    }
}

async fn echo(host: &ClientHost, dst: SocketAddr, data: &[u8]) -> Vec<u8> {
    let s = host.connect(dst).await.expect("tcp connect");
    let (mut r, mut w) = tokio::io::split(s);
    let d = data.to_vec();
    let wr = tokio::spawn(async move {
        w.write_all(&d).await.unwrap();
        w.shutdown().await.unwrap();
        w
    });
    let mut got = vec![];
    tokio::time::timeout(Duration::from_secs(20), r.read_to_end(&mut got))
        .await
        .expect("echo timed out")
        .expect("read");
    let _ = wr.await;
    got
}

// ---------------------------------------------------------------- tests

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disconnected_by_default_and_reports_the_saved_mode() {
    let r = Rig::new(true).await;
    assert!(r.mgr.system_available());
    let s = r.mgr.system_status();
    assert_eq!(s.state, SystemState::Disconnected);
    assert_eq!(s.mode, ConnectMode::ProxyPool, "default saved mode");
    assert_eq!(s.protection, ProtectionState::Off);
    assert_eq!(r.mock.ok_ops().len(), 0, "status never talks to the helper");
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_traffic_and_statistics_with_lane_sources() {
    let r = Rig::new(true).await;
    let mut events = r.mgr.events();
    let st = r
        .mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap();
    // The helper step is measured before connect returns: rules and TUN are in, Tor not yet carrying traffic.
    assert_eq!(st.mode, ConnectMode::WholeSystem);
    assert!(
        matches!(
            st.state,
            SystemState::Connecting { .. } | SystemState::Connected | SystemState::Degraded { .. }
        ),
        "{:?}",
        st.state
    );
    let st = r.wait(20, |s| s.state == SystemState::Connected).await;
    assert_eq!(st.lanes_alive, 8);
    assert_eq!(st.protection, ProtectionState::Armed);
    assert_eq!(r.mock.state().fw, Posture::Armed);
    assert!(r.mock.leaks().is_empty());
    // the mode was saved
    assert_eq!(r.mgr.settings().system.mode, ConnectMode::WholeSystem);

    // Application traffic through a scripted client on the TUN.
    let peer = r.tun.next_peer(Duration::from_secs(5)).await.expect("tun");
    let host = ClientHost::start(peer, 64 * 1024);
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 + 3) as u8).collect();
    let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
    assert!(echo(&host, dst, &data).await == data, "payload corrupted");
    assert!(r.tor.targets.lock().unwrap().contains(&TargetAddr::Ip(dst)));

    // Statistics: lane sources, measured exits, traffic. (The hook reads the status every ~500 ms.)
    let end = tokio::time::Instant::now() + Duration::from_secs(15);
    let rep = loop {
        let rep = r
            .mgr
            .stats_report(StatsRange::All, ExitSort::Traffic, Some(100), 0)
            .await
            .unwrap();
        let lane_bytes: u64 = rep
            .top_endpoints
            .iter()
            .filter(|e| e.id.starts_with("lane:"))
            .map(|e| e.bytes_in + e.bytes_out)
            .sum();
        if lane_bytes >= 600_000 {
            break rep;
        }
        assert!(
            tokio::time::Instant::now() < end,
            "lane traffic never recorded: {:?}",
            rep.top_endpoints
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(
        rep.top_endpoints.iter().any(|e| e.id.starts_with("lane:")),
        "{:?}",
        rep.top_endpoints
    );
    let (rows, total) = r
        .mgr
        .stats_exit_ips(ExitSort::Traffic, 100, 0, None)
        .await
        .unwrap();
    assert!(total >= 1 && !rows.is_empty(), "lane exits were measured");
    assert!(
        rows.iter().map(|x| x.bytes_in + x.bytes_out).sum::<u64>() > 0,
        "traffic is attributed to measured exits"
    );
    assert!(rep.overview.totals.probes_ok > 0, "lane probes are counted");

    // The `system` event stream carried the connected status.
    let mut saw_connected = false;
    while let Ok(ev) = events.try_recv() {
        if let Event::System { status } = ev {
            saw_connected |= status.state == SystemState::Connected;
        }
    }
    assert!(saw_connected, "no `system` event with state connected");

    r.mgr.system_disconnect(false).await.unwrap();
    assert_eq!(r.mgr.system_status().state, SystemState::Disconnected);
    let ms = r.mock.state();
    assert!(ms.fw == Posture::Disarmed && !ms.tun_up && !ms.routes && !ms.dns);
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed_lanes_block_the_network_then_recover_then_restore() {
    let r = Rig::new(true).await;
    let mut events = r.mgr.events();
    r.up().await;
    r.block_lanes();
    let st = r.wait(15, |s| s.state == SystemState::Blocked).await;
    assert!(
        matches!(st.protection, ProtectionState::Blocking { .. }),
        "{:?}",
        st.protection
    );
    assert_eq!(r.mock.state().fw, Posture::Blocking, "netd blocked");
    assert!(r.mock.ok_ops().iter().any(|o| o == "block"));
    assert!(!r.mock.direct_permitted());
    // a `system_blocked` event was published
    let mut blocked = false;
    while let Ok(ev) = events.try_recv() {
        if let Event::SystemBlocked {
            network_blocked, ..
        } = ev
        {
            blocked |= network_blocked;
        }
    }
    assert!(blocked, "no system_blocked event");

    // Recovery with hysteresis.
    r.unblock_lanes();
    let st = r.wait(20, |s| s.state == SystemState::Connected).await;
    assert_eq!(st.protection, ProtectionState::Armed);
    assert_eq!(r.mock.state().fw, Posture::Armed);

    // Emergency restore removes everything (works from any state).
    let rep: SystemRestoreResult = r.mgr.system_restore().await.unwrap();
    assert!(!rep.removed.is_empty() && rep.errors.is_empty(), "{rep:?}");
    let ms = r.mock.state();
    assert!(ms.fw == Posture::Disarmed && !ms.tun_up && !ms.routes && !ms.dns);
    assert_eq!(r.mgr.system_status().state, SystemState::Disconnected);
    let again = r.mgr.system_restore().await.unwrap();
    assert!(again.already_clean, "idempotent");
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protection_toggle_needs_confirmation_and_is_saved() {
    let r = Rig::new(true).await;
    r.up().await;
    let e = r.mgr.system_set_protection(false, false).await.unwrap_err();
    assert_eq!(e.code, "confirmation_required", "{e}");
    assert_eq!(r.mock.state().fw, Posture::Armed, "nothing changed");
    // settings cannot be used to sidestep the confirmation
    let mut s = r.mgr.settings();
    s.system.ip_protection = false;
    let e = r.mgr.set_settings(s).await.unwrap_err();
    assert!(e.to_string().contains("confirmation"), "{e}");
    assert!(r.mgr.settings().system.ip_protection, "refused, not stored");

    let st = r.mgr.system_set_protection(false, true).await.unwrap();
    assert_eq!(st.protection, ProtectionState::Off);
    assert!(!r.mgr.settings().system.ip_protection, "saved");
    assert_eq!(r.mock.state().fw, Posture::Disarmed);
    let st = r.mgr.system_set_protection(true, false).await.unwrap();
    assert!(!matches!(st.protection, ProtectionState::Off));
    assert!(r.mgr.settings().system.ip_protection);
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_state_refresh_and_engine_stop_guard() {
    let r = Rig::new(true).await;
    // not connected: refresh has nothing to refresh
    let e = r.mgr.system_refresh_lanes(&[]).unwrap_err();
    assert_eq!(e.code, "wrong_state");
    r.up().await;
    let e = r
        .mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap_err();
    assert_eq!(e.code, "wrong_state", "{e}");
    let e = r
        .mgr
        .system_connect(Some(ConnectMode::ProxyPool))
        .await
        .unwrap_err();
    assert_eq!(e.code, "wrong_state", "{e}");
    let n: SystemRefreshResult = r.mgr.system_refresh_lanes(&[0, 1]).unwrap();
    assert_eq!(n.refreshed, 2);
    let n = r.mgr.system_refresh_lanes(&[]).unwrap();
    assert_eq!(n.refreshed, 8);
    let e = r.mgr.system_refresh_lanes(&[99]).unwrap_err();
    assert_ne!(e.code, "internal", "{e}");
    // the Tor client is not stopped under a running system mode
    let e = r.mgr.engine_stop().await.unwrap_err();
    assert!(e.to_string().contains("whole-system"), "{e}");
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dns_goes_through_the_engine_resolve_of_the_manager_wrappers() {
    // The Manager wraps the engine in GeoEngine; before the fix it dropped `resolve`/`resolve_ptr`
    // (default "unsupported"), which would have made every DNS answer SERVFAIL in system mode.
    let r = Rig::new(true).await;
    r.up().await;
    r.tor
        .fault
        .inner
        .script_dns("example.com", Some(vec!["93.184.216.34".parse().unwrap()]));
    let mut raw = r.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let me = SocketAddrV4::new(Ipv4Addr::new(198, 18, 0, 2), 40000);
    let q = dns_query("example.com", 0x4242, 1);
    raw.write_packet(&udp_packet(
        me,
        SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), 53),
        &q,
    ))
    .await
    .unwrap();
    let mut buf = vec![0u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(5), raw.read_packet(&mut buf))
        .await
        .expect("no DNS reply")
        .unwrap();
    let (from, _to, payload) = parse_udp(&buf[..n]).expect("udp reply");
    assert_eq!(from.port(), 53);
    assert!(
        payload.windows(4).any(|w| w == [93, 184, 216, 34]),
        "answer carries the scripted address (resolved through Tor): {payload:?}"
    );
    assert_eq!(
        payload[3] & 0x0f,
        0,
        "RCODE must be NOERROR, not SERVFAIL (engine resolve forwarded)"
    );
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_leaves_the_kill_switch_armed_when_protection_is_on() {
    let r = Rig::new(true).await;
    r.up().await;
    r.mgr.shutdown().await;
    assert!(
        r.mgr.system_rules_left_in_place(),
        "rules left in place: reported"
    );
    let ms = r.mock.state();
    assert_ne!(ms.fw, Posture::Disarmed, "rules stay in the kernel");
    assert_eq!(
        ms.fw,
        Posture::Blocking,
        "and the tunnel permit is withdrawn"
    );
    assert!(!r.mock.direct_permitted(), "no direct traffic after exit");
    // the shutdown reached the log, so the user can find out why the network is blocked
    let logs = r.mgr.activity_query(&Default::default());
    assert!(
        logs.iter()
            .any(|e| e.message.contains("stays armed") && e.component == "system"),
        "{:?}",
        logs.iter().map(|e| &e.message).collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_without_protection_leaves_nothing_behind() {
    let r = Rig::new(false).await;
    r.up().await;
    assert_eq!(r.mock.state().fw, Posture::Disarmed);
    r.mgr.shutdown().await;
    assert!(!r.mgr.system_rules_left_in_place());
    let ms = r.mock.state();
    assert!(ms.fw == Posture::Disarmed && !ms.tun_up && !ms.routes && !ms.dns);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_connect_restores_the_saved_mode_on_start_and_the_mode_persists() {
    let dir = tempfile::tempdir().unwrap();
    {
        let r = Rig::with_dir(dir, sys_settings(true)).await;
        r.up().await;
        assert_eq!(r.mgr.settings().system.mode, ConnectMode::WholeSystem);
        let mut s = r.mgr.settings();
        s.system.auto_connect = true;
        r.mgr.set_settings(s).await.unwrap();
        r.mgr.system_disconnect(false).await.unwrap();
        r.mgr.shutdown().await;
        // the process "restarts": a new manager over the same database and a clean mock helper
        let dir = r.dir;
        let mock = MockBackend::shared();
        let tun = MemTunProvider::new(1500);
        let tor = Arc::new(RecEngine {
            fault: FaultEngine::new(),
            targets: Mutex::new(vec![]),
        });
        let mgr = Manager::open(base_cfg(
            &dir.path().join("cirquora.db"),
            tor,
            mock_opts(&mock, &tun),
        ))
        .await
        .unwrap();
        let st = mgr.system_status();
        assert_eq!(st.state, SystemState::Disconnected);
        assert_eq!(st.mode, ConnectMode::WholeSystem, "mode persisted");
        mgr.system_init().await;
        let end = tokio::time::Instant::now() + Duration::from_secs(20);
        while mgr.system_status().state != SystemState::Connected {
            assert!(tokio::time::Instant::now() < end, "auto_connect failed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(mock.state().fw, Posture::Armed);
        mgr.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rules_from_an_earlier_run_are_adopted_and_keep_the_network_blocked() {
    let dir = tempfile::tempdir().unwrap();
    let r = Rig::with_dir(dir, sys_settings(true)).await;
    r.up().await;
    // simulate a daemon crash: the new manager opens while the kernel still holds the rules
    let ms = r.mock.state();
    assert_eq!(ms.fw, Posture::Armed);
    let mock = r.mock.clone();
    let tun = MemTunProvider::new(1500);
    let tor = Arc::new(RecEngine {
        fault: FaultEngine::new(),
        targets: Mutex::new(vec![]),
    });
    let dir2 = tempfile::tempdir().unwrap();
    let m2 = Manager::open(base_cfg(
        &dir2.path().join("cirquora.db"),
        tor,
        mock_opts(&mock, &tun),
    ))
    .await
    .unwrap();
    m2.system_init().await;
    let st = m2.system_status();
    assert_eq!(st.state, SystemState::Disconnected);
    assert!(
        matches!(st.protection, ProtectionState::Blocking { .. }),
        "adopted rules are reported as blocking: {:?}",
        st.protection
    );
    assert_eq!(mock.state().fw, Posture::Blocking, "fail closed");
    // restore from the new daemon cleans up
    let rep = m2.system_restore().await.unwrap();
    assert!(!rep.removed.is_empty());
    assert_eq!(mock.state().fw, Posture::Disarmed);
    m2.shutdown().await;
    r.mgr.shutdown().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_helper_is_a_typed_error_and_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let tun = MemTunProvider::new(1500);
    let tor = Arc::new(RecEngine {
        fault: FaultEngine::new(),
        targets: Mutex::new(vec![]),
    });
    let sock = dir.path().join("no-such-dir").join("netd.sock");
    let opts = SystemOptions {
        helper_socket: Some(sock.to_string_lossy().into_owned()),
        tun: Some(tun.clone()),
        config: Some(SystemConfig::for_tests()),
        // This test is about a missing helper: pretend to be the service so the interactive-user refusal does not apply.
        require_service: Some(false),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(base_cfg(&dir.path().join("cirquora.db"), tor, opts))
        .await
        .unwrap();
    let e = mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap_err();
    assert_eq!(e.code, "helper_missing", "{e}");
    assert!(
        e.message.contains("netd.sock") && e.message.contains("nothing was changed"),
        "{e}"
    );
    assert_eq!(mgr.system_status().state, SystemState::Disconnected);
    assert_eq!(tun.acquired(), 0, "no TUN was requested");
    let e = mgr.system_restore().await.unwrap_err();
    assert_eq!(e.code, "helper_missing", "{e}");
    // the mode is not saved by a failed connect
    assert_eq!(mgr.settings().system.mode, ConnectMode::ProxyPool);
    // init without a helper is quiet
    mgr.system_init().await;
    mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disabled_system_mode_answers_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let tor = Arc::new(RecEngine {
        fault: FaultEngine::new(),
        targets: Mutex::new(vec![]),
    });
    let opts = SystemOptions {
        enabled: false,
        ..SystemOptions::default()
    };
    let mgr = Manager::open(base_cfg(&dir.path().join("cirquora.db"), tor, opts))
        .await
        .unwrap();
    assert!(!mgr.system_available());
    assert_eq!(mgr.system_status().state, SystemState::Disconnected);
    let e = mgr.system_connect(None).await.unwrap_err();
    assert_eq!(e.code, "unsupported");
    mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn privacy_no_destinations_in_the_statistics_database() {
    let r = Rig::new(true).await;
    r.up().await;
    r.tor
        .fault
        .inner
        .script_dns("example.com", Some(vec!["93.184.216.34".parse().unwrap()]));
    let peer = r.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let host = ClientHost::start(peer, 64 * 1024);
    let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
    r.mgr
        .system_controller()
        .unwrap()
        .names()
        .record(dst.ip(), "example.com");
    let data = vec![7u8; 50_000];
    assert!(echo(&host, dst, &data).await == data);
    // wait until lane traffic was recorded, then collect every textual surface
    let end = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let rep = r
            .mgr
            .stats_report(StatsRange::All, ExitSort::Traffic, Some(1000), 0)
            .await
            .unwrap();
        if rep
            .top_endpoints
            .iter()
            .any(|e| e.bytes_in + e.bytes_out > 0)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < end,
            "no lane traffic recorded"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let needles = ["93.184.216.34", "example.com", "93.184.216.34:443"];
    let json = r
        .mgr
        .stats_export(cirquora_ipc::StatsExportFormat::Json)
        .await
        .unwrap();
    let csv = r
        .mgr
        .stats_export(cirquora_ipc::StatsExportFormat::Csv)
        .await
        .unwrap();
    let report = serde_json::to_string(
        &r.mgr
            .stats_report(StatsRange::All, ExitSort::Traffic, Some(1000), 0)
            .await
            .unwrap(),
    )
    .unwrap();
    let status = serde_json::to_string(&r.mgr.system_status()).unwrap();
    for (what, text) in [
        ("json", &json),
        ("csv", &csv),
        ("report", &report),
        ("system status", &status),
    ] {
        for n in needles {
            assert!(!text.contains(n), "{what} leaks {n}");
        }
    }
    for e in r.mgr.activity_query(&Default::default()) {
        for n in needles {
            assert!(!e.message.contains(n), "log leaks {n}: {}", e.message);
        }
    }
    // and the database file itself
    let db = r.dir.path().join("cirquora.db");
    r.mgr.system_disconnect(false).await.unwrap();
    r.mgr.shutdown().await;
    let mut bytes = std::fs::read(&db).unwrap();
    for ext in ["-wal", "-shm"] {
        let mut p = db.clone().into_os_string();
        p.push(ext);
        if let Ok(b) = std::fs::read(p) {
            bytes.extend(b);
        }
    }
    for n in needles {
        assert!(
            !bytes.windows(n.len()).any(|w| w == n.as_bytes()),
            "database file contains {n}"
        );
    }
}

// ---------------------------------------------------------------- IPC round trips

async fn serve(r: &Rig) -> (IpcServer, Endpoint) {
    serve_mgr(r.dir.path(), &r.mgr).await
}

async fn serve_mgr(dir: &std::path::Path, mgr: &Manager) -> (IpcServer, Endpoint) {
    #[cfg(unix)]
    let ep = Endpoint::from_path(dir.join("run").join("d.sock"));
    #[cfg(windows)]
    let ep = Endpoint::from_path(format!(
        r"\\.\pipe\cirquora-sys-test-{}",
        dir.file_name().unwrap().to_string_lossy().replace('.', "_")
    ));
    let server = IpcServer::bind(
        ep.clone(),
        Arc::new(IpcHandler::new(mgr.clone())),
        ServerConfig::default(),
    )
    .await
    .unwrap();
    (server, ep)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ipc_round_trips_events_and_error_codes() {
    let r = Rig::new(true).await;
    let (server, ep) = serve(&r).await;
    let c = IpcClient::connect(&ep).await.unwrap();
    let mut rx = c.events();
    c.subscribe(vec![Topic::System]).await.unwrap();

    let st: SystemStatus = c.call(Command::SystemStatus).await.unwrap();
    assert_eq!(st.state, SystemState::Disconnected);
    let st: SystemStatus = c
        .call(Command::SystemConnect {
            mode: Some(ConnectMode::WholeSystem),
            accept_incomplete_relay_list: false,
        })
        .await
        .unwrap();
    assert_eq!(st.mode, ConnectMode::WholeSystem);
    r.wait(20, |s| s.state == SystemState::Connected).await;

    // events: coalesced `system` statuses arrive on the topic
    let mut got = false;
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < end && !got {
        if let Ok(Ok(Event::System { status })) =
            tokio::time::timeout(Duration::from_millis(300), rx.recv()).await
        {
            got |= status.state == SystemState::Connected;
        }
    }
    assert!(got, "no `system` event over IPC");

    // typed errors
    let e = c
        .call::<SystemStatus>(Command::SystemSetProtection {
            enabled: false,
            confirmed: false,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&e, ClientError::Wire(w) if w.code == "confirmation_required"),
        "{e:?}"
    );
    let e = c
        .call::<SystemStatus>(Command::SystemConnect {
            mode: None,
            accept_incomplete_relay_list: false,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&e, ClientError::Wire(w) if w.code == "wrong_state"),
        "{e:?}"
    );

    let n: SystemRefreshResult = c
        .call(Command::SystemRefreshLanes { ids: vec![3] })
        .await
        .unwrap();
    assert_eq!(n.refreshed, 1);
    let st: SystemStatus = c
        .call(Command::SystemSetProtection {
            enabled: false,
            confirmed: true,
        })
        .await
        .unwrap();
    assert_eq!(st.protection, ProtectionState::Off);
    let st: SystemStatus = c
        .call(Command::SystemDisconnect {
            restore_network: true,
        })
        .await
        .unwrap();
    assert_eq!(st.state, SystemState::Disconnected);
    assert!(r.mock.ok_ops().iter().any(|o| o == "restore"));
    server.shutdown(Duration::from_secs(1)).await;
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lanes_outside_8_to_22_are_rejected_end_to_end() {
    let r = Rig::new(true).await;
    let (server, ep) = serve(&r).await;
    let c = IpcClient::connect(&ep).await.unwrap();
    let base: cirquora_core::AppSettings = c.call(Command::GetSettings).await.unwrap();
    for n in [0u8, 7, 23, 255] {
        let mut s = base.clone();
        s.system.lanes = n;
        let e = c
            .call::<cirquora_core::AppSettings>(Command::SetSettings { settings: s })
            .await
            .unwrap_err();
        assert!(
            matches!(&e, ClientError::Wire(w) if w.code == "invalid_config"),
            "{n}: {e:?}"
        );
    }
    assert_eq!(r.mgr.settings().system.lanes, 8, "nothing was stored");
    for n in [8u8, 22] {
        let mut s = base.clone();
        s.system.lanes = n;
        let back: cirquora_core::AppSettings =
            c.call(Command::SetSettings { settings: s }).await.unwrap();
        assert_eq!(back.system.lanes, n);
    }
    // raw JSON with a number that does not even fit u8 is a bad request, never accepted
    let mut v = serde_json::to_value(&base).unwrap();
    v["system"]["lanes"] = serde_json::json!(300);
    assert!(serde_json::from_value::<cirquora_core::AppSettings>(v).is_err());
    server.shutdown(Duration::from_secs(1)).await;
    r.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changing_the_lane_count_while_connected_applies_live() {
    let r = Rig::new(true).await;
    r.up().await;
    let mut s = r.mgr.settings();
    s.system.lanes = 10;
    r.mgr.set_settings(s).await.unwrap();
    // The swap is make-before-break: at no point may the network be blocked or the state fall back to Connecting.
    let end = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let st = r.mgr.system_status();
        assert!(
            matches!(
                st.state,
                SystemState::Connected | SystemState::Degraded { .. }
            ),
            "gap during the live change: {st:?}"
        );
        if st.lanes_total == 10 && st.lanes_alive == 10 && st.state == SystemState::Connected {
            break;
        }
        assert!(tokio::time::Instant::now() < end, "never settled: {st:?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(r.mock.state().fw, Posture::Armed);
    r.mgr.shutdown().await;
}

// ---------------------------------------------------------------- the GeoIP updater and Tor

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn geoip_updates_default_to_tor_and_direct_is_only_a_warned_user_choice() {
    use cirquora_core::GeoipVia;
    let r = Rig::new(true).await;
    // default: via Tor
    assert_eq!(r.mgr.settings().geoip_update_via, GeoipVia::Tor);
    r.up().await;
    // (the dialer-level assertion that the default route is Tor lives in geoip.rs unit tests)
    let logs = r.mgr.activity_query(&Default::default());
    assert!(
        !logs.iter().any(|e| e.message.contains("geoip_update_via")),
        "no warning while the updater goes through Tor"
    );
    // choosing `direct` is the user's choice, but a PROTECTED connect refuses it (I2), clearly
    let mut s = r.mgr.settings();
    s.geoip_update_via = GeoipVia::Direct;
    r.mgr.set_settings(s).await.unwrap();
    r.mgr.system_disconnect(false).await.unwrap();
    let e = r
        .mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap_err();
    assert_eq!(e.code, "direct_egress_feature", "{e}");
    assert!(e.message.contains("geoip_update_via=direct"), "{e}");
    // ... and an unprotected one only warns, loudly
    let mut s = r.mgr.settings();
    s.system.ip_protection = false;
    r.mgr.set_settings(s).await.unwrap();
    r.mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap();
    let logs = r.mgr.activity_query(&Default::default());
    assert!(
        logs.iter()
            .any(|e| e.message.contains("geoip_update_via") && e.message.contains("bypass Tor")),
        "connect must warn about a direct GeoIP route"
    );
    r.mgr.shutdown().await;
}

// ---------------------------------------------------------------- K1: relay policy, direct egress, hand-over

/// A mock Tor engine that claims to be the C Tor backend (its relay list can be incomplete).
struct KindEngine {
    inner: Arc<cirquora_engine::MockEngine>,
}

#[async_trait]
impl TorEngine for KindEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::CTor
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
    async fn resolve(&self, n: &str, o: &StreamOptions) -> Result<Vec<IpAddr>> {
        self.inner.resolve(n, o).await
    }
    async fn resolve_ptr(&self, ip: IpAddr, o: &StreamOptions) -> Result<Vec<String>> {
        self.inner.resolve_ptr(ip, o).await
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
    fn ack_relay_endpoints(&self, g: u64) {
        self.inner.ack_relay_endpoints(g)
    }
}

async fn ctor_manager(
    protection: bool,
) -> (
    tempfile::TempDir,
    Manager,
    Arc<MockBackend>,
    Arc<cirquora_engine::MockEngine>,
) {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockBackend::shared();
    let tun = MemTunProvider::new(1500);
    let eng = cirquora_engine::MockEngine::new(cirquora_engine::MockBehavior::default());
    eng.set_relay_endpoints(vec!["203.0.113.1:9001".parse().unwrap()], false);
    eng.start().await.unwrap();
    let ke: Arc<dyn TorEngine> = Arc::new(KindEngine { inner: eng.clone() });
    let mut c = ManagerConfig::new(dir.path().join("cirquora.db"), ke);
    c.shutdown_deadline = Duration::from_secs(10);
    c.system = mock_opts(&mock, &tun);
    let mgr = Manager::open(c).await.unwrap();
    let mut s = mgr.settings();
    s.system = sys_settings(protection);
    mgr.set_settings(s).await.unwrap();
    (dir, mgr, mock, eng)
}

fn is_clean(m: &MockBackend) -> bool {
    let st = m.state();
    st.fw == Posture::Disarmed && !st.tun_up && !st.routes && !st.dns
}

async fn wait_state(mgr: &Manager, secs: u64, f: impl Fn(&SystemStatus) -> bool) -> SystemStatus {
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let s = mgr.system_status();
        if f(&s) {
            return s;
        }
        assert!(
            tokio::time::Instant::now() < end,
            "condition not reached; status {s:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incomplete_relay_list_is_refused_by_default_and_accepted_per_connect() {
    let (dir, mgr, mock, _eng) = ctor_manager(true).await;
    // default policy: refused, nothing installed, typed error
    let e = mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap_err();
    assert_eq!(e.code, "relay_list_incomplete", "{e}");
    assert!(is_clean(&mock), "{:?}", mock.state());

    // explicit acceptance for ONE connect (API), logged as weakening the kill switch
    mgr.system_connect_with(
        Some(ConnectMode::WholeSystem),
        cirquora_daemon::SystemConnectOptions {
            accept_incomplete_relay_list: true,
        },
    )
    .await
    .unwrap();
    wait_state(&mgr, 20, |s| s.state == SystemState::Connected).await;
    assert!(mock.leaks().is_empty());
    let logs = mgr.activity_query(&Default::default());
    assert!(
        logs.iter()
            .any(|e| e.message.contains("accept-incomplete-relay-list")
                && e.message.contains("weaker")),
        "the weakening must be logged"
    );
    mgr.system_disconnect(false).await.unwrap();

    // the choice is not sticky: the plain connect is refused again
    let e = mgr
        .system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap_err();
    assert_eq!(e.code, "relay_list_incomplete", "{e}");
    assert!(is_clean(&mock));

    // the same through the IPC argument
    let (_server, ep) = serve_mgr(dir.path(), &mgr).await;
    let c = IpcClient::connect(&ep).await.unwrap();
    let r: std::result::Result<SystemStatus, ClientError> = c
        .call(Command::SystemConnect {
            mode: Some(ConnectMode::WholeSystem),
            accept_incomplete_relay_list: false,
        })
        .await;
    assert!(
        matches!(&r, Err(ClientError::Wire(w)) if w.code == "relay_list_incomplete"),
        "{r:?}"
    );
    let st: SystemStatus = c
        .call(Command::SystemConnect {
            mode: Some(ConnectMode::WholeSystem),
            accept_incomplete_relay_list: true,
        })
        .await
        .unwrap();
    assert_eq!(st.mode, ConnectMode::WholeSystem);
    wait_state(&mgr, 20, |s| s.state == SystemState::Connected).await;
    mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incomplete_relay_list_does_not_matter_without_protection() {
    let (_dir, mgr, _mock, _eng) = ctor_manager(false).await;
    mgr.system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap();
    wait_state(&mgr, 20, |s| s.state == SystemState::Connected).await;
    mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_direct_geoip_setting_refuses_protected_connect_and_flags_a_running_session() {
    use cirquora_core::GeoipVia;
    let r = Rig::new(true).await;
    // declared while a protected session runs: typed error in the status, session untouched
    r.up().await;
    let mut s = r.mgr.settings();
    s.geoip_update_via = GeoipVia::Direct;
    r.mgr.set_settings(s).await.unwrap();
    let st = r.mgr.system_status();
    assert!(
        st.last_error
            .as_deref()
            .unwrap_or("")
            .contains("direct_egress_feature"),
        "{:?}",
        st.last_error
    );
    assert_eq!(st.state, SystemState::Connected);
    // setting it back to Tor clears the declaration: the next protected connect is fine
    r.mgr.system_disconnect(false).await.unwrap();
    let mut s = r.mgr.settings();
    s.geoip_update_via = GeoipVia::Tor;
    r.mgr.set_settings(s).await.unwrap();
    r.up().await;
    r.mgr.shutdown().await;
}

#[cfg(unix)]
mod handoff {
    use super::*;
    use cirquora_netd::transport::unix::{bind, serve, UnixListenCfg};
    use cirquora_netd::transport::Endpoint as NetdEndpoint;
    use cirquora_netd::NetdClient;
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_util::sync::CancellationToken;

    struct Counting {
        inner: cirquora_daemon::system::HelperFdSource,
        n: AtomicUsize,
    }

    #[async_trait]
    impl cirquora_system::FdSource for Counting {
        async fn take_fd(
            &self,
            plan: &cirquora_netd::NetPlan,
        ) -> std::io::Result<(std::os::fd::OwnedFd, cirquora_tunstack::FdFraming)> {
            self.n.fetch_add(1, Ordering::SeqCst);
            self.inner.take_fd(plan).await
        }
    }

    /// The real `NetdClient` over a real unix socket against a `NetdServer` with the mock backend: the TUN
    /// descriptor travels as SCM_RIGHTS, the daemon adopts it (`HelperFdSource`), and after the helper reports
    /// a re-created TUN (`reconcile`) the daemon asks for the descriptor again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tun_descriptor_is_adopted_and_taken_again_after_the_tun_is_recreated() {
        let dir = tempfile::tempdir().unwrap();
        let me = std::fs::metadata(dir.path()).unwrap().uid();
        let mock = MockBackend::shared();
        let engine = Arc::new(cirquora_netd::Engine::new(mock.clone()));
        let mut sc = cirquora_netd::ServerConfig::new(cirquora_netd::peer::PeerPolicy {
            allowed_uids: vec![me],
            allowed_sids: vec![],
            allow_root: false,
        });
        sc.mutating_burst = 1000;
        let server = cirquora_netd::NetdServer::new(engine, sc);
        let sock = dir.path().join("netd.sock");
        let l = bind(&UnixListenCfg {
            path: sock.clone(),
            owner_uid: None,
            dir_owner: me,
        })
        .unwrap();
        let cancel = CancellationToken::new();
        tokio::spawn(serve(server, l, cancel.clone()));
        let client = Arc::new(NetdClient::new(NetdEndpoint {
            path: sock.to_str().unwrap().into(),
            expected_server_uids: vec![me],
            dir_owner: me,
        }));
        let fd_src = Arc::new(Counting {
            inner: cirquora_daemon::system::HelperFdSource(client.clone()),
            n: AtomicUsize::new(0),
        });

        let tor = Arc::new(RecEngine {
            fault: FaultEngine::new(),
            targets: Mutex::new(vec![]),
        });
        let mut cfg = base_cfg(
            &dir.path().join("cirquora.db"),
            tor,
            SystemOptions {
                backend: Some(client.clone()),
                fd_source: Some(fd_src.clone()),
                config: Some(SystemConfig::for_tests()),
                ..SystemOptions::default()
            },
        );
        cfg.shutdown_deadline = Duration::from_secs(10);
        let mgr = Manager::open(cfg).await.unwrap();
        let mut s = mgr.settings();
        s.system = sys_settings(true);
        mgr.set_settings(s).await.unwrap();

        mgr.system_connect(Some(ConnectMode::WholeSystem))
            .await
            .unwrap();
        wait_state(&mgr, 20, |s| s.state == SystemState::Connected).await;
        assert_eq!(fd_src.n.load(Ordering::SeqCst), 1, "one hand-over");
        assert!(
            mock.take_handoff_peer().unix.is_some(),
            "a real descriptor was passed"
        );

        // the helper lost the TUN: reconcile re-creates it, the daemon takes a fresh descriptor
        mock.tamper_tun_gone();
        let end = tokio::time::Instant::now() + Duration::from_secs(20);
        while fd_src.n.load(Ordering::SeqCst) < 2 {
            assert!(tokio::time::Instant::now() < end, "no re-handoff");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        wait_state(&mgr, 20, |s| s.state == SystemState::Connected).await;
        assert!(mock.state().tun_up);
        assert!(mock.leaks().is_empty());
        mgr.system_disconnect(false).await.unwrap();
        mgr.shutdown().await;
        cancel.cancel();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn network_change_repairs_routes_and_protection_off_does_not_break_the_repair() {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockBackend::shared();
    let tun = MemTunProvider::new(1500);
    let tor = Arc::new(RecEngine {
        fault: FaultEngine::new(),
        targets: Mutex::new(vec![]),
    });
    let mut sc = SystemConfig::for_tests();
    // only the explicit signal (or the wake detector) may trigger a reconcile in this test
    sc.timing.reconcile_interval = Duration::from_secs(3600);
    let mut cfg = base_cfg(
        &dir.path().join("cirquora.db"),
        tor,
        SystemOptions {
            backend: Some(mock.clone()),
            tun: Some(tun),
            config: Some(sc),
            ..SystemOptions::default()
        },
    );
    cfg.shutdown_deadline = Duration::from_secs(10);
    let mgr = Manager::open(cfg).await.unwrap();
    let mut s = mgr.settings();
    s.system = sys_settings(true);
    mgr.set_settings(s).await.unwrap();
    mgr.system_connect(Some(ConnectMode::WholeSystem))
        .await
        .unwrap();
    wait_state(&mgr, 20, |s| s.state == SystemState::Connected).await;

    mock.tamper_routes_gone();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!mock.state().routes, "nothing repairs it without a signal");
    mgr.system_network_changed();
    let end = tokio::time::Instant::now() + Duration::from_secs(10);
    while !(mock.state().routes && mock.state().dns) {
        assert!(tokio::time::Instant::now() < end, "routes not repaired");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // protection off at runtime, then drift: the repair (re-prepare) must still work (netd last_plan)
    mgr.system_set_protection(false, true).await.unwrap();
    mock.tamper_routes_gone();
    mgr.system_network_changed();
    let end = tokio::time::Instant::now() + Duration::from_secs(10);
    while !(mock.state().routes && mock.state().dns) {
        assert!(
            tokio::time::Instant::now() < end,
            "routes not repaired after protection off: {:?}",
            mgr.system_status().last_error
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let le = mgr.system_status().last_error.unwrap_or_default();
    assert!(!le.contains("drift_unrepaired"), "{le}");
    mgr.shutdown().await;
}

#[test]
fn default_system_config_names_the_platform_tun_and_the_daemon_identity() {
    let dir = tempfile::tempdir().unwrap();
    let c = cirquora_daemon::system::default_system_config(&dir.path().join("cirquora.db"));
    #[cfg(target_os = "macos")]
    assert_eq!(c.tun_name, "utun9", "macOS: the plan must name utun<N>");
    #[cfg(not(target_os = "macos"))]
    assert_eq!(c.tun_name, "cirquora0");
    #[cfg(unix)]
    assert!(
        c.identity.uid.is_some(),
        "the helper's engine pin needs a uid"
    );
    c.validate().unwrap();
}

fn _unused(_: CirquoraError) {}

// ---------------------------------------------------------------- raw packet helpers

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

fn udp_packet(src: SocketAddrV4, dst: SocketAddrV4, payload: &[u8]) -> Vec<u8> {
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

fn parse_udp(pkt: &[u8]) -> Option<(SocketAddrV4, SocketAddrV4, Vec<u8>)> {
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

fn dns_query(name: &str, id: u16, qtype: u16) -> Vec<u8> {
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

// ---------------------------------------------------------------- privilege separation

mod separation {
    use super::*;
    use cirquora_daemon::system::ServiceContext;
    use cirquora_netd::config::{IdentityPin, NetdConfig};
    use cirquora_netd::ProcessIdentity;
    use cirquora_system::gateway::{EnginePolicy, GrantKind, Grants, PolicyBackend};
    use cirquora_system::service::{ServiceConfig, StaticPin};

    fn svc() -> ServiceConfig {
        ServiceConfig {
            engine_uids: vec![301],
            controller_uids: vec![302],
            user_uids: vec![1000],
            ..Default::default()
        }
    }
    fn netd() -> NetdConfig {
        NetdConfig {
            allowed_uids: vec![302],
            engine_uids: vec![301],
            ..Default::default()
        }
    }
    fn uid(u: u32) -> ProcessIdentity {
        ProcessIdentity {
            uid: Some(u),
            ..Default::default()
        }
    }
    fn pin() -> StaticPin {
        StaticPin(IdentityPin {
            uids: vec![301],
            ..Default::default()
        })
    }

    #[test]
    fn the_service_identity_is_verified_against_the_pin_and_the_interactive_user_is_refused() {
        // the engine account passes and the context carries exactly that identity
        let ctx = ServiceContext::verify_as(svc(), &pin(), Some(&netd()), uid(301)).unwrap();
        assert_eq!(ctx.identity.uid, Some(301));
        // the interactive user (what the old code derived from the data-dir owner), the controller, root,
        // and an engine account the helper does not pin are all refused
        for bad in [1000u32, 302, 0, 4711] {
            assert!(
                ServiceContext::verify_as(svc(), &pin(), Some(&netd()), uid(bad)).is_err(),
                "uid {bad}"
            );
        }
        // an empty pin (helper without engine_uids) fails closed
        assert!(ServiceContext::verify_as(
            svc(),
            &StaticPin(IdentityPin::default()),
            None,
            uid(301)
        )
        .is_err());
        // netd.json that lets the engine in as a helper peer
        let mut n = netd();
        n.allowed_uids.push(301);
        assert!(ServiceContext::verify_as(svc(), &pin(), Some(&n), uid(301)).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn plan_identity_equals_the_pin_and_only_the_user_can_switch_the_kill_switch_off() {
        let dir = tempfile::tempdir().unwrap();
        let mock = MockBackend::shared();
        let tun = MemTunProvider::new(1500);
        let tor = Arc::new(RecEngine {
            fault: FaultEngine::new(),
            targets: Mutex::new(vec![]),
        });
        let grants = Grants::new(Duration::from_secs(30));
        // What the helper side of the gateway enforces: the engine uid, never a user/controller.
        let policy: Arc<PolicyBackend> = Arc::new(PolicyBackend::new(
            mock.clone(),
            grants.clone(),
            EnginePolicy::from_service(&svc()),
        ));
        let ctx =
            Arc::new(ServiceContext::verify_as(svc(), &pin(), Some(&netd()), uid(301)).unwrap());
        let opts = SystemOptions {
            backend: Some(policy.clone()),
            tun: Some(tun.clone()),
            service: Some(ctx),
            // production timing is fine for a connect + disconnect
            config: None,
            ..SystemOptions::default()
        };
        let mgr = Manager::open(base_cfg(&dir.path().join("cirquora.db"), tor.clone(), opts))
            .await
            .unwrap();
        let mut s = mgr.settings();
        s.system = sys_settings(true);
        mgr.set_settings(s).await.unwrap();
        // The service is not refused, and the plan it sent (identity = process identity = pin) was accepted by
        // the policy, which rejects every other uid.
        mgr.system_connect(Some(ConnectMode::WholeSystem))
            .await
            .expect("the engine service connects");
        assert!(!mock.direct_permitted());
        assert_ne!(
            mock.state().fw,
            Posture::Disarmed,
            "kill switch armed through the gateway policy"
        );
        // T10: the engine side cannot switch the kill switch off by itself ...
        let e = mgr.system_disconnect(false).await.unwrap_err();
        assert_eq!(e.code, "netd_failed", "{e}");
        assert!(e.message.contains("only the user"), "{e}");
        assert_ne!(
            mock.state().fw,
            Posture::Disarmed,
            "still armed after the refused disconnect"
        );
        assert!(!mock.direct_permitted());
        // ... and the user's grant (made on the control socket) lets it.
        grants.grant(GrantKind::ProtectionOff);
        mgr.system_disconnect(false)
            .await
            .expect("disconnect under a user grant");
        assert_eq!(mock.state().fw, Posture::Disarmed);
        mgr.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_plan_with_the_data_dir_owner_identity_is_refused_by_the_gateway_policy() {
        // The pre-fix behaviour: identity = whoever owns the data dir (the interactive user, uid 1000).
        let dir = tempfile::tempdir().unwrap();
        let mock = MockBackend::shared();
        let tun = MemTunProvider::new(1500);
        let tor = Arc::new(RecEngine {
            fault: FaultEngine::new(),
            targets: Mutex::new(vec![]),
        });
        let policy = Arc::new(PolicyBackend::new(
            mock.clone(),
            Grants::new(Duration::from_secs(30)),
            EnginePolicy::from_service(&svc()),
        ));
        let mut cfg = SystemConfig::for_tests(); // identity uid 1000, like the old derivation
        cfg.identity = uid(1000);
        let opts = SystemOptions {
            backend: Some(policy),
            tun: Some(tun),
            config: Some(cfg),
            ..SystemOptions::default()
        };
        let mgr = Manager::open(base_cfg(&dir.path().join("cirquora.db"), tor, opts))
            .await
            .unwrap();
        let mut s = mgr.settings();
        s.system = sys_settings(true);
        mgr.set_settings(s).await.unwrap();
        let e = mgr
            .system_connect(Some(ConnectMode::WholeSystem))
            .await
            .unwrap_err();
        assert_eq!(e.code, "netd_failed", "{e}");
        // Only the controller's idempotent rollback (teardown) got through; nothing armed or prepared anything.
        let ops = mock.ok_ops();
        assert!(
            !ops.iter().any(|o| o == "arm_protection" || o == "prepare"),
            "{ops:?}"
        );
        assert_eq!(mock.state().fw, Posture::Disarmed);
        mgr.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_embedded_manager_refuses_whole_system_with_requires_service_but_runs_the_proxy_pool(
    ) {
        for forced in [None, Some(true)] {
            let dir = tempfile::tempdir().unwrap();
            let mock = MockBackend::shared();
            let tun = MemTunProvider::new(1500);
            let tor = Arc::new(RecEngine {
                fault: FaultEngine::new(),
                targets: Mutex::new(vec![]),
            });
            // `None` = the automatic rule: the process would talk to the real helper (no backend override) and
            // is not the engine service.
            let opts = match forced {
                None => SystemOptions {
                    helper_socket: Some(
                        dir.path().join("none.sock").to_string_lossy().into_owned(),
                    ),
                    tun: Some(tun.clone()),
                    config: Some(SystemConfig::for_tests()),
                    ..SystemOptions::default()
                },
                Some(f) => SystemOptions {
                    require_service: Some(f),
                    ..mock_opts(&mock, &tun)
                },
            };
            let mgr = Manager::open(base_cfg(&dir.path().join("cirquora.db"), tor, opts))
                .await
                .unwrap();
            let mut s = mgr.settings();
            s.system = sys_settings(true);
            mgr.set_settings(s).await.unwrap();
            let e = mgr
                .system_connect(Some(ConnectMode::WholeSystem))
                .await
                .unwrap_err();
            assert_eq!(e.code, "requires_service", "{e}");
            assert!(e.message.contains("background service"), "{e}");
            assert_eq!(mgr.system_status().state, SystemState::Disconnected);
            assert_eq!(tun.acquired(), 0, "no TUN requested");
            assert!(mock.ok_ops().is_empty(), "the helper was not touched");
            assert_eq!(
                mgr.settings().system.mode,
                ConnectMode::ProxyPool,
                "the refused mode is not saved"
            );
            // system_init (what the embedded backend runs at start) is quiet and does not talk to the helper
            mgr.system_init().await;
            // the proxy pool keeps working in the same process (it needs a proxy to start)
            pool_proxy(&mgr, "p").await;
            mgr.system_connect(Some(ConnectMode::ProxyPool))
                .await
                .expect("proxy-pool mode is not refused");
            mgr.shutdown().await;
        }
    }
}

// ---------------------------------------------------------------- proxy-pool mode: the phase is the pool's

async fn free_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

async fn pool_proxy(mgr: &Manager, name: &str) -> cirquora_core::ProxyId {
    let p =
        cirquora_core::ProxyConfig::new(name, free_port().await, cirquora_core::Protocol::Socks5);
    mgr.create_proxy(p).await.unwrap().config.id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pool_connect_and_disconnect_reflect_the_proxies_and_stay_stopped() {
    let r = Rig::new(true).await;
    let mut events = r.mgr.events();
    // zero proxies: a clear error, nothing is saved or started
    let e = r
        .mgr
        .system_connect(Some(ConnectMode::ProxyPool))
        .await
        .unwrap_err();
    assert_eq!(e.code, "no_proxies", "{e}");
    assert!(e.message.contains("create a proxy first"), "{e}");
    assert_eq!(r.mgr.system_status().state, SystemState::Disconnected);

    let ids = vec![
        pool_proxy(&r.mgr, "a").await,
        pool_proxy(&r.mgr, "b").await,
        pool_proxy(&r.mgr, "c").await,
    ];
    // proxies exist but none is wanted running: disconnected, 0 of 3
    let s = r.mgr.system_status();
    assert_eq!(s.state, SystemState::Disconnected);
    assert_eq!((s.lanes_alive, s.lanes_total), (0, 3));

    let s = r
        .mgr
        .system_connect(Some(ConnectMode::ProxyPool))
        .await
        .unwrap();
    assert_eq!(s.mode, ConnectMode::ProxyPool);
    let s = r.wait(20, |s| s.state == SystemState::Connected).await;
    assert_eq!((s.lanes_alive, s.lanes_total), (3, 3));
    // the controller itself did nothing: no network rule was touched
    assert!(
        r.mock.ok_ops().is_empty(),
        "pool mode never talks to the helper"
    );
    // a second Connect is harmless
    r.mgr
        .system_connect(Some(ConnectMode::ProxyPool))
        .await
        .unwrap();

    // a proxy stopped by the user is no longer wanted: the rest still count as connected
    r.mgr.stop_proxy(&ids[0], false).await.unwrap();
    let s = r.mgr.system_status();
    assert_eq!(s.state, SystemState::Connected);
    assert_eq!((s.lanes_alive, s.lanes_total), (2, 2));

    // Disconnect stops everything, touches no whole-system rule, and nothing comes back by itself
    let s = r.mgr.system_disconnect(false).await.unwrap();
    assert_eq!(s.state, SystemState::Disconnected);
    for id in &ids {
        assert_eq!(
            r.mgr.get_proxy(id).unwrap().status.state,
            cirquora_core::HealthState::Stopped
        );
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(r.mgr.system_status().state, SystemState::Disconnected);
    for id in &ids {
        assert_eq!(
            r.mgr.get_proxy(id).unwrap().status.state,
            cirquora_core::HealthState::Stopped,
            "auto-recover must not revive a proxy the user disconnected"
        );
    }
    assert!(
        r.mock.ok_ops().is_empty(),
        "disconnect left the firewall alone"
    );

    // the tray / CLI got the transitions as `system` events
    let mut phases = vec![];
    while let Ok(ev) = events.try_recv() {
        if let Event::System { status } = ev {
            phases.push(status.state);
        }
    }
    assert!(phases.contains(&SystemState::Connected), "{phases:?}");
    assert_eq!(
        phases.last(),
        Some(&SystemState::Disconnected),
        "{phases:?}"
    );
    r.mgr.shutdown().await;
}
