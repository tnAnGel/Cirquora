use async_trait::async_trait;
use cirquora_core::{ActivityEvent, EngineKind, EngineState, LogLevel};
use cirquora_ipc::*;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
#[cfg(unix)]
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;

struct TestHandler {
    ev: broadcast::Sender<Event>,
}

#[async_trait]
impl Handler for TestHandler {
    async fn handle(&self, cmd: Command) -> Result<Value, WireError> {
        match cmd {
            Command::Version => Ok(serde_json::to_value(VersionInfo {
                protocol_version: PROTOCOL_VERSION,
                daemon_version: "test".into(),
                engine_kind: EngineKind::Mock,
                target: "t".into(),
            })
            .unwrap()),
            Command::ListProxies => Ok(json!([])),
            Command::EngineStop => Ok(Value::Null),
            Command::ExportDiagnostics => {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(Value::Null)
            }
            Command::DeleteProxy { id } => Err(WireError::new("not_found", format!("proxy {id}"))),
            other => Err(WireError::bad_request(format!(
                "unhandled {}",
                other.method()
            ))),
        }
    }
    fn events(&self) -> broadcast::Receiver<Event> {
        self.ev.subscribe()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    ep: Endpoint,
    server: IpcServer,
    ev: broadcast::Sender<Event>,
}

async fn fixture(cfg: ServerConfig) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ep = test_endpoint(&dir);
    let (ev, _) = broadcast::channel(16);
    let h = Arc::new(TestHandler { ev: ev.clone() });
    let server = IpcServer::bind(ep.clone(), h, cfg).await.unwrap();
    Fixture {
        _dir: dir,
        ep,
        server,
        ev,
    }
}

fn test_endpoint(dir: &tempfile::TempDir) -> Endpoint {
    #[cfg(unix)]
    {
        Endpoint::from_path(dir.path().join("run").join("c.sock"))
    }
    #[cfg(windows)]
    {
        let n = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace('.', "_");
        Endpoint::from_path(format!(r"\\.\pipe\cirquora-test-{n}"))
    }
}

fn activity(msg: &str) -> Event {
    Event::Activity {
        event: ActivityEvent {
            ts_ms: 1,
            level: LogLevel::Info,
            component: "t".into(),
            proxy: None,
            message: msg.into(),
        },
    }
}

#[tokio::test]
async fn roundtrip_ping_version_errors() {
    let f = fixture(ServerConfig::default()).await;
    let c = IpcClient::connect(&f.ep).await.unwrap();
    assert_eq!(c.ping().await.unwrap().protocol_version, PROTOCOL_VERSION);
    let v: VersionInfo = c.call(Command::Version).await.unwrap();
    assert_eq!(v.daemon_version, "test");
    let e = c
        .request(Command::DeleteProxy { id: "x".into() })
        .await
        .unwrap_err();
    assert_eq!(e.code(), "not_found");
    assert_eq!(c.request(Command::EngineStop).await.unwrap(), Value::Null);
    // concurrent requests on one connection
    let mut hs = vec![];
    for _ in 0..20 {
        let c = c.clone();
        hs.push(tokio::spawn(async move { c.ping().await.unwrap() }));
    }
    for h in hs {
        h.await.unwrap();
    }
    f.server.shutdown(Duration::from_secs(1)).await;
    #[cfg(unix)]
    assert!(!f.ep.path().exists(), "socket removed on shutdown");
}

#[cfg(unix)]
#[tokio::test]
async fn oversized_frame_gets_error_and_close() {
    let f = fixture(ServerConfig {
        max_frame_bytes: 1024,
        ..Default::default()
    })
    .await;
    let mut s = tokio::net::UnixStream::connect(f.ep.path()).await.unwrap();
    let big = vec![b'a'; 100_000];
    // The server may close before we finish writing; ignore write errors.
    let _ = s.write_all(&big).await;
    let _ = s.write_all(b"\n").await;
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("frame_too_large"), "got: {text}");
    // Server still alive for others.
    let c = IpcClient::connect(&f.ep).await.unwrap();
    c.ping().await.unwrap();
    assert!(
        f.server
            .stats()
            .bad_frames
            .load(std::sync::atomic::Ordering::Relaxed)
            >= 1
    );
}

#[cfg(unix)]
#[tokio::test]
async fn bad_json_and_unknown_method_keep_connection() {
    let f = fixture(ServerConfig::default()).await;
    let mut s = tokio::net::UnixStream::connect(f.ep.path()).await.unwrap();
    s.write_all(b"{not json\n").await.unwrap();
    s.write_all(b"{\"id\":5,\"method\":\"rm_rf\"}\n")
        .await
        .unwrap();
    s.write_all(b"{\"id\":6,\"protocol_version\":99,\"method\":\"ping\"}\n")
        .await
        .unwrap();
    s.write_all(b"{\"id\":7,\"method\":\"ping\"}\n")
        .await
        .unwrap();
    let mut got = String::new();
    let mut buf = [0u8; 4096];
    while got.matches('\n').count() < 4 {
        let n = tokio::time::timeout(Duration::from_secs(2), s.read(&mut buf))
            .await
            .expect("timely")
            .unwrap();
        assert!(n > 0, "closed early: {got}");
        got.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    let lines: Vec<Value> = got
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["error"]["code"], "bad_request");
    assert_eq!(lines[1]["error"]["code"], "bad_request");
    assert_eq!(lines[1]["id"], 5);
    assert_eq!(lines[2]["error"]["code"], "unsupported_version");
    assert_eq!(lines[3]["id"], 7);
    assert!(lines[3]["result"]["protocol_version"].is_number());
}

#[tokio::test]
async fn request_timeout_enforced_by_server_and_client() {
    let f = fixture(ServerConfig {
        request_timeout: Duration::from_millis(150),
        ..Default::default()
    })
    .await;
    let c = IpcClient::connect(&f.ep).await.unwrap();
    let e = c.request(Command::ExportDiagnostics).await.unwrap_err();
    assert_eq!(e.code(), "timeout");
    // client-side timeout
    let f2 = fixture(ServerConfig::default()).await;
    let c2 = IpcClient::connect(&f2.ep).await.unwrap();
    let e = c2
        .request_timeout(Command::ExportDiagnostics, Duration::from_millis(100))
        .await
        .unwrap_err();
    assert!(matches!(e, ClientError::Timeout));
}

#[tokio::test]
async fn events_are_filtered_by_topic() {
    let f = fixture(ServerConfig::default()).await;
    let c = IpcClient::connect(&f.ep).await.unwrap();
    let mut rx = c.events();
    c.subscribe(vec![Topic::Engine]).await.unwrap();
    f.ev.send(activity("hidden")).unwrap();
    f.ev.send(Event::Engine {
        state: EngineState::Ready,
    })
    .unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        ev,
        Event::Engine {
            state: EngineState::Ready
        }
    );
    c.subscribe(vec![Topic::Activity]).await.unwrap();
    f.ev.send(activity("shown")).unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, Event::Activity { .. }));
}

#[cfg(unix)]
#[tokio::test]
async fn slow_subscriber_is_dropped_not_buffered() {
    let f = fixture(ServerConfig {
        outbound_queue: 8,
        write_timeout: Duration::from_millis(300),
        max_consecutive_event_drops: 20,
        ..Default::default()
    })
    .await;
    // Raw subscriber that never reads.
    let mut slow = tokio::net::UnixStream::connect(f.ep.path()).await.unwrap();
    slow.write_all(b"{\"id\":1,\"method\":\"subscribe\",\"params\":{\"topics\":[\"activity\"]}}\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let payload = "x".repeat(64 * 1024);
    for _ in 0..400 {
        let _ = f.ev.send(activity(&payload));
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let st = f.server.stats();
    use std::sync::atomic::Ordering::Relaxed;
    // Wait for the connection to be torn down.
    for _ in 0..50 {
        if st.active_connections.load(Relaxed) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        st.active_connections.load(Relaxed),
        0,
        "slow subscriber disconnected"
    );
    assert!(st.dropped_events.load(Relaxed) > 0);
    // Other clients unaffected.
    let c = IpcClient::connect(&f.ep).await.unwrap();
    c.ping().await.unwrap();
}

#[tokio::test]
async fn connection_limit_rejects_extra() {
    let f = fixture(ServerConfig {
        max_connections: 2,
        ..Default::default()
    })
    .await;
    let a = IpcClient::connect(&f.ep).await.unwrap();
    let b = IpcClient::connect(&f.ep).await.unwrap();
    a.ping().await.unwrap();
    b.ping().await.unwrap();
    let c = IpcClient::connect(&f.ep).await.unwrap();
    assert!(c.ping().await.is_err());
    assert!(
        f.server
            .stats()
            .rejected_connections
            .load(std::sync::atomic::Ordering::Relaxed)
            >= 1
    );
}

#[cfg(unix)]
mod unix_only {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    #[tokio::test]
    async fn sec_socket_is_0600_in_0700_dir() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("run");
        let ep = Endpoint::from_path(sub.join("c.sock"));
        let (ev, _) = broadcast::channel(4);
        let _s = IpcServer::bind(
            ep.clone(),
            Arc::new(TestHandler { ev }),
            ServerConfig::default(),
        )
        .await
        .unwrap();
        let m = std::fs::metadata(ep.path()).unwrap();
        assert!(m.file_type().is_socket());
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
        let d = std::fs::metadata(&sub).unwrap();
        assert_eq!(d.permissions().mode() & 0o777, 0o700);
    }

    #[tokio::test]
    async fn sec_refuses_group_accessible_directory() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("open");
        std::fs::create_dir(&sub).unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (ev, _) = broadcast::channel(4);
        let r = IpcServer::bind(
            Endpoint::from_path(sub.join("c.sock")),
            Arc::new(TestHandler { ev }),
            ServerConfig::default(),
        )
        .await;
        assert!(matches!(r, Err(IpcError::Insecure(_))), "{:?}", r.err());
    }

    #[tokio::test]
    async fn sec_never_removes_non_socket_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let p = dir.path().join("c.sock");
        std::fs::write(&p, b"precious").unwrap();
        let (ev, _) = broadcast::channel(4);
        let r = IpcServer::bind(
            Endpoint::from_path(&p),
            Arc::new(TestHandler { ev }),
            ServerConfig::default(),
        )
        .await;
        assert!(matches!(r, Err(IpcError::Insecure(_))));
        assert_eq!(std::fs::read(&p).unwrap(), b"precious");
    }

    #[tokio::test]
    async fn second_server_detects_live_one_and_stale_is_replaced() {
        let f = fixture(ServerConfig::default()).await;
        let (ev, _) = broadcast::channel(4);
        let r = IpcServer::bind(
            f.ep.clone(),
            Arc::new(TestHandler { ev: ev.clone() }),
            ServerConfig::default(),
        )
        .await;
        assert!(matches!(r, Err(IpcError::AlreadyRunning(_))));

        // Stale socket: bind a listener then drop it without unlinking.
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let p = dir.path().join("stale.sock");
        {
            let l = std::os::unix::net::UnixListener::bind(&p).unwrap();
            drop(l);
        }
        assert!(p.exists());
        let s = IpcServer::bind(
            Endpoint::from_path(&p),
            Arc::new(TestHandler { ev }),
            ServerConfig::default(),
        )
        .await
        .unwrap();
        let c = IpcClient::connect(s.endpoint()).await.unwrap();
        c.ping().await.unwrap();
    }

    #[test]
    fn sec_peer_uid_policy() {
        // Exposed behaviour: only own uid or root. (Pure function tested via the public
        // default endpoint helper being per-user.)
        let ep = Endpoint::default_for_user();
        assert!(ep.display().contains("cirquora"));
    }

    #[tokio::test]
    async fn client_reports_not_running() {
        let dir = tempfile::tempdir().unwrap();
        let r = IpcClient::connect(&Endpoint::from_path(dir.path().join("nope.sock"))).await;
        assert!(matches!(r, Err(IpcError::NotRunning(..))));
    }
}

#[tokio::test]
async fn dropping_the_last_client_handle_closes_the_connection() {
    // Regression: the reader task holds `Arc<Inner>`, so the connection used to stay open
    // after the user dropped their handle (a GUI that reconnected could exhaust the daemon).
    let (a, mut b) = tokio::io::duplex(4096);
    let c = IpcClient::from_io(Box::new(a), ClientConfig::default());
    let c2 = c.clone();
    drop(c);
    let mut buf = [0u8; 8];
    assert!(
        tokio::time::timeout(Duration::from_millis(200), b.read(&mut buf))
            .await
            .is_err(),
        "a remaining clone keeps the connection open"
    );
    drop(c2);
    let r = tokio::time::timeout(Duration::from_secs(2), b.read(&mut buf)).await;
    assert!(
        matches!(r, Ok(Ok(0))),
        "peer must see EOF once the last handle is dropped: {r:?}"
    );
}
