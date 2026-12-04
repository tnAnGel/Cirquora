//! ONE gentle live run of the lane pool on the public Tor network (Arti engine).
//!
//! `cargo run -p cirquora-lanes --features live --example live_lanes -- [lanes=12] [hold_secs=45]`
//! Bootstraps Arti in a temp dir, brings `lanes` lanes up, prints time-to-all-alive, the
//! measured exit IPs/countries/latencies and duplicates, then shuts down and cleans up.
//! Nothing is killed or rotated. Touches no routes, firewall or DNS.

use cirquora_core::SystemSettings;
use cirquora_engine::TorEngine;
use cirquora_engine_arti::{ArtiConfig, ArtiEngine};
use cirquora_lanes::{LanePool, LaneTuning};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let lanes: u8 = args.next().and_then(|a| a.parse().ok()).unwrap_or(12);
    let hold: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(45);
    let dir = std::env::temp_dir().join(format!("cirquora-live-lanes-{}", std::process::id()));
    let cfg = ArtiConfig::new(dir.join("state"), dir.join("cache"));
    let engine: Arc<dyn TorEngine> = Arc::new(ArtiEngine::new(cfg).expect("arti config"));
    let settings = SystemSettings {
        lanes,
        ..Default::default()
    };
    let t0 = Instant::now();
    let pool = LanePool::start(engine.clone(), &settings, LaneTuning::default())
        .await
        .expect("start");
    println!("engine bootstrapped in {:.1}s", t0.elapsed().as_secs_f64());
    let t1 = Instant::now();
    let mut first = None;
    let deadline = Instant::now() + Duration::from_secs(240);
    loop {
        let s = pool.status();
        if first.is_none() && s.lanes_alive >= 1 {
            first = Some(t1.elapsed());
        }
        if s.lanes_alive == lanes || Instant::now() > deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let s = pool.status();
    println!(
        "alive {}/{}: first lane after {:?}s, all after {:.1}s",
        s.lanes_alive,
        lanes,
        first.map(|d| d.as_secs_f64()),
        t1.elapsed().as_secs_f64()
    );
    tokio::time::sleep(Duration::from_secs(hold)).await;
    let s = pool.status();
    for l in &s.lanes {
        let e = l.exit.clone().unwrap_or_default();
        println!(
            "lane {:>2} {:?} ip={:?} cc={:?} latency={:?}ms dup={} err={:?}",
            l.id,
            l.state,
            e.ip,
            e.country.map(|c| c.as_str().to_string()),
            l.latency_ms,
            l.duplicate_exit,
            l.last_error
        );
    }
    let distinct: std::collections::HashSet<_> =
        s.lanes.iter().filter_map(|l| l.exit.as_ref()?.ip).collect();
    println!(
        "after hold: alive {}/{}, distinct exit IPs {}, duplicates {}, median latency {:?}ms, countries {:?}",
        s.lanes_alive,
        lanes,
        distinct.len(),
        s.duplicate_exits,
        s.median_latency_ms,
        s.exit_countries.iter().map(|c| c.as_str()).collect::<Vec<_>>()
    );
    pool.shutdown().await;
    drop(pool);
    let _ = engine.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
    println!("shutdown clean");
}
