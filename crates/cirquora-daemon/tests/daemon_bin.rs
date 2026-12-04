#![cfg(unix)]
use cirquora_core::*;
use cirquora_ipc::*;
use std::process::{Command as Proc, Stdio};
use std::time::{Duration, Instant};

fn spawn(dir: &std::path::Path, sock: &std::path::Path) -> std::process::Child {
    Proc::new(env!("CARGO_BIN_EXE_cirquora-daemon"))
        .args(["run", "--engine", "mock", "--data-dir"])
        .arg(dir.join("data"))
        .arg("--socket")
        .arg(sock)
        .env("RUST_LOG", "warn")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

async fn wait_ready(ep: &Endpoint) -> IpcClient {
    let t = Instant::now();
    loop {
        if let Ok(c) = IpcClient::connect(ep).await {
            if c.ping().await.is_ok() {
                return c;
            }
        }
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "daemon did not come up"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn daemon_binary_runs_serves_and_shuts_down_gracefully_on_sigterm() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("run").join("d.sock");
    let ep = Endpoint::from_path(&sock);
    let mut child = spawn(dir.path(), &sock);
    let c = wait_ready(&ep).await;
    let v: VersionInfo = c.call(Command::Version).await.unwrap();
    assert_eq!(v.engine_kind, EngineKind::Mock);

    // A second instance on the same socket refuses to start (single instance).
    let second = Proc::new(env!("CARGO_BIN_EXE_cirquora-daemon"))
        .args(["--engine", "mock", "--data-dir"])
        .arg(dir.path().join("data2"))
        .arg("--socket")
        .arg(&sock)
        .env("RUST_LOG", "warn")
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already running"));

    // Start an endpoint, then SIGTERM: port must be released and socket removed.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let cfg = ProxyConfig::new("d", port, Protocol::Socks5);
    let _: cirquora_ipc::ProxyView = c
        .call(Command::CreateProxy {
            config: cfg.clone(),
        })
        .await
        .unwrap();
    let _: cirquora_ipc::ProxyView = c
        .call(Command::StartProxy {
            id: cfg.id.clone(),
            wait: true,
        })
        .await
        .unwrap();
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());

    assert!(Proc::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .unwrap()
        .success());
    let t = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "daemon did not exit on SIGTERM"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(status.success(), "{status:?}");
    assert!(!sock.exists(), "socket removed");
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "port released"
    );

    // Restart restores config from storage.
    let mut child = spawn(dir.path(), &sock);
    let c = wait_ready(&ep).await;
    let list: Vec<cirquora_ipc::ProxyView> = c.call(Command::ListProxies).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].config.name, "d");
    let _ = Proc::new("kill")
        .arg("-INT")
        .arg(child.id().to_string())
        .status();
    let _ = child.wait();
}

#[tokio::test]
async fn auto_start_endpoint_is_recovered_on_boot() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("run").join("d.sock");
    let ep = Endpoint::from_path(&sock);
    let mut child = spawn(dir.path(), &sock);
    let c = wait_ready(&ep).await;
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let mut cfg = ProxyConfig::new("auto", port, Protocol::Socks5);
    cfg.auto_start = true;
    let _: cirquora_ipc::ProxyView = c
        .call(Command::CreateProxy {
            config: cfg.clone(),
        })
        .await
        .unwrap();
    // simulate a crash
    child.kill().unwrap();
    let _ = child.wait();
    let _ = std::fs::remove_file(&sock); // stale socket left behind by the crash

    let mut child = spawn(dir.path(), &sock);
    let c = wait_ready(&ep).await;
    let t = Instant::now();
    loop {
        let v: cirquora_ipc::ProxyView = c
            .call(Command::GetProxy { id: cfg.id.clone() })
            .await
            .unwrap();
        if v.status.state.is_serving() {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "auto_start endpoint not recovered: {:?}",
            v.status.state
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[tokio::test]
async fn shutdown_command_stops_the_daemon_binary() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("run").join("d.sock");
    let ep = Endpoint::from_path(&sock);
    let mut child = spawn(dir.path(), &sock);
    let c = wait_ready(&ep).await;
    let v: serde_json::Value = c.call(Command::Shutdown).await.unwrap();
    assert_eq!(v["stopping"], true);
    let t = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "daemon did not exit");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(status.success());
    assert!(!sock.exists());
}
