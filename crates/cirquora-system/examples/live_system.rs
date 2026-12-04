//! ONE gentle live run of the orchestrator on the public Tor network (Arti engine) WITHOUT any real TUN:
//! the helper is the netd MOCK backend (no firewall, route or DNS change), the TUN is an in-memory pair, and
//! the "application" is the tunstack test host.
//!
//! `cargo run -p cirquora-system --features live --example live_system -- [lanes=8]`
//!
//! Prints time to first lane / all lanes, then fetches `http://example.com/` through the userspace stack ->
//! flow handler (connected by NAME, resolved at the exit) -> lane -> Tor, then disconnects and removes its temp
//! directory. Killing lanes / blocking is NOT simulated here (see the tests).

use cirquora_core::{GeoPolicy, SystemSettings, SystemState};
use cirquora_engine::{IsolationKey, StreamOptions, TorEngine};
use cirquora_engine_arti::{ArtiConfig, ArtiEngine};
use cirquora_netd::{Engine, MockBackend};
use cirquora_system::{MemTunProvider, SystemConfig, SystemController};
use cirquora_tunstack::testkit::ClientHost;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::main]
async fn main() {
    let lanes: u8 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(8);
    let dir = std::env::temp_dir().join(format!("cirquora-live-system-{}", std::process::id()));
    let cfg = ArtiConfig::new(dir.join("state"), dir.join("cache"));
    let engine: Arc<dyn TorEngine> = Arc::new(ArtiEngine::new(cfg).expect("arti config"));
    let mock = MockBackend::shared();
    let netd = Arc::new(Engine::new(mock.clone()));
    let tun = MemTunProvider::new(1500);
    let mut sys = SystemConfig::for_tests();
    // Production-like timings for the controller, real lane tuning.
    sys.timing = cirquora_system::Timing::default();
    sys.lanes = cirquora_lanes::LaneTuning::default();
    let settings = SystemSettings {
        lanes,
        ..Default::default()
    };
    let ctl = SystemController::builder(netd, engine.clone(), tun.clone())
        .config(sys)
        .settings(settings)
        .build()
        .expect("controller");
    let t0 = Instant::now();
    ctl.connect().await.expect("connect (mock helper)");
    println!(
        "helper (mock) armed + prepared in {:.2}s; state {:?}",
        t0.elapsed().as_secs_f64(),
        ctl.status().state
    );
    let mut first = None;
    let deadline = Instant::now() + Duration::from_secs(240);
    loop {
        let s = ctl.status();
        if first.is_none() && s.lanes_alive >= 1 {
            first = Some(t0.elapsed());
        }
        if s.state == SystemState::Connected || Instant::now() > deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let s = ctl.status();
    println!(
        "state {:?}, protection {:?}, lanes {}/{}, first lane after {:?}s, total {:.1}s",
        s.state,
        s.protection,
        s.lanes_alive,
        s.lanes_total,
        first.map(|d| d.as_secs_f64()),
        t0.elapsed().as_secs_f64()
    );
    println!(
        "mock helper direct_permitted={} leaks={}",
        mock.direct_permitted(),
        mock.leaks().len()
    );
    // One request: resolve at the exit, record the name, connect to the IP through the stack.
    let opts = StreamOptions {
        isolation: IsolationKey("live-system-example".into()),
        geo: GeoPolicy::default(),
    };
    match engine.resolve("example.com", &opts).await {
        Ok(ips) => {
            let ip = ips
                .into_iter()
                .find(|i| i.is_ipv4())
                .expect("an IPv4 answer");
            ctl.names().record(ip, "example.com");
            let peer = tun.next_peer(Duration::from_secs(5)).await.expect("tun");
            let host = ClientHost::start(peer, 64 * 1024);
            let s = host
                .connect(std::net::SocketAddr::new(ip, 80))
                .await
                .expect("tcp");
            let (mut r, mut w) = tokio::io::split(s);
            w.write_all(b"GET / HTTP/1.0\r\nHost: example.com\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let mut head = vec![0u8; 64];
            let n = tokio::time::timeout(Duration::from_secs(60), r.read(&mut head))
                .await
                .expect("response timed out")
                .unwrap_or(0);
            println!(
                "response head via lanes: {:?}",
                String::from_utf8_lossy(&head[..n]).lines().next()
            );
            println!("flow stats {:?}", ctl.flow_stats());
        }
        Err(e) => println!("resolve failed: {e}"),
    }
    ctl.disconnect(false).await.expect("disconnect");
    println!(
        "disconnected; mock clean = {}",
        mock.state().fw == cirquora_netd::Posture::Disarmed
    );
    let _ = engine.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}
