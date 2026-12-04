//! Data-plane micro scenario: N bare `ProxyServer`s (no Manager, no health, no storage) on the
//! mock engine, then held connections. Separates per-listener and per-connection cost from the
//! control plane. Run: `cirquora-bench worker --scenario micro --n 1000 --idle-secs 5`.

use crate::metrics::*;
use crate::socks::*;
use cirquora_core::{GeoPolicy, Protocol, ProxyConfig};
use cirquora_engine::{MockBehavior, MockEngine, TorEngine};
use cirquora_proxy::{ConnLimits, ProxyServer};
use serde_json::{json, Value};
use std::time::Duration;

pub async fn run(n: usize, idle_secs: u64) -> Value {
    let mut probe = Probe::new();
    let echo = spawn_echo().await;
    let engine = MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_millis(1),
        ..MockBehavior::default()
    });
    engine.add_upstream(&format!("{TARGET_HOST}:{TARGET_PORT}"), echo);
    engine.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (rss0, fd0, t0) = (probe.rss_kib(), fd_count(), alive_tasks());

    let ports = free_ports(20_000, n);
    let limits = ConnLimits::new(512, 1_000_000).allow_private_targets(true);
    let mut servers = Vec::with_capacity(n);
    for (i, p) in ports.iter().enumerate() {
        let cfg = ProxyConfig::new(format!("micro-{i}"), *p, Protocol::Socks5);
        let eng: std::sync::Arc<dyn cirquora_engine::TorEngine> = engine.clone();
        servers.push(
            ProxyServer::start(cfg, eng, GeoPolicy::default(), limits.clone(), None)
                .await
                .unwrap(),
        );
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (rss1, fd1, t1) = (probe.rss_kib(), fd_count(), alive_tasks());

    let (c0, w0) = (cpu_time(), std::time::Instant::now());
    tokio::time::sleep(Duration::from_secs(idle_secs)).await;
    let idle_cpu = (cpu_time() - c0).as_secs_f64() / w0.elapsed().as_secs_f64() * 100.0;

    // Held connections: 2000, spread over the endpoints.
    let conns = 2000usize;
    let (rssc0, fdc0, tc0) = (probe.rss_kib(), fd_count(), alive_tasks());
    let mut held = Vec::with_capacity(conns);
    for i in 0..conns {
        let a = servers[i % n].local_addr();
        if let Ok(s) = socks_connect(a, Duration::from_secs(5)).await {
            held.push(s);
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (rssc1, fdc1, tc1) = (probe.rss_kib(), fd_count(), alive_tasks());
    let k = held.len().max(1);
    // Touch every connection once so the relay buffers are resident, as under real traffic.
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut b = [0u8; 512];
        for s in held.iter_mut() {
            let _ = s.write_all(&[7u8; 512]).await;
            let _ = s.read_exact(&mut b).await;
        }
    }
    let rssc2 = probe.rss_kib();
    drop(held);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let fd_after = fd_count();
    let stop = std::time::Instant::now();
    for s in &servers {
        s.shutdown().await;
    }
    let stop_ms = stop.elapsed().as_secs_f64() * 1000.0;
    // Immediate rebind of every port (SO_REUSEADDR semantic check).
    let rebound = ports
        .iter()
        .filter(|p| std::net::TcpListener::bind(("127.0.0.1", **p)).is_ok())
        .count();
    json!({
        "n": n,
        "listeners": {
            "rss_delta_kib": rss1.saturating_sub(rss0),
            "rss_kib_per_endpoint": rss1.saturating_sub(rss0) as f64 / n as f64,
            "fds_per_endpoint": (fd1 - fd0) as f64 / n as f64,
            "tasks_per_endpoint": (t1 - t0) as f64 / n as f64,
        },
        "idle": { "secs": idle_secs, "cpu_pct_of_one_core": idle_cpu },
        "connections": {
            "held": k,
            "rss_kib_per_conn_after_handshake": rssc1.saturating_sub(rssc0) as f64 / k as f64,
            "rss_kib_per_conn_after_first_echo": rssc2.saturating_sub(rssc0) as f64 / k as f64,
            "tasks_per_conn": (tc1 - tc0) as f64 / k as f64,
            "fds_per_conn_inprocess": (fdc1 - fdc0) as f64 / k as f64,
            "fds_after_close": fd_after,
        },
        "shutdown": { "ms": stop_ms, "ports_rebound_immediately": rebound },
    })
}

/// Cost of one publisher tick with `n` registered endpoints: idle (fast path), and with every
/// tick preceded by one metadata mutation (forces the full snapshot + diff).
pub fn publisher(n: usize) -> Value {
    use cirquora_core::{HealthState, ProxyId};
    use cirquora_metrics::{Coalescer, MetricsRegistry};
    let r = MetricsRegistry::new();
    let ids: Vec<ProxyId> = (0..n)
        .map(|i| ProxyId::from(format!("ep-{i}").as_str()))
        .collect();
    for id in &ids {
        r.register(id);
        r.set_state(id, HealthState::Healthy);
    }
    let mut c = Coalescer::new(Duration::from_secs(5));
    let t = |i: u64| Duration::from_millis(250 * i);
    let first = c.tick(&r, t(0)).map(|b| b.changed.len()).unwrap_or(0);
    let iters = 2000u64;
    let w = std::time::Instant::now();
    for i in 1..=iters {
        std::hint::black_box(c.tick(&r, t(i)));
    }
    let idle_us = w.elapsed().as_secs_f64() * 1e6 / iters as f64;
    let w = std::time::Instant::now();
    for i in 1..=iters {
        r.set_last_error(&ids[(i as usize) % n], Some(format!("e{i}")));
        std::hint::black_box(c.tick(&r, t(10_000 + i)));
    }
    let one_change_us = w.elapsed().as_secs_f64() * 1e6 / iters as f64;
    let w = std::time::Instant::now();
    let snap = r.snapshot();
    let snapshot_us = w.elapsed().as_secs_f64() * 1e6;
    json!({
        "n": n, "first_batch_rows": first, "snapshot_rows": snap.endpoints.len(),
        "idle_tick_us": idle_us, "tick_with_one_change_us": one_change_us,
        "single_snapshot_us": snapshot_us,
    })
}
