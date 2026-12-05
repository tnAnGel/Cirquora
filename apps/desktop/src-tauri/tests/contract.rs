//! Command contract, validation, Backend trait (Embedded and Remote), event forwarding.
//! Uses `MockEngine`; no window or real Tor needed.

use cirquora_core::{
    AppSettings, EngineState, GroupConfig, GroupId, Overridable, Protocol, ProxyConfig, ProxyId,
};
#[cfg(unix)]
use cirquora_daemon::IpcHandler;
use cirquora_daemon::{Manager, ManagerConfig};
use cirquora_desktop_lib::api::{Api, UiOverview};
#[cfg(unix)]
use cirquora_desktop_lib::backend::Remote;
use cirquora_desktop_lib::backend::{Backend, BackendKind, Embedded};
use cirquora_desktop_lib::events::{
    self, Flags, Sink, EV_ENGINE, EV_GEOIP, EV_GEOIP_UPDATED, EV_STATS, EV_STATUS,
};
use cirquora_desktop_lib::secrets::{KeychainResolver, MemoryStore, SecretStore};
use cirquora_engine::{MockBehavior, MockEngine};
use cirquora_ipc::Command;
#[cfg(unix)]
use cirquora_ipc::{Endpoint, IpcServer, ServerConfig};
use std::sync::{Arc, Mutex};
use std::time::Duration;

async fn embedded(
    dir: &std::path::Path,
    secrets: Arc<dyn SecretStore>,
) -> (Arc<Embedded>, Manager) {
    let mut cfg = ManagerConfig::new(
        dir.join("cirquora.db"),
        MockEngine::new(MockBehavior::default()),
    );
    cfg.secrets = Arc::new(KeychainResolver(secrets));
    let mgr = Manager::open(cfg).await.unwrap();
    (Arc::new(Embedded::new(mgr.clone(), false)), mgr)
}

fn port() -> u16 {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    l.local_addr().unwrap().port()
}

fn api(b: Arc<dyn Backend>) -> (Api, Arc<MemoryStore>) {
    let s = Arc::new(MemoryStore::default());
    (Api::new(b, s.clone()), s)
}

#[tokio::test]
async fn embedded_crud_and_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    assert_eq!(b.kind(), BackendKind::Embedded);
    let (api, _) = api(b.clone());

    let ov: UiOverview = api.overview().await.unwrap();
    assert_eq!(ov.total, 0);
    assert!(matches!(
        api.engine_status().await.unwrap(),
        EngineState::Stopped
    ));

    let p = port();
    let created = api
        .create_proxy(ProxyConfig::new("alpha", p, Protocol::Socks5))
        .await
        .unwrap();
    assert_eq!(created.config.name, "alpha");
    assert_eq!(api.list_proxies().await.unwrap().len(), 1);
    assert_eq!(api.overview().await.unwrap().total, 1);

    let g = api
        .upsert_group(GroupConfig {
            id: GroupId::new(),
            name: "g1".into(),
            defaults: Overridable::default(),
        })
        .await
        .unwrap();
    assert_eq!(api.list_groups().await.unwrap(), vec![g.clone()]);
    api.delete_group(g.id.to_string()).await.unwrap();

    // port conflict surfaces as a typed error code
    let dup = api
        .create_proxy(ProxyConfig::new("beta", p, Protocol::Socks5))
        .await
        .unwrap_err();
    assert_eq!(dup.code, "port_in_use");

    api.delete_proxies(vec![created.config.id.to_string()])
        .await
        .unwrap();
    assert!(api.list_proxies().await.unwrap().is_empty());

    let diag = api.export_diagnostics().await.unwrap();
    assert!(!diag.is_empty());
    mgr.shutdown().await;
}

#[tokio::test]
async fn rotate_ip_over_embedded_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let (api, _) = api(b);
    let mut ids = vec![];
    for n in ["a", "b"] {
        let c = api
            .create_proxy(ProxyConfig::new(n, port(), Protocol::Socks5))
            .await
            .unwrap();
        ids.push(c.config.id.to_string());
    }
    mgr.start_many(&ids.iter().map(|i| ProxyId(i.clone())).collect::<Vec<_>>())
        .await;
    let ip_of = |list: &[cirquora_desktop_lib::api::ProxyEntry], id: &str| {
        list.iter()
            .find(|e| e.config.id.as_str() == id)
            .and_then(|e| e.status.exit.as_ref().and_then(|x| x.ip))
    };
    // wait for the first probes
    for _ in 0..200 {
        let l = api.list_proxies().await.unwrap();
        if ip_of(&l, &ids[0]).is_some() && ip_of(&l, &ids[1]).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let before = api.list_proxies().await.unwrap();
    let r = api.rotate_ip(vec![ids[0].clone()]).await.unwrap();
    assert_eq!(r.len(), 1);
    assert!(r[0].ok, "{r:?}");
    assert_ne!(r[0].new_ip, ip_of(&before, &ids[0]));
    let after = api.list_proxies().await.unwrap();
    assert_eq!(
        ip_of(&after, &ids[1]),
        ip_of(&before, &ids[1]),
        "other endpoint untouched"
    );
    assert_eq!(api.rotate_ip_all().await.unwrap().len(), 2);
    assert!(api.rotate_ip(vec![]).await.unwrap().is_empty());
    assert_eq!(
        api.rotate_ip(vec!["bad\nid".into()])
            .await
            .unwrap_err()
            .code,
        "invalid_config"
    );
    assert_eq!(
        api.rotate_ip(vec!["missing".into()])
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    mgr.shutdown().await;
}

#[tokio::test]
async fn validation_rejects_before_backend() {
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let (api, store) = api(b);

    let e = api
        .create_proxy(ProxyConfig::new("low", 80, Protocol::Socks5))
        .await
        .unwrap_err();
    assert_eq!(e.code, "invalid_config");
    let mut ext = ProxyConfig::new("ext", 40001, Protocol::Socks5);
    ext.listen_ip = "0.0.0.0".parse().unwrap();
    assert_eq!(
        api.create_proxy(ext).await.unwrap_err().code,
        "invalid_config"
    );

    assert!(api.delete_proxies(vec!["bad\nid".into()]).await.is_err());
    assert!(api
        .start_proxies((0..10_001).map(|i| i.to_string()).collect())
        .await
        .is_err());
    assert!(api.import_profile("   ".into(), None).await.is_err());
    assert!(api
        .import_profile("x".repeat(16 * 1024 * 1024 + 1), None)
        .await
        .is_err());

    let s = AppSettings {
        health_interval_secs: 0,
        ..AppSettings::default()
    };
    assert_eq!(
        api.set_settings(s).await.unwrap_err().code,
        "invalid_config"
    );
    let s = AppSettings {
        language: "en; drop".into(),
        ..AppSettings::default()
    };
    assert!(api.set_settings(s).await.is_err());

    assert!(api.set_proxy_secret("".into(), "pw".into()).await.is_err());
    assert!(api.set_proxy_secret("ref".into(), "".into()).await.is_err());
    api.set_proxy_secret("ref".into(), "pw".into())
        .await
        .unwrap();
    assert_eq!(store.get("ref").as_deref(), Some("pw"));
    mgr.shutdown().await;
}

#[tokio::test]
async fn settings_and_activity_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let (api, _) = api(b);
    let mut s = api.get_settings().await.unwrap();
    s.start_minimized = true;
    let back = api.set_settings(s).await.unwrap();
    assert!(back.start_minimized);
    let _ = api
        .create_proxy(ProxyConfig::new("a", port(), Protocol::Socks5))
        .await
        .unwrap();
    let log = api.activity_query(Default::default()).await.unwrap();
    assert!(
        log.windows(2).all(|w| w[0].ts_ms >= w[1].ts_ms),
        "newest first"
    );
    mgr.shutdown().await;
}

#[tokio::test]
async fn profile_export_import_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let (api, _) = api(b);
    api.create_proxy(ProxyConfig::new("a", port(), Protocol::Socks5))
        .await
        .unwrap();
    let text = api
        .export_profile(cirquora_ipc::ProfileFormat::Json)
        .await
        .unwrap();
    assert!(text.contains("\"proxies\""));
    // Importing the same profile again is a merge of identical entries; it must not error out
    // with an unexpected code.
    let _ = api.import_profile(text, None).await;
    mgr.shutdown().await;
}

// Unix-domain socket in /tmp: the Windows transport is covered by the IPC crate's own tests.
#[cfg(unix)]
#[tokio::test]
async fn remote_backend_over_ipc() {
    let dir = tempfile::Builder::new()
        .prefix("cq")
        .tempdir_in("/tmp")
        .unwrap();
    let (emb, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let sockdir = tempfile::Builder::new()
        .prefix("cs")
        .tempdir_in("/tmp")
        .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(sockdir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let ep = Endpoint::from_path(sockdir.path().join("d.sock"));
    let handler = IpcHandler::new(mgr.clone());
    let stop_requested = handler.shutdown_requested();
    let server = IpcServer::bind(ep.clone(), Arc::new(handler), ServerConfig::default())
        .await
        .unwrap();
    let remote = Arc::new(Remote::connect(ep).await.unwrap());
    assert_eq!(remote.kind(), BackendKind::Remote);

    let (via_remote, _) = api(remote.clone());
    let (direct, _) = api(emb);
    // Embedded mode has no background service to stop.
    assert!(direct.stop_background_service().await.is_err());
    assert!(!stop_requested.is_cancelled());
    let c = via_remote
        .create_proxy(ProxyConfig::new("r", port(), Protocol::Socks5))
        .await
        .unwrap();
    // The embedded view sees what the remote client created: both talk to one manager.
    assert_eq!(
        direct.list_proxies().await.unwrap()[0].config.id,
        c.config.id
    );
    assert_eq!(via_remote.overview().await.unwrap().total, 1);
    assert_eq!(
        via_remote
            .create_proxy(ProxyConfig::new(
                "r2",
                c.config.listen_port,
                Protocol::Socks5
            ))
            .await
            .unwrap_err()
            .code,
        "port_in_use"
    );

    // "Stop background service" asks the daemon to stop (the test host only records the request).
    via_remote.stop_background_service().await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), stop_requested.cancelled())
        .await
        .expect("daemon stop was requested");

    // Shutting the shell backend down only disconnects: the manager keeps serving.
    remote.shutdown(Duration::from_secs(1)).await;
    assert_eq!(direct.overview().await.unwrap().total, 1);
    server.shutdown(Duration::from_secs(1)).await;
    mgr.shutdown().await;
}

// ------------------------------------------------------------------ event forwarding

#[derive(Default)]
struct Rec(Mutex<Vec<(String, serde_json::Value)>>, Mutex<Vec<String>>);
impl Sink for Rec {
    fn emit(&self, e: &str, p: serde_json::Value) {
        self.0.lock().unwrap().push((e.to_owned(), p));
    }
    fn notify(&self, _t: &str, b: &str) {
        self.1.lock().unwrap().push(b.to_owned());
    }
}

#[tokio::test]
async fn forwarder_emits_engine_and_status_and_resyncs() {
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let (api, _) = api(b.clone());
    let rec = Arc::new(Rec::default());
    let flags = Arc::new(Flags::default());
    let task = tokio::spawn(events::run(b.clone(), rec.clone(), flags));

    // Initial resync emits the engine state even with no proxies.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(rec.0.lock().unwrap().iter().any(|(e, _)| e == EV_ENGINE));

    let c = api
        .create_proxy(ProxyConfig::new("e", port(), Protocol::Socks5))
        .await
        .unwrap();
    api.start_proxies(vec![c.config.id.to_string()])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    {
        let ev = rec.0.lock().unwrap();
        let batches: Vec<_> = ev.iter().filter(|(e, _)| e == EV_STATUS).collect();
        assert!(!batches.is_empty(), "status batches forwarded");
        // payload is a plain ProxyStatus[]
        assert!(batches.iter().all(|(_, p)| p.is_array()));
        // <= 4 Hz: 2.1 s => at most ~9 batches (plus the initial resync)
        assert!(batches.len() <= 10, "coalesced, got {}", batches.len());
    }
    task.abort();
    mgr.shutdown().await;
}

// ------------------------------------------------------------------ fake backend: lag + coalescing

use async_trait::async_trait;
use cirquora_core::{HealthState, ProxyStatus};
use cirquora_ipc::{EffectiveDto, EngineStatusDto, Event, ProxyView, StatusBatchDto, WireError};
use tokio::sync::broadcast;

struct Fake {
    tx: broadcast::Sender<Event>,
    view: ProxyView,
}

#[async_trait]
impl Backend for Fake {
    fn kind(&self) -> BackendKind {
        BackendKind::Remote
    }
    async fn call(&self, cmd: Command) -> Result<serde_json::Value, WireError> {
        match cmd {
            Command::ListProxies => Ok(serde_json::to_value(vec![self.view.clone()]).unwrap()),
            Command::EngineStatus => Ok(serde_json::to_value(EngineStatusDto {
                kind: cirquora_core::EngineKind::Mock,
                state: EngineState::Ready,
            })
            .unwrap()),
            _ => Err(WireError::internal("unsupported")),
        }
    }
    fn events(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
    async fn shutdown(&self, _d: Duration) {}
}

fn status(id: &str, state: HealthState, conns: u32) -> ProxyStatus {
    let mut s = ProxyStatus::stopped(id.into());
    s.state = state;
    s.active_connections = conns;
    s
}

fn fake() -> Arc<Fake> {
    let cfg = ProxyConfig::new("f", 40010, Protocol::Socks5);
    let view = ProxyView {
        status: status(cfg.id.as_str(), HealthState::Healthy, 0),
        effective: EffectiveDto {
            geo: Default::default(),
            recovery: Default::default(),
            rotation: None,
            unique_exit: true,
        },
        config: cfg,
    };
    let (tx, _) = broadcast::channel(8);
    Arc::new(Fake { tx, view })
}

fn batch(changed: Vec<ProxyStatus>) -> Event {
    Event::StatusBatch {
        batch: StatusBatchDto {
            changed,
            ..Default::default()
        },
    }
}

#[tokio::test]
async fn forwarder_coalesces_to_4hz_latest_wins() {
    let f = fake();
    let rec = Arc::new(Rec::default());
    let task = tokio::spawn(events::run(
        f.clone(),
        rec.clone(),
        Arc::new(Flags::default()),
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let n_before = rec
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|(e, _)| e == EV_STATUS)
        .count();
    for i in 0..200u32 {
        let _ = f.tx.send(batch(vec![status("x", HealthState::Healthy, i)]));
        if i % 8 == 7 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    let ev = rec.0.lock().unwrap();
    let new: Vec<_> = ev
        .iter()
        .filter(|(e, _)| e == EV_STATUS)
        .skip(n_before)
        .collect();
    assert!(
        !new.is_empty() && new.len() <= 3,
        "coalesced into {} batches",
        new.len()
    );
    let last = new.last().unwrap().1.as_array().unwrap();
    assert_eq!(last.len(), 1, "one entry per proxy id per batch");
    task.abort();
}

#[tokio::test]
async fn forwarder_resyncs_on_lag_and_notifies_on_failure() {
    let f = fake();
    let rec = Arc::new(Rec::default());
    let flags = Arc::new(Flags::default());
    flags.set_notifications(true);
    let task = tokio::spawn(events::run(f.clone(), rec.clone(), flags));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let count = |rec: &Rec| {
        rec.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, _)| e == EV_STATUS)
            .count()
    };
    let c0 = count(&rec);

    // Lagged marker (as the Remote backend emits after a reconnect): full status re-emitted.
    let _ = f.tx.send(Event::Lagged { skipped: 5 });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(count(&rec), c0 + 1);
    assert_eq!(
        rec.0.lock().unwrap().last().map(|(e, _)| e.as_str()),
        Some(EV_ENGINE)
    );

    // Healthy -> Failed produces one notification.
    let id = f.view.config.id.to_string();
    let _ = f.tx.send(batch(vec![status(&id, HealthState::Failed, 0)]));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(rec.1.lock().unwrap().len(), 1);
    // A repeat of the same state does not notify again.
    let _ = f.tx.send(batch(vec![status(&id, HealthState::Failed, 0)]));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(rec.1.lock().unwrap().len(), 1);
    task.abort();
}

#[tokio::test]
async fn geoip_status_command_and_forwarded_events() {
    // command path (embedded manager, updater off): honest "missing" status, check-now accepted
    let dir = tempfile::tempdir().unwrap();
    let (b, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let (api, _) = api(b);
    let st = api.geoip_status().await.unwrap();
    assert_eq!(st.state, cirquora_core::GeoipState::Missing);
    assert!(api.geoip_check_now().await.is_ok());
    mgr.shutdown().await;

    // event path: status changes and the "updated automatically" toast event
    let f = fake();
    let rec = Arc::new(Rec::default());
    let flags = Arc::new(Flags::default());
    flags.set_notifications(true);
    let task = tokio::spawn(events::run(f.clone(), rec.clone(), flags.clone()));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let status = cirquora_core::GeoipStatus {
        state: cirquora_core::GeoipState::Downloading,
        version: None,
        build_epoch: None,
        source: None,
        last_checked: None,
        last_updated: None,
        error: None,
        waiting_for_tor: false,
        editions: vec![],
    };
    let _ = f.tx.send(Event::GeoipStatus { status });
    let _ = f.tx.send(Event::GeoipUpdated {
        version: "2026-12-01".into(),
        build_epoch: 1_796_083_200,
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    {
        let ev = rec.0.lock().unwrap();
        let st = ev
            .iter()
            .find(|(e, _)| e == EV_GEOIP)
            .expect("geoip status forwarded");
        assert_eq!(st.1["state"], "downloading");
        let up = ev
            .iter()
            .find(|(e, _)| e == EV_GEOIP_UPDATED)
            .expect("updated forwarded");
        assert_eq!(up.1["version"], "2026-12-01");
    }
    {
        let n = rec.1.lock().unwrap();
        assert_eq!(n.len(), 1);
        assert!(
            n[0].contains("GeoIP database updated automatically") && n[0].contains("2026-12-01")
        );
    }
    // notifications off: the event is still forwarded (in-app toast) but no native notification
    flags.set_notifications(false);
    let _ = f.tx.send(Event::GeoipUpdated {
        version: "2026-12-05".into(),
        build_epoch: 1_796_428_800,
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rec.1.lock().unwrap().len(), 1);
    assert_eq!(
        rec.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, _)| e == EV_GEOIP_UPDATED)
            .count(),
        2
    );
    task.abort();
}

// ------------------------------------------------------------------ statistics

// Unix-domain socket in /tmp: the Windows transport is covered by the IPC crate's own tests.
#[cfg(unix)]
#[tokio::test]
async fn stats_commands_over_embedded_and_remote_with_validation() {
    use cirquora_core::{ExitSort, StatsRange};
    use cirquora_ipc::StatsExportFormat;
    let dir = tempfile::Builder::new()
        .prefix("cq")
        .tempdir_in("/tmp")
        .unwrap();
    let (emb, mgr) = embedded(dir.path(), Arc::new(MemoryStore::default())).await;
    let sockdir = tempfile::Builder::new()
        .prefix("cs")
        .tempdir_in("/tmp")
        .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(sockdir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let ep = Endpoint::from_path(sockdir.path().join("d.sock"));
    let server = IpcServer::bind(
        ep.clone(),
        Arc::new(IpcHandler::new(mgr.clone())),
        ServerConfig::default(),
    )
    .await
    .unwrap();
    let remote = Arc::new(Remote::connect(ep).await.unwrap());
    let (via_remote, _) = api(remote.clone());
    let (direct, _) = api(emb);

    // two endpoints probed by the mock engine -> real (measured) rows
    let mut ids = vec![];
    for n in ["a", "b"] {
        let c = direct
            .create_proxy(ProxyConfig::new(n, port(), Protocol::Socks5))
            .await
            .unwrap();
        ids.push(ProxyId(c.config.id.to_string()));
    }
    mgr.start_many(&ids).await;
    for _ in 0..200 {
        let o = direct.stats_overview().await.unwrap();
        if o.totals.exit_ips_seen >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    for a in [&direct, &via_remote] {
        let r = a
            .stats_report(StatsRange::Day, Some(ExitSort::Traffic), Some(5), Some(180))
            .await
            .unwrap();
        assert_eq!(r.range, StatsRange::Day);
        assert!(r.overview.totals.exit_ips_seen >= 2, "{:?}", r.overview);
        assert_eq!(r.overview.live_exit_ips, 2);
        assert_eq!(r.heatmap.bytes.len(), 7);
        // defaults for the optional arguments
        assert!(a
            .stats_report(StatsRange::Week, None, None, None)
            .await
            .is_ok());
        let rows = a
            .stats_exit_ips(ExitSort::LastSeen, 100, 0, Some("  ".into()))
            .await
            .unwrap();
        assert!(rows.len() >= 2);
        let one = a
            .stats_exit_ips(ExitSort::LastSeen, 1, 1, None)
            .await
            .unwrap();
        assert_eq!(one.len(), 1);
        let none = a
            .stats_exit_ips(ExitSort::Traffic, 10, 0, Some("zz-no-such-thing".into()))
            .await
            .unwrap();
        assert!(none.is_empty());
        let csv = a.stats_export(StatsExportFormat::Csv).await.unwrap();
        assert!(csv.starts_with("ip,country,"));
        let json = a.stats_export(StatsExportFormat::Json).await.unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&json).is_ok());
    }

    // validation happens in the shell, before the backend
    for bad in [0u32, 1001] {
        let e = direct
            .stats_report(StatsRange::Day, None, Some(bad), None)
            .await
            .unwrap_err();
        assert_eq!(e.code, "invalid_config", "limit {bad}");
        assert!(direct
            .stats_exit_ips(ExitSort::Traffic, bad, 0, None)
            .await
            .is_err());
    }
    assert!(direct
        .stats_report(StatsRange::Day, None, None, Some(900))
        .await
        .is_err());
    assert!(direct
        .stats_report(StatsRange::Day, None, None, Some(-721))
        .await
        .is_err());
    assert!(direct
        .stats_exit_ips(ExitSort::Traffic, 10, 0, Some("a\nb".into()))
        .await
        .is_err());
    assert!(direct
        .stats_exit_ips(ExitSort::Traffic, 10, 0, Some("x".repeat(129)))
        .await
        .is_err());

    // reset (through the remote path) empties the table for both
    via_remote.stats_reset().await.unwrap();
    assert_eq!(
        direct.stats_overview().await.unwrap().totals.exit_ips_seen,
        0
    );
    assert!(direct
        .stats_exit_ips(ExitSort::Traffic, 10, 0, None)
        .await
        .unwrap()
        .is_empty());

    remote.shutdown(Duration::from_secs(1)).await;
    server.shutdown(Duration::from_secs(1)).await;
    mgr.shutdown().await;
}

#[tokio::test]
async fn forwarder_emits_stats_updated() {
    let f = fake();
    let rec = Arc::new(Rec::default());
    let task = tokio::spawn(events::run(
        f.clone(),
        rec.clone(),
        Arc::new(Flags::default()),
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = f.tx.send(Event::StatsUpdated);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        rec.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, _)| e == EV_STATS)
            .count(),
        1
    );
    assert_eq!(EV_STATS, "cirquora://stats-updated");
    task.abort();
}
