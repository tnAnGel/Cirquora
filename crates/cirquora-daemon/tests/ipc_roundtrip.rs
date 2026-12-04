mod common;
use cirquora_core::*;
use cirquora_daemon::IpcHandler;
use cirquora_ipc::*;
use common::*;
use std::sync::Arc;
use std::time::Duration;
#[cfg(unix)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Fx {
    env: Env,
    server: IpcServer,
    ep: Endpoint,
}

async fn fx(cfg: ServerConfig) -> Fx {
    let env = env().await;
    #[cfg(unix)]
    let ep = Endpoint::from_path(env.dir.path().join("run").join("d.sock"));
    #[cfg(windows)]
    let ep = Endpoint::from_path(format!(
        r"\\.\pipe\cirquora-test-{}",
        env.dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace('.', "_")
    ));
    let server = IpcServer::bind(ep.clone(), Arc::new(IpcHandler::new(env.mgr.clone())), cfg)
        .await
        .unwrap();
    Fx { env, server, ep }
}

#[tokio::test]
async fn full_command_surface_roundtrip() {
    let f = fx(ServerConfig::default()).await;
    let c = IpcClient::connect(&f.ep).await.unwrap();
    assert_eq!(c.ping().await.unwrap().protocol_version, PROTOCOL_VERSION);
    let v: VersionInfo = c.call(Command::Version).await.unwrap();
    assert_eq!(v.engine_kind, EngineKind::Mock);
    let st: EngineStatusDto = c.call(Command::EngineStatus).await.unwrap();
    assert_eq!(st.state, EngineState::Stopped);

    let port: SuggestPortResult = c
        .call(Command::SuggestPort {
            preferred: Some(fresh_port().await),
        })
        .await
        .unwrap();
    let cfg = ProxyConfig::new("viaipc", port.port, Protocol::Socks5);
    let created: ProxyView = c
        .call(Command::CreateProxy {
            config: cfg.clone(),
        })
        .await
        .unwrap();
    assert_eq!(created.status.state, HealthState::Stopped);
    let started: ProxyView = c
        .call(Command::StartProxy {
            id: cfg.id.clone(),
            wait: true,
        })
        .await
        .unwrap();
    assert!(started.status.state.is_serving());
    let st: EngineStatusDto = c.call(Command::EngineStatus).await.unwrap();
    assert_eq!(st.state, EngineState::Ready);
    let list: Vec<ProxyView> = c.call(Command::ListProxies).await.unwrap();
    assert_eq!(list.len(), 1);
    let ov: OverviewDto = c.call(Command::Overview).await.unwrap();
    assert_eq!(ov.serving, 1);
    // new identity over IPC
    let before = c
        .call::<ProxyView>(Command::GetProxy { id: cfg.id.clone() })
        .await
        .unwrap();
    let rot: Vec<RotateResultDto> = c
        .call(Command::RotateIp {
            ids: vec![cfg.id.clone()],
            wait: true,
        })
        .await
        .unwrap();
    assert!(rot[0].ok, "{rot:?}");
    assert_ne!(rot[0].new_ip, before.status.exit.and_then(|e| e.ip));
    let all: Vec<RotateResultDto> = c.call(Command::RotateIpAll { wait: true }).await.unwrap();
    assert_eq!(all.len(), 1);
    let e = c
        .request(Command::RotateIp {
            ids: vec![ProxyId::from("missing")],
            wait: true,
        })
        .await
        .unwrap_err();
    assert!(format!("{e:?}").contains("not_found"));
    let one: ProxyView = c
        .call(Command::GetProxy { id: cfg.id.clone() })
        .await
        .unwrap();
    assert_eq!(one.config.name, "viaipc");

    let g = GroupConfig {
        id: GroupId::new(),
        name: "g".into(),
        defaults: Overridable::default(),
    };
    let _: GroupConfig = c
        .call(Command::UpsertGroup { group: g.clone() })
        .await
        .unwrap();
    let gs: Vec<GroupConfig> = c.call(Command::ListGroups).await.unwrap();
    assert_eq!(gs.len(), 1);
    let gp = GeoProfile {
        id: ProfileId::new(),
        name: "de".into(),
        policy: GeoPolicy {
            allow: vec![CountryCode::new("DE").unwrap()],
            exclude: vec![],
            strict: true,
        },
    };
    let _: GeoProfile = c
        .call(Command::UpsertGeoProfile {
            profile: gp.clone(),
        })
        .await
        .unwrap();
    let gps: Vec<GeoProfile> = c.call(Command::ListGeoProfiles).await.unwrap();
    assert_eq!(gps, vec![gp.clone()]);
    c.request(Command::DeleteGeoProfile { id: gp.id })
        .await
        .unwrap();
    let cs: Vec<CountryDto> = c.call(Command::ListCountries).await.unwrap();
    assert!(!cs.is_empty());

    let mut s: AppSettings = c.call(Command::GetSettings).await.unwrap();
    s.language = "ru".into();
    let s2: AppSettings = c
        .call(Command::SetSettings {
            settings: s.clone(),
        })
        .await
        .unwrap();
    assert_eq!(s2.language, "ru");

    let acts: Vec<ActivityEvent> = c
        .call(Command::ActivityQuery(ActivityQueryParams {
            limit: Some(50),
            ..Default::default()
        }))
        .await
        .unwrap();
    assert!(!acts.is_empty());
    let diag = c.request(Command::ExportDiagnostics).await.unwrap();
    assert!(diag["text"].as_str().unwrap().contains("endpoints"));
    let exp: ExportResult = c
        .call(Command::ExportProfile {
            format: ProfileFormat::Toml,
        })
        .await
        .unwrap();
    let imp: ImportResult = c
        .call(Command::ImportProfile {
            text: exp.text.clone(),
            format: None,
            dry_run: true,
            replace: true,
        })
        .await
        .unwrap();
    assert!(!imp.applied);
    c.request(Command::EngineRefreshCircuits).await.unwrap();

    let r: ProxyView = c
        .call(Command::RestartProxy { id: cfg.id.clone() })
        .await
        .unwrap();
    assert!(r.status.state.is_serving());
    let stopped: ProxyView = c
        .call(Command::StopProxy {
            id: cfg.id.clone(),
            force: false,
        })
        .await
        .unwrap();
    assert_eq!(stopped.status.state, HealthState::Stopped);
    c.request(Command::EngineStop).await.unwrap();
    c.request(Command::EngineStart).await.unwrap();
    c.request(Command::DeleteProxy { id: cfg.id.clone() })
        .await
        .unwrap();
    let n: serde_json::Value = c.request(Command::DeleteGroup { id: g.id }).await.unwrap();
    assert_eq!(n["ungrouped"], 0);

    // error mapping
    assert_eq!(
        c.request(Command::GetProxy { id: "nope".into() })
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let bad = ProxyConfig::new("bad", 80, Protocol::Socks5);
    assert_eq!(
        c.request(Command::CreateProxy { config: bad })
            .await
            .unwrap_err()
            .code(),
        "invalid_config"
    );
    f.server.shutdown(Duration::from_secs(1)).await;
    f.env.mgr.shutdown().await;
}

#[tokio::test]
async fn event_stream_delivers_status_engine_activity() {
    let f = fx(ServerConfig::default()).await;
    let c = IpcClient::connect(&f.ep).await.unwrap();
    let mut rx = c.events();
    c.subscribe(vec![
        Topic::Status,
        Topic::Engine,
        Topic::Activity,
        Topic::Config,
    ])
    .await
    .unwrap();
    let p = new_proxy(&f.env.mgr, "ev").await;
    let created: ProxyView = c.call(Command::CreateProxy { config: p }).await.unwrap();
    let id = created.config.id.clone();
    let _: ProxyView = c
        .call(Command::StartProxy {
            id: id.clone(),
            wait: true,
        })
        .await
        .unwrap();

    let (mut got_serving, mut got_engine, mut got_activity, mut got_cfg) =
        (false, false, false, false);
    // Rate check on the average over the whole window: gaps measured at the receiver are
    // distorted by scheduling bursts under load (a late batch followed by an on-time one).
    let mut first_batch_at: Option<std::time::Instant> = None;
    let mut last_batch_at: Option<std::time::Instant> = None;
    let mut batches = 0u32;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline
        && !(got_serving && got_engine && got_activity && got_cfg)
    {
        let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await else {
            continue;
        };
        match ev {
            Event::StatusBatch { batch } => {
                let now = std::time::Instant::now();
                first_batch_at.get_or_insert(now);
                last_batch_at = Some(now);
                batches += 1;
                got_serving |= batch
                    .changed
                    .iter()
                    .any(|s| s.id == id && s.state.is_serving());
            }
            Event::Engine { state } => got_engine |= state == EngineState::Ready,
            Event::Activity { .. } => got_activity = true,
            Event::ConfigChanged => got_cfg = true,
            Event::Lagged { .. }
            | Event::GeoipStatus { .. }
            | Event::GeoipUpdated { .. }
            | Event::StatsUpdated
            | Event::System { .. }
            | Event::SystemBlocked { .. } => {}
        }
    }
    assert!(got_serving && got_engine && got_activity && got_cfg);
    if let (Some(a), Some(b)) = (first_batch_at, last_batch_at) {
        let span = (b - a).as_secs_f64();
        let intervals = f64::from(batches.saturating_sub(1));
        assert!(
            intervals <= span / 0.2 + 2.0,
            "status batches must be <= ~4 Hz: {batches} batches in {span:.2} s"
        );
    }
    f.server.shutdown(Duration::from_secs(1)).await;
    f.env.mgr.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn raw_protocol_abuse_against_real_daemon() {
    let f = fx(ServerConfig {
        max_frame_bytes: 4096,
        ..Default::default()
    })
    .await;
    // bad JSON then a valid request on the same connection
    let mut s = tokio::net::UnixStream::connect(f.ep.path()).await.unwrap();
    s.write_all(b"\x00\xff garbage\n{\"id\":3,\"method\":\"version\"}\n")
        .await
        .unwrap();
    let mut got = String::new();
    let mut buf = [0u8; 4096];
    while got.matches('\n').count() < 2 {
        let n = tokio::time::timeout(Duration::from_secs(2), s.read(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0);
        got.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(got.lines().next().unwrap().contains("bad_request"));
    assert!(got.lines().nth(1).unwrap().contains("\"id\":3"));
    // oversized: error + close
    let mut s = tokio::net::UnixStream::connect(f.ep.path()).await.unwrap();
    let mut big = vec![b'a'; 100_000];
    big.push(b'\n');
    let _ = s.write_all(&big).await;
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut out)).await;
    assert!(String::from_utf8_lossy(&out).contains("frame_too_large"));
    // daemon still healthy
    let c = IpcClient::connect(&f.ep).await.unwrap();
    c.ping().await.unwrap();
    f.server.shutdown(Duration::from_secs(1)).await;
    f.env.mgr.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn sec_daemon_socket_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let f = fx(ServerConfig::default()).await;
    let m = std::fs::metadata(f.ep.path()).unwrap();
    assert_eq!(m.permissions().mode() & 0o777, 0o600);
    let d = std::fs::metadata(f.ep.path().parent().unwrap()).unwrap();
    assert_eq!(d.permissions().mode() & 0o777, 0o700);
    f.server.shutdown(Duration::from_secs(1)).await;
    assert!(!f.ep.path().exists());
    f.env.mgr.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn slow_subscriber_does_not_block_the_daemon() {
    let f = fx(ServerConfig {
        outbound_queue: 8,
        write_timeout: Duration::from_millis(300),
        max_consecutive_event_drops: 30,
        ..Default::default()
    })
    .await;
    let mut slow = tokio::net::UnixStream::connect(f.ep.path()).await.unwrap();
    slow.write_all(b"{\"id\":1,\"method\":\"subscribe\",\"params\":{\"topics\":[\"activity\",\"status\",\"engine\",\"config\"]}}\n").await.unwrap();
    let c = IpcClient::connect(&f.ep).await.unwrap();
    // Generate lots of events while `slow` never reads.
    for i in 0..300 {
        let g = GroupConfig {
            id: GroupId::new(),
            name: format!("group-{i}-{}", "x".repeat(2000))
                .chars()
                .take(60)
                .collect(),
            defaults: Overridable::default(),
        };
        let _: GroupConfig = c.call(Command::UpsertGroup { group: g }).await.unwrap();
    }
    // Control plane still responsive and the daemon's memory is bounded by construction.
    let t = std::time::Instant::now();
    c.ping().await.unwrap();
    assert!(t.elapsed() < Duration::from_secs(1));
    f.server.shutdown(Duration::from_secs(1)).await;
    f.env.mgr.shutdown().await;
}
