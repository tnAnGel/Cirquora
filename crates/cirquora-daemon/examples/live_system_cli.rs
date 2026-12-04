//! ONE gentle live run of whole-system mode through the daemon, IPC and the `cirquora` CLI on the public Tor network
//! (Arti): the helper is the netd MOCK backend (no firewall, route or DNS change on this machine), the TUN is an
//! in-memory pair, the "application" is an in-process TCP stack.
//!
//! ```text
//! cargo build -p cirquora-cli
//! CIRQUORA_CLI=$CARGO_TARGET_DIR/debug/cirquora cargo run -p cirquora-daemon --example live_system_cli
//! ```
//!
//! Prints the CLI's `system connect`, `status`, `lanes` output, fetches one page through the stack and lanes, prints
//! `status` again, disconnects and removes its temporary directory. Eight lanes, one request.
#![cfg(all(feature = "system", feature = "arti"))]

use cirquora_core::{EngineKind, GeoPolicy};
use cirquora_daemon::{make_engine, IpcHandler, Manager, ManagerConfig, SystemOptions};
use cirquora_engine::{IsolationKey, StreamOptions};
use cirquora_ipc::{Endpoint, IpcServer, ServerConfig};
use cirquora_netd::{MockBackend, ProcessIdentity};
use cirquora_system::{MemTunProvider, SystemConfig};
use cirquora_tunstack::testkit::ClientHost;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn cli(bin: &str, sock: &std::path::Path, args: &[&str]) {
    println!("\n$ cirquora system {}", args.join(" "));
    let o = Command::new(bin)
        .arg("--socket")
        .arg(sock)
        .arg("--no-color")
        .arg("system")
        .args(args)
        .output()
        .expect("run the cirquora CLI (set CIRQUORA_CLI)");
    print!("{}", String::from_utf8_lossy(&o.stdout));
    eprint!("{}", String::from_utf8_lossy(&o.stderr));
    println!("(exit {})", o.status.code().unwrap_or(-1));
}

#[tokio::main]
async fn main() {
    let bin = std::env::var("CIRQUORA_CLI").unwrap_or_else(|_| "target/debug/cirquora".into());
    let dir = std::env::temp_dir().join(format!("cirquora-live-sys-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let engine = make_engine(EngineKind::Arti, &dir).expect("arti engine");
    let mock = MockBackend::shared();
    let tun = MemTunProvider::new(1500);
    let mut cfg = ManagerConfig::new(dir.join("cirquora.db"), engine.clone());
    let mut sys = SystemConfig::new(ProcessIdentity {
        uid: Some(1000),
        ..Default::default()
    });
    sys.mtu = 1500;
    cfg.system = SystemOptions {
        backend: Some(mock.clone()),
        tun: Some(tun.clone()),
        config: Some(sys),
        ..SystemOptions::default()
    };
    let mgr = Manager::open(cfg).await.expect("manager");
    let sock = dir.join("run").join("d.sock");
    let server = IpcServer::bind(
        Endpoint::from_path(&sock),
        Arc::new(IpcHandler::new(mgr.clone())),
        ServerConfig::default(),
    )
    .await
    .expect("ipc");

    cli(&bin, &sock, &["status"]);
    cli(
        &bin,
        &sock,
        &["connect", "--mode", "whole-system", "--lanes", "8"],
    );
    cli(&bin, &sock, &["lanes"]);

    // One page through TUN -> stack -> lane -> Tor (name resolved at the exit, connection by name).
    let opts = StreamOptions {
        isolation: IsolationKey("live-system-cli".into()),
        geo: GeoPolicy::default(),
    };
    let ip = engine
        .resolve("example.com", &opts)
        .await
        .ok()
        .and_then(|v| v.into_iter().find(|i| i.is_ipv4()));
    match (ip, tun.next_peer(Duration::from_secs(5)).await) {
        (Some(ip), Some(peer)) => {
            mgr.system_controller()
                .expect("controller")
                .names()
                .record(ip, "example.com");
            let host = ClientHost::start(peer, 64 * 1024);
            let s = host
                .connect(std::net::SocketAddr::new(ip, 80))
                .await
                .expect("tcp through the stack");
            let (mut r, mut w) = tokio::io::split(s);
            w.write_all(b"GET / HTTP/1.0\r\nHost: example.com\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let mut head = vec![0u8; 64];
            let n = tokio::time::timeout(Duration::from_secs(60), r.read(&mut head))
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or(0);
            println!(
                "\nresponse head via TUN -> lane -> Tor: {:?}",
                String::from_utf8_lossy(&head[..n]).lines().next()
            );
        }
        _ => println!("\n(no page fetched: name resolution through Tor failed)"),
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    cli(&bin, &sock, &["status"]);
    cli(&bin, &sock, &["lanes"]);
    cli(&bin, &sock, &["disconnect"]);
    println!(
        "\nmock helper clean after disconnect: {}",
        mock.state().fw == cirquora_netd::Posture::Disarmed
    );
    server.shutdown(Duration::from_secs(1)).await;
    mgr.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
