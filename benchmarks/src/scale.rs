//! One scale run: N endpoints, all phases, in this process.

#![allow(deprecated)] // set_linger(Some(0)) never blocks; avoids TIME_WAIT on loopback

use crate::metrics::*;
use crate::socks::*;
use cirquora_core::{HealthState, Protocol, ProxyConfig, ProxyId};
use cirquora_daemon::{Manager, ManagerConfig};
use cirquora_engine::{MockBehavior, MockEngine};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub async fn run(n: usize, idle_secs: u64, load_secs: u64) -> Value {
    let mut probe = Probe::new();
    let echo = spawn_echo().await;
    let engine = MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_millis(5),
        ..MockBehavior::default()
    });
    engine.add_upstream(&format!("{TARGET_HOST}:{TARGET_PORT}"), echo);

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cirquora.db");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let fd_base = fd_count();
    let tasks_base = alive_tasks();
    let rss_base = probe.rss_kib();

    // Defaults on purpose: this is what a user gets. Health monitoring is ON (default supervisor).
    let mut cfg = ManagerConfig::new(&db, engine.clone());
    cfg.proxy_shutdown_grace = Duration::from_secs(1);
    let mgr = Manager::open(cfg).await.unwrap();

    // ---- create
    let ports = free_ports(20_000, n);
    let t = Instant::now();
    let mut ids: Vec<ProxyId> = Vec::with_capacity(n);
    let mut addrs: Vec<SocketAddr> = Vec::with_capacity(n);
    for (i, p) in ports.iter().enumerate() {
        let c = ProxyConfig::new(format!("bench-{i}"), *p, Protocol::Socks5);
        ids.push(c.id.clone());
        addrs.push(SocketAddr::from(([127, 0, 0, 1], *p)));
        mgr.create_proxy(c).await.unwrap();
    }
    let create_ms = t.elapsed().as_secs_f64() * 1000.0;

    // ---- start-all (with peak-RSS sampling)
    let peak_stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(0));
    let sampler = {
        let (stop, peak) = (peak_stop.clone(), peak.clone());
        tokio::task::spawn_blocking(move || {
            let mut p = Probe::new();
            while !stop.load(Relaxed) {
                peak.fetch_max(p.rss_kib(), Relaxed);
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    let t = Instant::now();
    let res = mgr.start_many(&ids).await;
    let start_all_ms = t.elapsed().as_secs_f64() * 1000.0;
    let start_errors = res.iter().filter(|(_, r)| r.is_err()).count();
    peak_stop.store(true, Relaxed);
    let _ = sampler.await;
    let peak_rss_start = peak.load(Relaxed).max(probe.rss_kib());
    let serving = serving_count(&mgr, &ids);

    // ---- idle (health monitoring on, no traffic)
    // Optional warm-up so the idle window excludes the first health-probe round
    // (BENCH_IDLE_WARMUP_SECS; methodology: warm-up is discarded). Default 1 s as before.
    let warm = std::env::var("BENCH_IDLE_WARMUP_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1u64);
    tokio::time::sleep(Duration::from_secs(warm)).await;
    let (cpu0, w0) = (cpu_time(), Instant::now());
    let rss_after_start = probe.rss_kib();
    tokio::time::sleep(Duration::from_secs(idle_secs)).await;
    let idle_cpu_pct = (cpu_time() - cpu0).as_secs_f64() / w0.elapsed().as_secs_f64() * 100.0;
    let idle = json!({
        "secs": idle_secs,
        "rss_kib": probe.rss_kib(),
        "fds": fd_count(),
        "threads": threads(),
        "tasks": alive_tasks(),
        "cpu_pct_of_one_core": idle_cpu_pct,
    });

    // ---- steady throughput: 64 concurrent streams, 16 KiB echo exchanges
    let streams = 64usize.min(n.max(1) * 8);
    let (cpu0, w0) = (cpu_time(), Instant::now());
    let steady = steady_load(&addrs, streams, 16 * 1024, load_secs).await;
    let steady_cpu = (cpu_time() - cpu0).as_secs_f64() / w0.elapsed().as_secs_f64() * 100.0;
    let steady_rss = probe.rss_kib();

    // ---- connection-open rate + connect latency
    let (cpu0, w0) = (cpu_time(), Instant::now());
    let open = open_rate(&addrs, 32, load_secs).await;
    let open_cpu = (cpu_time() - cpu0).as_secs_f64() / w0.elapsed().as_secs_f64() * 100.0;
    let fd_after_open = fd_count();

    // ---- churn + UI-event rate
    let ui = churn_ui(&mgr, &ids, &addrs, load_secs.max(4) * 2).await;

    // ---- graceful shutdown with live streams + leak check
    let mut held = Vec::new();
    for i in 0..200.min(n * 4) {
        if let Ok(s) = socks_connect(addrs[i % n], Duration::from_secs(5)).await {
            held.push(s);
        }
    }
    let held_n = held.len();
    let fd_before_shutdown = fd_count();
    let tasks_before_shutdown = alive_tasks();
    let t = Instant::now();
    mgr.shutdown().await;
    let shutdown_ms = t.elapsed().as_secs_f64() * 1000.0;
    drop(held);
    drop(mgr);
    drop(engine);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let fd_end = fd_count();
    let tasks_end = alive_tasks();
    let ports_released = ports
        .iter()
        .step_by((n / 50).max(1))
        .all(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok());

    json!({
        "n": n,
        "baseline": {"rss_kib": rss_base, "fds": fd_base, "tasks": tasks_base},
        "create_ms": create_ms,
        "start": {
            "all_ms": start_all_ms,
            "errors": start_errors,
            "serving": serving,
            "peak_rss_kib": peak_rss_start,
            "rss_after_kib": rss_after_start,
        },
        "idle": idle,
        "steady": {
            "streams": streams,
            "payload_bytes": 16 * 1024,
            "mib_per_s": steady.0,
            "exchanges_per_s": steady.1,
            "rtt_p50_ms": steady.2, "rtt_p95_ms": steady.3, "rtt_p99_ms": steady.4,
            "errors": steady.5,
            "cpu_pct_of_one_core": steady_cpu,
            "rss_kib": steady_rss,
        },
        "open_rate": {
            "conns_per_s": open.0,
            "connect_p50_ms": open.1, "connect_p95_ms": open.2, "connect_p99_ms": open.3,
            "errors": open.4,
            "cpu_pct_of_one_core": open_cpu,
            "fds_after": fd_after_open,
        },
        "ui": ui,
        "shutdown": {
            "live_streams": held_n,
            "ms": shutdown_ms,
            "fds_before": fd_before_shutdown,
            "tasks_before": tasks_before_shutdown,
            "fds_end": fd_end,
            "tasks_end": tasks_end,
            "fd_leak_vs_baseline": fd_end as i64 - fd_base as i64,
            "task_leak_vs_baseline": tasks_end as i64 - tasks_base as i64,
            "ports_released": ports_released,
        },
    })
}

fn serving_count(mgr: &Manager, ids: &[ProxyId]) -> usize {
    ids.iter()
        .filter(|i| {
            mgr.get_proxy(i)
                .map(|v| v.status.state.is_serving() || v.status.state == HealthState::Ready)
                .unwrap_or(false)
        })
        .count()
}

/// Returns (MiB/s, exchanges/s, p50, p95, p99 ms, errors).
async fn steady_load(
    addrs: &[SocketAddr],
    streams: usize,
    payload: usize,
    secs: u64,
) -> (f64, f64, f64, f64, f64, u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let errors = Arc::new(AtomicU64::new(0));
    let mut hs = Vec::new();
    for i in 0..streams {
        let addr = addrs[i % addrs.len()];
        let errors = errors.clone();
        hs.push(tokio::spawn(async move {
            let mut lat = Vec::new();
            let mut s = match socks_connect(addr, Duration::from_secs(10)).await {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("steady connect error: {e}");
                    errors.fetch_add(1, Relaxed);
                    return (0u64, lat);
                }
            };
            let out = vec![0xA5u8; payload];
            let mut inb = vec![0u8; payload];
            let mut bytes = 0u64;
            while Instant::now() < deadline {
                let t = Instant::now();
                if s.write_all(&out).await.is_err() || s.read_exact(&mut inb).await.is_err() {
                    errors.fetch_add(1, Relaxed);
                    break;
                }
                lat.push(t.elapsed().as_micros() as u64);
                bytes += payload as u64;
            }
            (bytes, lat)
        }));
    }
    let t0 = Instant::now();
    let mut total = 0u64;
    let mut all = Vec::new();
    for h in hs {
        if let Ok((b, l)) = h.await {
            total += b;
            all.extend(l);
        }
    }
    let el = (t0.elapsed().as_secs_f64())
        .max(0.001)
        .min(secs as f64 + 1.0);
    let ex = all.len() as f64 / el;
    (
        total as f64 / (1024.0 * 1024.0) / el,
        ex,
        pct_ms(&mut all, 50.0),
        pct_ms(&mut all, 95.0),
        pct_ms(&mut all, 99.0),
        errors.load(Relaxed),
    )
}

/// Returns (conns/s, p50, p95, p99 ms, errors). Each connection: TCP + SOCKS5 + upstream dial.
/// Bounded by `OPEN_BUDGET` total connections: loopback churn is otherwise limited by the OS
/// ephemeral-port pool / TIME_WAIT (~16k ports on macOS), which would measure the OS, not Cirquora.
const OPEN_BUDGET: u64 = 2000;
static OPENED: AtomicU64 = AtomicU64::new(0);

async fn open_rate(addrs: &[SocketAddr], conc: usize, secs: u64) -> (f64, f64, f64, f64, u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    OPENED.store(0, Relaxed);
    let mut hs = Vec::new();
    for i in 0..conc {
        let addrs = addrs.to_vec();
        hs.push(tokio::spawn(async move {
            let mut lat = Vec::new();
            let mut errs = 0u64;
            let mut k = i;
            while Instant::now() < deadline && OPENED.fetch_add(1, Relaxed) < OPEN_BUDGET {
                let t = Instant::now();
                match socks_connect(addrs[k % addrs.len()], Duration::from_secs(10)).await {
                    Ok(s) => {
                        lat.push(t.elapsed().as_micros() as u64);
                        let _ = s.set_linger(Some(Duration::ZERO));
                        drop(s);
                    }
                    Err(e) => {
                        if errs == 0 {
                            eprintln!("open_rate first error: {e}");
                        }
                        errs += 1
                    }
                }
                k += conc;
            }
            (lat, errs)
        }));
    }
    let t0 = Instant::now();
    let mut all = Vec::new();
    let mut errs = 0;
    for h in hs {
        if let Ok((l, e)) = h.await {
            all.extend(l);
            errs += e;
        }
    }
    let el = t0.elapsed().as_secs_f64().max(0.001);
    (
        all.len() as f64 / el,
        pct_ms(&mut all, 50.0),
        pct_ms(&mut all, 95.0),
        pct_ms(&mut all, 99.0),
        errs,
    )
}

/// Connection churn plus start/stop toggling; counts status batches seen by an event subscriber.
async fn churn_ui(mgr: &Manager, ids: &[ProxyId], addrs: &[SocketAddr], secs: u64) -> Value {
    use cirquora_daemon::ipc::Event;
    let mut rx = mgr.events();
    let collector = tokio::spawn(async move {
        let mut stamps: Vec<Instant> = Vec::new();
        let mut changed_rows = 0usize;
        let mut lagged = 0u64;
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            match tokio::time::timeout_at(end.into(), rx.recv()).await {
                Err(_) => break,
                Ok(Ok(Event::StatusBatch { batch })) => {
                    stamps.push(Instant::now());
                    changed_rows += batch.changed.len();
                }
                Ok(Ok(_)) => {}
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(k))) => lagged += k,
                Ok(Err(_)) => break,
            }
        }
        (stamps, changed_rows, lagged)
    });
    let deadline = Instant::now() + Duration::from_secs(secs);
    OPENED.store(0, Relaxed);
    let mut hs = Vec::new();
    for i in 0..32usize {
        let addrs = addrs.to_vec();
        hs.push(tokio::spawn(async move {
            let mut k = i;
            let mut n = 0u64;
            while Instant::now() < deadline && OPENED.fetch_add(1, Relaxed) < OPEN_BUDGET {
                if let Ok(mut s) =
                    socks_connect(addrs[k % addrs.len()], Duration::from_secs(5)).await
                {
                    let _ = s.write_all(b"x").await;
                    let mut b = [0u8; 1];
                    let _ = s.read_exact(&mut b).await;
                    let _ = s.set_linger(Some(Duration::ZERO));
                    n += 1;
                }
                k += 32;
                // paced: ~1000 conn/s total so a 8 s window stays inside the ephemeral-port budget
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            n
        }));
    }
    let m = mgr.clone();
    let ids_t: Vec<ProxyId> = ids.to_vec();
    let toggler = tokio::spawn(async move {
        let mut k = 0usize;
        let mut ops = 0u64;
        while Instant::now() < deadline {
            let id = &ids_t[k % ids_t.len()];
            if m.stop_proxy(id, false).await.is_ok() && m.start_proxy(id).await.is_ok() {
                ops += 1;
            }
            k += 7;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        ops
    });
    let mut conns = 0;
    for h in hs {
        conns += h.await.unwrap_or(0);
    }
    let toggles = toggler.await.unwrap_or(0);
    let (stamps, rows, lagged) = collector.await.unwrap();
    // Most batches inside any half-open 1 s window [t, t+1s) and smallest gap between consecutive batches.
    let mut max_win = 0usize;
    let mut j = 0;
    for i in 0..stamps.len() {
        while stamps[i].duration_since(stamps[j]) >= Duration::from_secs(1) {
            j += 1;
        }
        max_win = max_win.max(i - j + 1);
    }
    let min_gap_ms = stamps
        .windows(2)
        .map(|w| w[1].duration_since(w[0]).as_secs_f64() * 1000.0)
        .fold(f64::INFINITY, f64::min);
    json!({
        "window_secs": secs,
        "churn_conns": conns,
        "start_stop_cycles": toggles,
        "batches": stamps.len(),
        "batches_per_s_mean": stamps.len() as f64 / secs as f64,
        "max_batches_in_any_1s": max_win,
        "min_gap_ms": if min_gap_ms.is_finite() { json!(min_gap_ms) } else { Value::Null },
        "changed_rows_total": rows,
        "lagged_events": lagged,
    })
}
