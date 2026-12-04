//! Resource-limit scenario: graceful rejection, no unbounded growth, recovery after release.

use crate::metrics::*;
use crate::socks::*;
use cirquora_core::{AppSettings, Limits, Protocol, ProxyConfig, ProxyId};
use cirquora_daemon::{Manager, ManagerConfig};
use cirquora_engine::{MockBehavior, MockEngine};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_EP: u32 = 50;
const PER_EP: u32 = 32;
const TOTAL: u32 = 64;

async fn hold(addr: SocketAddr, n: usize) -> (Vec<TcpStream>, usize) {
    let mut ok = Vec::new();
    let mut refused = 0;
    for _ in 0..n {
        match socks_connect(addr, Duration::from_secs(3)).await {
            Ok(s) => ok.push(s),
            Err(_) => refused += 1,
        }
    }
    (ok, refused)
}

async fn echo_rtt_us(s: &mut TcpStream) -> Option<u64> {
    let t = Instant::now();
    s.write_all(b"ping").await.ok()?;
    let mut b = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(3), s.read_exact(&mut b))
        .await
        .ok()?
        .ok()?;
    Some(t.elapsed().as_micros() as u64)
}

pub async fn run() -> Value {
    let echo = spawn_echo().await;
    let engine = MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_millis(5),
        ..MockBehavior::default()
    });
    engine.add_upstream(&format!("{TARGET_HOST}:{TARGET_PORT}"), echo);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cirquora.db");
    {
        let st = cirquora_storage::Storage::open(&db).await.unwrap();
        let s = AppSettings {
            limits: Limits {
                max_endpoints: MAX_EP,
                max_connections_per_endpoint: PER_EP,
                max_connections_total: TOTAL,
                ..Limits::default()
            },
            ..AppSettings::default()
        };
        st.set_settings(&s).await.unwrap();
        st.close().await;
    }
    let mut cfg = ManagerConfig::new(&db, engine);
    cfg.proxy_shutdown_grace = Duration::from_millis(500);
    let mgr = Manager::open(cfg).await.unwrap();
    let mut probe = Probe::new();

    // 1. endpoint cap
    let ports = free_ports(21_000, 60);
    let mut ids: Vec<ProxyId> = vec![];
    let mut created = 0;
    let mut rejected_codes: Vec<String> = vec![];
    for (i, p) in ports.iter().enumerate() {
        let c = ProxyConfig::new(format!("l{i}"), *p, Protocol::Socks5);
        let id = c.id.clone();
        match mgr.create_proxy(c).await {
            Ok(_) => {
                created += 1;
                ids.push(id);
            }
            Err(e) => rejected_codes.push(e.code().to_string()),
        }
    }
    let addr = |i: usize| SocketAddr::from(([127, 0, 0, 1], ports[i]));
    for id in &ids[..3] {
        mgr.start_proxy(id).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (rss0, fd0) = (probe.rss_kib(), fd_count());

    // 2. per-endpoint cap: 100 connections to endpoint 0 held open
    let (mut held_a, refused_a) = hold(addr(0), 100).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let active_a = mgr.get_proxy(&ids[0]).unwrap().status.active_connections;

    // 3. rejection flood against the saturated endpoint; an established stream must stay healthy
    let mut base: Vec<u64> = vec![];
    for _ in 0..50 {
        if let Some(l) = echo_rtt_us(&mut held_a[0]).await {
            base.push(l);
        }
    }
    let target = addr(0);
    let budget = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let flood = tokio::spawn(async move {
        let mut refused = 0u64;
        let mut unexpectedly_ok = 0u64;
        let end = Instant::now() + Duration::from_secs(3);
        let mut hs = vec![];
        for _ in 0..16 {
            let budget = budget.clone();
            hs.push(tokio::spawn(async move {
                let (mut r, mut u) = (0u64, 0u64);
                // bounded at 3000 attempts: stay inside the OS ephemeral-port pool
                while Instant::now() < end
                    && budget.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3000
                {
                    match socks_connect(target, Duration::from_secs(2)).await {
                        Ok(_) => u += 1,
                        Err(_) => r += 1,
                    }
                }
                (r, u)
            }));
        }
        for h in hs {
            let (r, u) = h.await.unwrap();
            refused += r;
            unexpectedly_ok += u;
        }
        (refused, unexpectedly_ok)
    });
    let mut during: Vec<u64> = vec![];
    for _ in 0..100 {
        if let Some(l) = echo_rtt_us(&mut held_a[0]).await {
            during.push(l);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (flood_refused, flood_ok) = flood.await.unwrap();
    let (rss1, fd1) = (probe.rss_kib(), fd_count());

    // 4. global cap: endpoint 1 gets 40 more; 32 (own cap) allowed, total 64 reached; endpoint 2 starved
    let (held_b, refused_b) = hold(addr(1), 40).await;
    let (held_c, refused_c) = hold(addr(2), 5).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let active_total: u32 = ids[..3]
        .iter()
        .map(|i| mgr.get_proxy(i).unwrap().status.active_connections)
        .sum();

    // 5. release everything -> must recover without restart
    drop(held_a);
    drop(held_b);
    drop(held_c);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let active_after: u32 = ids[..3]
        .iter()
        .map(|i| mgr.get_proxy(i).unwrap().status.active_connections)
        .sum();
    let recovered = socks_connect(addr(0), Duration::from_secs(3)).await.is_ok();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (rss2, fd2) = (probe.rss_kib(), fd_count());
    mgr.shutdown().await;

    let mut b = base.clone();
    let mut d = during.clone();
    json!({
        "limits": {"max_endpoints": MAX_EP, "per_endpoint": PER_EP, "total": TOTAL},
        "endpoint_cap": {"created": created, "rejected": rejected_codes.len(), "codes": rejected_codes.iter().collect::<std::collections::BTreeSet<_>>()},
        "per_endpoint_cap": {"attempts": 100, "established": held_a_len(100, refused_a), "refused": refused_a, "active_reported": active_a},
        "flood_on_saturated_endpoint": {
            "refused": flood_refused, "unexpectedly_accepted": flood_ok,
            "established_rtt_p99_ms_before": pct_ms(&mut b, 99.0),
            "established_rtt_p99_ms_during": pct_ms(&mut d, 99.0),
            "rss_kib_before": rss0, "rss_kib_after": rss1, "fds_before": fd0, "fds_after": fd1,
        },
        "global_cap": {
            "ep1_established": 40 - refused_b, "ep1_refused": refused_b,
            "ep2_established": 5 - refused_c, "ep2_refused": refused_c,
            "active_total_reported": active_total,
        },
        "after_release": {
            "active_total": active_after, "new_connection_ok": recovered,
            "rss_kib": rss2, "fds": fd2,
        },
    })
}

fn held_a_len(attempts: usize, refused: usize) -> usize {
    attempts - refused
}
