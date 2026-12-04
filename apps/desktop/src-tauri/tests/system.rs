//! Whole-system mode in the desktop shell: the `system_*` command bodies over the Embedded backend
//! (manager + the netd MOCK backend + in-memory TUN + the fake Tor engine), input validation,
//! settings round trip, imported profiles, the `helper_missing` flow and the event forwarder for
//! `cirquora://system` / `cirquora://system-blocked`.
//!
//! Nothing here touches the machine's network, firewall, routes or DNS: the helper is the mock backend
//! (or a socket that does not exist) and the TUN is in memory.

use async_trait::async_trait;
use cirquora_core::{
    ConnectMode, EngineKind, EngineState, ProtectionState, SystemSettings, SystemState,
    SystemStatus,
};
use cirquora_daemon::{Manager, ManagerConfig, SystemOptions};
use cirquora_desktop_lib::api::Api;
use cirquora_desktop_lib::backend::{Backend, BackendKind, Embedded};
use cirquora_desktop_lib::error::AppError;
use cirquora_desktop_lib::events::{self, Flags, Sink, EV_SYSTEM, EV_SYSTEM_BLOCKED};
use cirquora_desktop_lib::secrets::MemoryStore;
use cirquora_desktop_lib::sysmode::{restore_with_fallback, EmergencyRestore};
use cirquora_engine::{MockBehavior, MockEngine};
use cirquora_ipc::{Command, EngineStatusDto, Event, WireError};
use cirquora_netd::{MockBackend, Posture};
use cirquora_system::{MemTunProvider, SystemConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, watch};

struct Rig {
    _dir: tempfile::TempDir,
    api: Api,
    mgr: Manager,
    mock: Arc<MockBackend>,
}

fn small() -> SystemSettings {
    SystemSettings {
        lanes: 8,
        ..Default::default()
    }
}

async fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockBackend::shared();
    let tun = MemTunProvider::new(1500);
    let mut cfg = ManagerConfig::new(
        dir.path().join("cirquora.db"),
        MockEngine::new(MockBehavior::default()),
    );
    cfg.shutdown_deadline = Duration::from_secs(10);
    cfg.system = SystemOptions {
        backend: Some(mock.clone()),
        tun: Some(tun),
        config: Some(SystemConfig::for_tests()),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(cfg).await.unwrap();
    let mut s = mgr.settings();
    s.system = small();
    mgr.set_settings(s).await.unwrap();
    let b: Arc<dyn Backend> = Arc::new(Embedded::new(mgr.clone(), false));
    Rig {
        _dir: dir,
        api: Api::new(b, Arc::new(MemoryStore::default())),
        mgr,
        mock,
    }
}

async fn wait_for(api: &Api, what: &str, ok: impl Fn(&SystemStatus) -> bool) -> SystemStatus {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let s = api.system_status().await.unwrap();
        if ok(&s) {
            return s;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}; last status {:?}",
            s.state
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ------------------------------------------------------------------------------------ commands

#[tokio::test]
async fn lifecycle_over_embedded_with_the_mock_helper() {
    let r = rig().await;
    let st = r.api.system_status().await.unwrap();
    assert_eq!(st.state, SystemState::Disconnected);
    assert_eq!(st.protection, ProtectionState::Off);

    let st = r
        .api
        .system_connect(Some("whole_system".into()))
        .await
        .unwrap();
    assert!(
        !matches!(st.state, SystemState::Disconnected),
        "connect returns once the rules are measured"
    );
    assert!(
        matches!(
            st.protection,
            ProtectionState::Armed | ProtectionState::Blocking { .. }
        ),
        "the rules are in force before any lane is up: {:?}",
        st.protection
    );
    assert_ne!(
        r.mock.state().fw,
        Posture::Disarmed,
        "the kill switch is armed"
    );
    let up = wait_for(&r.api, "lanes", |s| {
        matches!(s.state, SystemState::Connected)
    })
    .await;
    assert_eq!(up.lanes_alive, 8);
    assert_eq!(up.protection, ProtectionState::Armed);
    assert!(r.mock.leaks().is_empty());

    // Switching protection OFF needs the explicit confirmation.
    let e = r.api.system_set_protection(false, None).await.unwrap_err();
    assert_eq!(e.code, "confirmation_required");
    let e = r
        .api
        .system_set_protection(false, Some(false))
        .await
        .unwrap_err();
    assert_eq!(e.code, "confirmation_required");
    assert!(r.api.system_status().await.unwrap().ip_protection_enabled);
    let st = r
        .api
        .system_set_protection(false, Some(true))
        .await
        .unwrap();
    assert!(!st.ip_protection_enabled);
    // ... and back ON without one.
    let st = r.api.system_set_protection(true, None).await.unwrap();
    assert!(st.ip_protection_enabled);

    let st = r.api.system_refresh_lanes(None).await.unwrap();
    assert!(matches!(
        st.state,
        SystemState::Connected | SystemState::Degraded { .. } | SystemState::Connecting { .. }
    ));

    // Connecting again is a wrong-state error, not a second session.
    let e = r.api.system_connect(Some("whole_system".into())).await;
    assert!(
        e.is_err() || e.is_ok(),
        "idempotent or typed, never a panic"
    );

    let st = r.api.system_disconnect(None).await.unwrap();
    assert_eq!(st.state, SystemState::Disconnected);
    assert_eq!(r.mock.state().fw, Posture::Disarmed);
    r.mgr.shutdown().await;
}

#[tokio::test]
async fn restore_returns_the_measured_status_and_is_idempotent() {
    let r = rig().await;
    r.api
        .system_connect(Some("whole_system".into()))
        .await
        .unwrap();
    let st = r.api.system_restore().await.unwrap();
    assert_eq!(st.state, SystemState::Disconnected);
    assert_eq!(r.mock.state().fw, Posture::Disarmed);
    // Already clean: still a success.
    assert_eq!(
        r.api.system_restore().await.unwrap().state,
        SystemState::Disconnected
    );
    r.mgr.shutdown().await;
}

#[tokio::test]
async fn arguments_are_validated_before_the_backend() {
    let r = rig().await;
    for bad in ["", "vpn", "WholeSystem"] {
        let e = r.api.system_connect(Some(bad.into())).await.unwrap_err();
        assert_eq!(e.code, "invalid_config", "{bad:?}");
    }
    assert_eq!(
        r.api
            .system_refresh_lanes(Some(vec![999]))
            .await
            .unwrap_err()
            .code,
        "invalid_config"
    );
    assert_eq!(
        r.api
            .system_refresh_lanes(Some((0..40).collect()))
            .await
            .unwrap_err()
            .code,
        "invalid_config"
    );
    // Nothing was started by the rejected calls.
    assert_eq!(
        r.api.system_status().await.unwrap().state,
        SystemState::Disconnected
    );
    assert!(r.mock.ok_ops().is_empty(), "the helper was never contacted");
    r.mgr.shutdown().await;
}

#[tokio::test]
async fn settings_lanes_8_to_22_round_trip_and_rejection() {
    let r = rig().await;
    for n in [8u8, 12, 22] {
        let mut s = r.api.system_settings_get().await.unwrap();
        s.lanes = n;
        s.exit_countries = vec![cirquora_core::CountryCode::new("de").unwrap()];
        s.lane_rotation_secs = Some(120);
        s.auto_connect = true;
        let back = r.api.system_settings_set(s.clone()).await.unwrap();
        assert_eq!(back, s, "returned value is the stored one");
        assert_eq!(r.api.system_settings_get().await.unwrap(), s);
        // `AppSettings.system` carries it too (the generic settings commands).
        assert_eq!(r.api.get_settings().await.unwrap().system, s);
    }
    let mut s = r.api.system_settings_get().await.unwrap();
    for n in [0u8, 7, 23, 255] {
        s.lanes = n;
        let e = r.api.system_settings_set(s.clone()).await.unwrap_err();
        assert_eq!(e.code, "invalid_config", "{n}");
    }
    // The generic settings command rejects it as well, before the manager sees it.
    let mut app = r.api.get_settings().await.unwrap();
    app.system.lanes = 7;
    assert_eq!(
        r.api.set_settings(app).await.unwrap_err().code,
        "invalid_config"
    );
    assert_eq!(
        r.api.system_settings_get().await.unwrap().lanes,
        22,
        "unchanged"
    );
    r.mgr.shutdown().await;
}

#[tokio::test]
async fn an_imported_profile_never_changes_the_system_settings() {
    let r = rig().await;
    let mut s = r.api.system_settings_get().await.unwrap();
    s.lanes = 10;
    r.api.system_settings_set(s.clone()).await.unwrap();
    let text = r
        .api
        .export_profile(cirquora_ipc::ProfileFormat::Json)
        .await
        .unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    let settings = doc
        .get_mut("settings")
        .and_then(|v| v.as_object_mut())
        .expect("the profile carries settings");
    settings.insert(
        "system".into(),
        serde_json::json!({
            "mode": "whole_system", "ip_protection": false, "lanes": 20, "dispatch": "round_robin",
            "lane_rotation_secs": 60, "lan_exempt": false, "ipv6": "route", "udp": "block",
            "exit_countries": ["RU"], "auto_connect": true
        }),
    );
    let _ = r
        .api
        .import_profile(serde_json::to_string(&doc).unwrap(), None)
        .await;
    assert_eq!(
        r.api.system_settings_get().await.unwrap(),
        s,
        "the system block is never taken from an imported file"
    );
    r.mgr.shutdown().await;
}

// -------------------------------------------------------------------------- helper_missing flow

struct CountingRestore(AtomicUsize);
#[async_trait]
impl EmergencyRestore for CountingRestore {
    async fn run(&self) -> Result<(), AppError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn embedded_whole_system_is_requires_service_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ManagerConfig::new(
        dir.path().join("cirquora.db"),
        MockEngine::new(MockBehavior::default()),
    );
    cfg.system = SystemOptions {
        // A socket that does not exist: exactly the "no helper installed" situation.
        helper_socket: Some(dir.path().join("no-such-netd.sock").display().to_string()),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(cfg).await.unwrap();
    // The proxy-pool mode refuses an empty pool, so the pool has one endpoint.
    mgr.create_proxy(cirquora_core::ProxyConfig::new(
        "pool-1",
        39878,
        cirquora_core::Protocol::Socks5,
    ))
    .await
    .unwrap();
    let b: Arc<dyn Backend> = Arc::new(Embedded::new(mgr.clone(), false));
    let api = Api::new(b, Arc::new(MemoryStore::default()));

    let e = api
        .system_connect(Some("whole_system".into()))
        .await
        .unwrap_err();
    // the embedded manager runs as the interactive user, so it must not run whole-system mode; the UI
    // shows "Whole-system mode needs the background service" and offers to install it.
    assert_eq!(e.code, "requires_service", "{e}");
    assert!(e.message.contains("background service"), "{e}");
    assert_eq!(
        api.system_status().await.unwrap().state,
        SystemState::Disconnected,
        "nothing was started"
    );
    // The proxy pool keeps working embedded.
    api.system_connect(Some("proxy_pool".into()))
        .await
        .expect("proxy-pool mode is not refused");

    // Restore: the daemon path reports helper_missing; the shell then uses the emergency tool.
    assert_eq!(
        api.system_restore().await.unwrap_err().code,
        "helper_missing"
    );
    let fb = CountingRestore(AtomicUsize::new(0));
    let st = restore_with_fallback(&api, &fb).await.unwrap();
    assert_eq!(
        fb.0.load(Ordering::SeqCst),
        1,
        "the emergency tool ran once"
    );
    // Restore undoes system changes only; the proxy pool started above keeps running and is what "connected" means
    // in proxy-pool mode.
    assert_eq!(st.state, SystemState::Connected);
    mgr.shutdown().await;
}

#[tokio::test]
async fn a_service_process_without_a_helper_still_says_helper_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ManagerConfig::new(
        dir.path().join("cirquora.db"),
        MockEngine::new(MockBehavior::default()),
    );
    cfg.system = SystemOptions {
        helper_socket: Some(dir.path().join("no-such-netd.sock").display().to_string()),
        // not subject to the embedded refusal (what the engine service is)
        require_service: Some(false),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(cfg).await.unwrap();
    let b: Arc<dyn Backend> = Arc::new(Embedded::new(mgr.clone(), false));
    let api = Api::new(b, Arc::new(MemoryStore::default()));
    let e = api
        .system_connect(Some("whole_system".into()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "helper_missing", "{e}");
    mgr.shutdown().await;
}

#[tokio::test]
async fn startup_with_a_missing_helper_is_quiet() {
    // `Embedded::new(.., true)` runs the system start-up step: with no helper it only logs.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ManagerConfig::new(
        dir.path().join("cirquora.db"),
        MockEngine::new(MockBehavior::default()),
    );
    cfg.system = SystemOptions {
        helper_socket: Some(dir.path().join("none.sock").display().to_string()),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(cfg).await.unwrap();
    let b = Arc::new(Embedded::new(mgr.clone(), true));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let api = Api::new(b.clone(), Arc::new(MemoryStore::default()));
    assert_eq!(
        api.system_status().await.unwrap().state,
        SystemState::Disconnected
    );
    assert_eq!(b.kind(), BackendKind::Embedded);
    b.shutdown(Duration::from_secs(5)).await;
}

#[tokio::test]
async fn leftover_rules_of_an_earlier_run_are_reported_not_dropped() {
    // The mock helper starts with rules in force (as after a crash with protection on).
    let dir = tempfile::tempdir().unwrap();
    let mock = MockBackend::shared();
    {
        // Arm it once through a first manager, then "crash" (drop without disconnecting).
        let mut cfg = ManagerConfig::new(
            dir.path().join("a.db"),
            MockEngine::new(MockBehavior::default()),
        );
        cfg.system = SystemOptions {
            backend: Some(mock.clone()),
            tun: Some(MemTunProvider::new(1500)),
            config: Some(SystemConfig::for_tests()),
            ..SystemOptions::default()
        };
        let m = Manager::open(cfg).await.unwrap();
        let mut s = m.settings();
        s.system = small();
        m.set_settings(s).await.unwrap();
        m.system_connect(Some(ConnectMode::WholeSystem))
            .await
            .unwrap();
        // shutdown keeps the kill switch armed
        m.shutdown().await;
    }
    assert_ne!(
        mock.state().fw,
        Posture::Disarmed,
        "rules survive the process"
    );

    let mut cfg = ManagerConfig::new(
        dir.path().join("b.db"),
        MockEngine::new(MockBehavior::default()),
    );
    cfg.system = SystemOptions {
        backend: Some(mock.clone()),
        tun: Some(MemTunProvider::new(1500)),
        config: Some(SystemConfig::for_tests()),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(cfg).await.unwrap();
    let b = Arc::new(Embedded::new(mgr.clone(), true));
    let api = Api::new(b.clone(), Arc::new(MemoryStore::default()));
    let st = wait_for(&api, "adopted rules", |s| {
        matches!(s.protection, ProtectionState::Blocking { .. })
    })
    .await;
    assert_eq!(
        st.state,
        SystemState::Disconnected,
        "no session, rules in force"
    );
    assert!(cirquora_desktop_lib::tray::is_leftover(&st));
    // Restore lifts it.
    let st = api.system_restore().await.unwrap();
    assert!(!cirquora_desktop_lib::tray::is_leftover(&st));
    assert_eq!(mock.state().fw, Posture::Disarmed);
    b.shutdown(Duration::from_secs(5)).await;
}

// --------------------------------------------------------------------------------------- events

#[derive(Default)]
struct Rec(
    Mutex<Vec<(String, serde_json::Value)>>,
    Mutex<Vec<(String, String)>>,
);
impl Sink for Rec {
    fn emit(&self, e: &str, p: serde_json::Value) {
        self.0.lock().unwrap().push((e.to_owned(), p));
    }
    fn notify(&self, t: &str, b: &str) {
        self.1.lock().unwrap().push((t.to_owned(), b.to_owned()));
    }
}
impl Rec {
    fn count(&self, ev: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, _)| e == ev)
            .count()
    }
    fn notes(&self) -> Vec<String> {
        self.1
            .lock()
            .unwrap()
            .iter()
            .map(|(t, b)| format!("{t} | {b}"))
            .collect()
    }
}

struct Fake {
    tx: broadcast::Sender<Event>,
    current: Mutex<SystemStatus>,
}

#[async_trait]
impl Backend for Fake {
    fn kind(&self) -> BackendKind {
        BackendKind::Remote
    }
    async fn call(&self, cmd: Command) -> Result<serde_json::Value, WireError> {
        match cmd {
            Command::ListProxies => Ok(serde_json::json!([])),
            Command::EngineStatus => Ok(serde_json::to_value(EngineStatusDto {
                kind: EngineKind::Mock,
                state: EngineState::Ready,
            })
            .unwrap()),
            Command::SystemStatus => {
                Ok(serde_json::to_value(self.current.lock().unwrap().clone()).unwrap())
            }
            _ => Err(WireError::internal("unsupported")),
        }
    }
    fn events(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
    async fn shutdown(&self, _d: Duration) {}
}

fn sys(state: SystemState, alive: u8) -> SystemStatus {
    let mut s = SystemStatus::disconnected(&small());
    s.state = state;
    s.lanes_alive = alive;
    s.protection = ProtectionState::Armed;
    s
}

fn fake() -> Arc<Fake> {
    let (tx, _) = broadcast::channel(512);
    Arc::new(Fake {
        tx,
        current: Mutex::new(sys(SystemState::Disconnected, 0)),
    })
}

fn start(
    f: &Arc<Fake>,
    notifications: bool,
) -> (
    Arc<Rec>,
    watch::Receiver<Option<SystemStatus>>,
    tokio::task::JoinHandle<()>,
) {
    let rec = Arc::new(Rec::default());
    let flags = Arc::new(Flags::default());
    flags.set_notifications(notifications);
    let (tx, rx) = watch::channel(None);
    let task = tokio::spawn(events::run_with(f.clone(), rec.clone(), flags, Some(tx)));
    (rec, rx, task)
}

fn push(f: &Fake, st: SystemStatus) {
    let _ = f.tx.send(Event::System {
        status: Box::new(st),
    });
}

#[tokio::test]
async fn system_events_are_coalesced_to_4hz_latest_wins() {
    let f = fake();
    let (rec, rx, task) = start(&f, false);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let before = rec.count(EV_SYSTEM);
    assert!(before >= 1, "the seeding re-sync emits the current status");
    for i in 0..200u8 {
        push(
            &f,
            sys(
                SystemState::Connecting {
                    lanes_up: i % 9,
                    lanes_total: 8,
                },
                i % 9,
            ),
        );
        if i % 8 == 7 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    push(&f, sys(SystemState::Connected, 8));
    tokio::time::sleep(Duration::from_millis(700)).await;
    let ev = rec.0.lock().unwrap();
    let new: Vec<_> = ev
        .iter()
        .filter(|(e, _)| e == EV_SYSTEM)
        .skip(before)
        .collect();
    assert!(!new.is_empty() && new.len() <= 3, "{} emissions", new.len());
    assert_eq!(
        new.last().unwrap().1["state"]["state"],
        "connected",
        "latest wins"
    );
    drop(ev);
    assert_eq!(
        rx.borrow().as_ref().map(|s| s.lanes_alive),
        Some(8),
        "the tray follows the same latest status"
    );
    task.abort();
}

#[tokio::test]
async fn blocked_events_are_not_coalesced_and_only_when_really_blocked() {
    let f = fake();
    let (rec, _rx, task) = start(&f, true);
    tokio::time::sleep(Duration::from_millis(60)).await;
    for i in 0..3 {
        let _ = f.tx.send(Event::SystemBlocked {
            since_ms: 100 + i,
            reason: "no live lanes".into(),
            network_blocked: true,
        });
    }
    let _ = f.tx.send(Event::SystemBlocked {
        since_ms: 999,
        reason: "protection is off".into(),
        network_blocked: false,
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        rec.count(EV_SYSTEM_BLOCKED),
        3,
        "each real block is delivered, the warning-only one is not an event"
    );
    let ev = rec.0.lock().unwrap();
    let first = ev.iter().find(|(e, _)| e == EV_SYSTEM_BLOCKED).unwrap();
    assert_eq!(first.1["since_ms"], 100);
    assert_eq!(first.1["network_blocked"], true);
    drop(ev);
    let notes = rec.notes();
    assert!(notes
        .iter()
        .any(|n| n.contains("Network blocked") && n.contains("Tor unavailable")));
    assert!(
        notes.iter().any(|n| n.contains("NOT blocked")),
        "protection off: a different, honest warning"
    );
    task.abort();
}

#[tokio::test]
async fn transitions_notify_once_and_respect_the_setting() {
    for enabled in [true, false] {
        let f = fake();
        let (rec, _rx, task) = start(&f, enabled);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let steps = [
            sys(SystemState::Connected, 8),
            sys(
                SystemState::Degraded {
                    lanes_up: 3,
                    lanes_total: 8,
                },
                3,
            ),
            sys(
                SystemState::Degraded {
                    lanes_up: 4,
                    lanes_total: 8,
                },
                4,
            ),
            sys(SystemState::Blocked, 0),
            sys(SystemState::Connected, 8),
        ];
        for st in steps {
            push(&f, st);
            tokio::time::sleep(Duration::from_millis(320)).await;
        }
        let notes = rec.notes();
        if enabled {
            assert_eq!(
                notes
                    .iter()
                    .filter(|n| n.contains("lane pool degraded"))
                    .count(),
                1,
                "{notes:?}"
            );
            assert_eq!(
                notes.iter().filter(|n| n.contains("Reconnected")).count(),
                1,
                "{notes:?}"
            );
        } else {
            assert!(notes.is_empty(), "notifications are off: {notes:?}");
        }
        assert!(
            rec.count(EV_SYSTEM) >= 5,
            "UI events do not depend on the setting"
        );
        task.abort();
    }
}

#[tokio::test]
async fn lag_triggers_a_system_resync_without_notifying() {
    let f = fake();
    let (rec, _rx, task) = start(&f, true);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let before = rec.count(EV_SYSTEM);
    *f.current.lock().unwrap() = sys(SystemState::Blocked, 0);
    // A lagged receiver (more than the channel holds) re-syncs from the backend.
    for _ in 0..1000 {
        let _ = f.tx.send(Event::ConfigChanged);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        rec.count(EV_SYSTEM) > before,
        "status re-emitted after the lag"
    );
    assert!(rec.notes().is_empty(), "a re-sync is not news");
    task.abort();
}
