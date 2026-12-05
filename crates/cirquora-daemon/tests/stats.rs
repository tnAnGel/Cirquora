//! Statistics end to end: real endpoints on the mock engine, real traffic
//! through a loopback echo upstream, the report compared with the metrics counters, privacy,
//! disable / retention / reset, IPC round trip and the `stats_updated` event.
//!
//! Attribution rule under test: every byte is counted in the totals; per-IP sums equal
//! the total minus exactly the *unattributed* amount (traffic of an endpoint without a measured exit).
//! Connections are client connections: the daemon's own liveness checks are not counted.

mod common;
use cirquora_core::*;
use cirquora_daemon::{IpcHandler, Manager};
use cirquora_ipc::*;
use common::*;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const UPSTREAM_HOST: &str = "upstream.stats-test.invalid";
const UPSTREAM_PORT: u16 = 7777;

struct Fx {
    env: Env,
    upstream: SocketAddr,
}

async fn echo_server() -> SocketAddr {
    let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut b = vec![0u8; 16 * 1024];
                loop {
                    match s.read(&mut b).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if s.write_all(&b[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    addr
}

fn fast(cfg: &mut cirquora_daemon::ManagerConfig) {
    cfg.stats.flush_interval = Duration::from_millis(100);
    cfg.stats_traffic_interval = Duration::from_millis(40);
    cfg.stats_event_interval = Duration::from_millis(150);
    cfg.rotation.delay_min = Duration::from_millis(1);
    cfg.rotation.delay_max = Duration::from_millis(5);
}

async fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    fast(&mut cfg);
    let mgr = Manager::open(cfg).await.unwrap();
    let upstream = echo_server().await;
    engine.add_upstream(&format!("{UPSTREAM_HOST}:{UPSTREAM_PORT}"), upstream);
    Fx {
        env: Env { dir, mgr, engine },
        upstream,
    }
}

async fn ep_addr(m: &Manager, id: &ProxyId) -> SocketAddr {
    let c = m.get_proxy(id).unwrap().config;
    SocketAddr::new(c.listen_ip, c.listen_port)
}

/// Echo `n` bytes through the endpoint; returns the client's local address (for the privacy check).
async fn traffic(addr: SocketAddr, n: usize) -> SocketAddr {
    let mut s = socks_connect(addr, UPSTREAM_HOST, UPSTREAM_PORT, None)
        .await
        .unwrap();
    let local = s.local_addr().unwrap();
    s.write_all(&vec![0x5a; n]).await.unwrap();
    let mut b = vec![0u8; n];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    local
}

async fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(
            t.elapsed() < Duration::from_secs(scaled(10)),
            "timed out: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn make_started(m: &Manager, n: usize) -> Vec<ProxyId> {
    let mut ids = vec![];
    for i in 0..n {
        let p = new_proxy(m, &format!("ep{i}")).await;
        ids.push(m.create_proxy(p).await.unwrap().config.id);
    }
    for (id, r) in m.start_many(&ids).await {
        r.unwrap_or_else(|e| panic!("start {id}: {e}"));
    }
    for id in &ids {
        wait_until("exit known", || {
            m.get_proxy(id)
                .unwrap()
                .status
                .exit
                .is_some_and(|e| e.ip.is_some())
        })
        .await;
    }
    ids
}

fn overview_bytes(m: &Manager) -> (u64, u64) {
    let o = m.overview();
    (o.bytes_in, o.bytes_out)
}

#[tokio::test(flavor = "multi_thread")]
async fn report_totals_match_metrics_counters_and_attribution_rule() {
    let f = fx().await;
    let m = &f.env.mgr;
    let ids = make_started(m, 3).await;

    // phase 1: three connections of 4000 bytes through each endpoint
    for id in &ids {
        let a = ep_addr(m, id).await;
        for _ in 0..3 {
            traffic(a, 4000).await;
        }
    }
    // rotate the first endpoint, then traffic on its new exit
    let ep0 = &ids[0];
    let before_ip = m.get_proxy(ep0).unwrap().status.exit.unwrap().ip.unwrap();
    m.stats_sync().await;
    let phase1 = m.get_proxy(ep0).unwrap().status;
    let (p1_in, p1_out) = (phase1.bytes_in, phase1.bytes_out);
    let r = m.rotate_ip(std::slice::from_ref(ep0), true).await.unwrap();
    assert!(r[0].ok, "{:?}", r[0]);
    let after_ip = r[0].new_ip.unwrap();
    assert_ne!(before_ip, after_ip);
    let a0 = ep_addr(m, ep0).await;
    for _ in 0..3 {
        traffic(a0, 4000).await;
    }
    // let the engine be Ready for a whole second so the uptime counter has something to say
    tokio::time::sleep(Duration::from_millis(1100)).await;

    m.stop_many(&ids).await;
    m.engine_stop().await.unwrap();

    // The uptime is booked by the engine watcher when it sees the state leave Ready, which
    // happens a moment after `engine_stop` returns: poll instead of reading once.
    let mut rep;
    let mut waited = 0;
    loop {
        rep = m
            .stats_report(StatsRange::All, ExitSort::Traffic, Some(1000), 0)
            .await
            .unwrap();
        if rep.overview.totals.engine_uptime_secs >= 1 || waited >= 100 {
            break;
        }
        waited += 1;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let t = &rep.overview.totals;

    // 1. totals == the metrics aggregator's counters, exactly
    let (g_in, g_out) = overview_bytes(m);
    assert_eq!((t.bytes_in, t.bytes_out), (g_in, g_out));
    assert!(t.bytes_in >= 9 * 4000 + 3 * 4000);
    // 2. connections are the 12 client connections (liveness checks are not counted)
    assert_eq!(t.connections, 12, "{t:?}");
    // 3. per-endpoint numbers equal the endpoints' own counters
    let mut ep_in = 0;
    for id in &ids {
        let st = m.get_proxy(id).unwrap().status;
        let row = rep
            .top_endpoints
            .iter()
            .find(|e| e.id == id.as_str())
            .unwrap_or_else(|| panic!("no endpoint row for {id}"));
        assert_eq!((row.bytes_in, row.bytes_out), (st.bytes_in, st.bytes_out));
        ep_in += row.bytes_in;
    }
    assert_eq!(ep_in, t.bytes_in);
    // 4. attribution: per-IP sums + unattributed == total, exactly
    let (rows, total_rows) = m
        .stats_exit_ips(ExitSort::Traffic, 1000, 0, None)
        .await
        .unwrap();
    assert_eq!(rows.len() as u64, total_rows);
    let un = m.stats_unattributed().await.unwrap();
    let (s_in, s_out, s_conn) = rows.iter().fold((0, 0, 0), |a, r| {
        (a.0 + r.bytes_in, a.1 + r.bytes_out, a.2 + r.connections)
    });
    assert_eq!(s_in + un.bytes_in, t.bytes_in);
    assert_eq!(s_out + un.bytes_out, t.bytes_out);
    assert_eq!(s_conn + un.connections, t.connections);
    assert_eq!(
        un.bytes_in + un.bytes_out,
        0,
        "every endpoint had a measured exit before traffic"
    );
    // 5. the rotated endpoint's traffic is split between its two exits at the rotation point
    let exit = |ip| rows.iter().find(|r| r.ip == ip).expect("exit row");
    let (e1, e2) = (exit(before_ip), exit(after_ip));
    assert!(e1.bytes_in >= 3 * 4000);
    assert!(e2.bytes_in >= 3 * 4000);
    // everything before the rotation (+ only liveness-check bytes after it) belongs to the old exit
    let slack = 4096;
    assert!(
        e1.bytes_in + e1.bytes_out <= p1_in + p1_out + slack,
        "old exit {} vs phase-1 counter {}",
        e1.bytes_in + e1.bytes_out,
        p1_in + p1_out
    );
    assert!(e1.times_used + e2.times_used >= 2);
    // 6. measured counters
    assert!(t.identity_changes >= 1, "{t:?}");
    assert!(t.exit_ips_seen >= 4, "3 endpoints + 1 rotation: {t:?}");
    assert!(t.probes_ok > 0);
    assert_eq!(t.sessions, 1);
    assert!(t.engine_uptime_secs >= 1, "{t:?}");
    assert!(t.countries_seen >= 1);
    assert_eq!(rep.series.range, StatsRange::All);
    assert!(!rep.latency.counts.is_empty());
    assert!(rep.uniqueness_success_rate.is_some());
    // the report's heatmap and series carry the same bytes
    let series_in: u64 = rep.series.points.iter().map(|p| p.bytes_in).sum();
    assert_eq!(series_in, t.bytes_in);
    let _ = f.upstream;
}

#[tokio::test(flavor = "multi_thread")]
async fn privacy_no_destinations_or_clients_anywhere() {
    let f = fx().await;
    let m = f.env.mgr.clone();
    let ids = make_started(&m, 2).await;
    let mut clients = vec![];
    for id in &ids {
        let a = ep_addr(&m, id).await;
        for _ in 0..3 {
            clients.push(traffic(a, 1500).await);
        }
    }
    m.rotate_ip_all(true).await.unwrap();

    let host_port = format!("{UPSTREAM_HOST}:{UPSTREAM_PORT}");
    let up_addr = f.upstream.to_string();
    let mut needles: Vec<String> = vec![
        UPSTREAM_HOST.into(),
        host_port.clone(),
        up_addr.clone(),
        format!("127.0.0.1:{}", f.upstream.port()),
    ];
    needles.extend(clients.iter().map(|c| c.to_string()));

    // exports and reports
    let json = m.stats_export(StatsExportFormat::Json).await.unwrap();
    let csv = m.stats_export(StatsExportFormat::Csv).await.unwrap();
    let report = serde_json::to_string(
        &m.stats_report(StatsRange::All, ExitSort::Traffic, Some(1000), 0)
            .await
            .unwrap(),
    )
    .unwrap();
    let page = serde_json::to_string(
        &m.stats_exit_ips(ExitSort::Traffic, 1000, 0, None)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(csv.lines().count() > 2 && json.contains("exit_ips"));
    for (what, text) in [
        ("json export", &json),
        ("csv export", &csv),
        ("report", &report),
        ("exit page", &page),
    ] {
        for n in &needles {
            assert!(!text.contains(n.as_str()), "{what} leaks {n}");
        }
        assert!(
            !text.contains("127.0.0.1"),
            "{what} contains a loopback address"
        );
    }
    // the activity log (kept in the same database) does not name the destination either
    let logs = m.activity_query(&ActivityQueryParams {
        limit: Some(5000),
        ..Default::default()
    });
    for e in &logs {
        for n in &needles {
            assert!(
                !e.message.contains(n.as_str()),
                "log leaks {n}: {}",
                e.message
            );
        }
    }

    // the database file itself (after a clean shutdown: WAL checkpointed, files closed)
    let db = f.env.db();
    m.shutdown().await;
    let mut bytes = std::fs::read(&db).unwrap();
    for ext in ["-wal", "-shm"] {
        let mut p = db.clone().into_os_string();
        p.push(ext);
        if let Ok(b) = std::fs::read(p) {
            bytes.extend(b);
        }
    }
    assert!(bytes.len() > 4096);
    for n in &needles {
        assert!(
            !bytes.windows(n.len()).any(|w| w == n.as_bytes()),
            "database file contains {n}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn disable_retention_reset_and_validation() {
    let f = fx().await;
    let m = &f.env.mgr;
    let ids = make_started(m, 1).await;
    let a = ep_addr(m, &ids[0]).await;
    traffic(a, 2000).await;
    let base = m.stats_overview().await.unwrap();
    assert!(base.collecting);
    assert!(base.totals.bytes_in >= 2000);

    // disabled: nothing more is recorded (the metrics counters keep counting)
    let mut s = m.settings();
    s.stats.enabled = false;
    m.set_settings(s.clone()).await.unwrap();
    let (mb_in, _) = overview_bytes(m);
    traffic(a, 5000).await;
    traffic(a, 5000).await;
    m.rotate_ip(&ids, true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let off = m.stats_overview().await.unwrap();
    assert!(!off.collecting);
    assert_eq!(
        off.totals, base.totals,
        "nothing is recorded while disabled"
    );
    assert!(overview_bytes(m).0 >= mb_in + 10_000, "metrics still count");

    // enabled again: recording resumes
    s.stats.enabled = true;
    m.set_settings(s.clone()).await.unwrap();
    traffic(a, 3000).await;
    let on = m.stats_overview().await.unwrap();
    assert!(on.collecting);
    assert!(on.totals.bytes_in >= base.totals.bytes_in + 3000);

    // invalid retention is rejected and nothing changes
    let mut bad = s.clone();
    bad.stats.retention_days = 3;
    assert_eq!(err_code(m.set_settings(bad).await), "invalid_config");
    assert_eq!(m.settings().stats, s.stats);

    // retention: an exit last seen 100 days ago disappears when retention shrinks to 30 days
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let old = now - 100 * 86_400;
    let old_ip: std::net::IpAddr = "203.0.113.77".parse().unwrap();
    m.storage()
        .stats_apply(&cirquora_storage::StatsBatch {
            exits: vec![cirquora_storage::ExitUpsert {
                ip: Some(old_ip),
                country: Some("DE".into()),
                asn: None,
                asn_org: None,
                city: None,
                first_seen: old,
                last_seen: old,
                times_used: 1,
                seconds_used: 0,
                bytes_in: 10,
                bytes_out: 10,
                connections: 1,
                latency_ms: None,
            }],
            exit_hourly: vec![cirquora_storage::ExitHourlyDelta {
                ip: old_ip,
                bucket_hour: old.div_euclid(3600),
                bytes_in: 10,
                bytes_out: 10,
                connections: 1,
                times_used: 1,
                seconds_used: 0,
            }],
            hourly: vec![(
                old.div_euclid(3600),
                cirquora_storage::HourlyDelta {
                    bytes_in: 10,
                    bytes_out: 10,
                    connections: 1,
                    ..Default::default()
                },
            )],
            min_ts: Some(old),
            ..Default::default()
        })
        .await
        .unwrap();
    let has_old = |rows: &[ExitIpStat]| rows.iter().any(|r| r.ip == old_ip);
    let (rows, _) = m
        .stats_exit_ips(ExitSort::LastSeen, 1000, 0, None)
        .await
        .unwrap();
    assert!(has_old(&rows));
    let mut s30 = s.clone();
    s30.stats.retention_days = 30;
    m.set_settings(s30).await.unwrap();
    let t = Instant::now();
    loop {
        let (rows, _) = m
            .stats_exit_ips(ExitSort::LastSeen, 1000, 0, None)
            .await
            .unwrap();
        if !has_old(&rows) {
            assert!(!rows.is_empty(), "recent exits are kept");
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(scaled(10)),
            "retention prune never ran"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // reset deletes everything; collection continues
    m.stats_reset().await.unwrap();
    let z = m.stats_overview().await.unwrap();
    assert_eq!(z.totals.bytes_in, 0);
    assert_eq!(z.totals.exit_ips_seen, 0);
    assert_eq!(z.totals.identity_changes, 0);
    assert!(m
        .stats_exit_ips(ExitSort::Traffic, 10, 0, None)
        .await
        .unwrap()
        .0
        .is_empty());
    traffic(a, 1000).await;
    let again = m.stats_overview().await.unwrap();
    assert!(again.totals.bytes_in >= 1000);
}

#[tokio::test(flavor = "multi_thread")]
async fn exit_table_search_and_pagination() {
    let f = fx().await;
    let m = &f.env.mgr;
    let ids = make_started(m, 2).await;
    for _ in 0..3 {
        m.rotate_ip(&ids, true).await.unwrap();
    }
    m.stats_sync().await;
    let (all, total) = m
        .stats_exit_ips(ExitSort::LastSeen, 1000, 0, None)
        .await
        .unwrap();
    assert!(total >= 6 && all.len() as u64 == total, "{total}");
    let (p1, t1) = m
        .stats_exit_ips(ExitSort::LastSeen, 2, 0, None)
        .await
        .unwrap();
    let (p2, t2) = m
        .stats_exit_ips(ExitSort::LastSeen, 2, 2, None)
        .await
        .unwrap();
    assert_eq!((p1.len(), p2.len(), t1, t2), (2, 2, total, total));
    assert_ne!(p1[0].ip, p2[0].ip);
    let needle = all[0].ip.to_string();
    let (hit, n) = m
        .stats_exit_ips(ExitSort::Traffic, 50, 0, Some(&needle))
        .await
        .unwrap();
    assert!(n >= 1 && hit.iter().any(|r| r.ip == all[0].ip));
    let long = "x".repeat(200);
    assert_eq!(
        err_code(
            m.stats_exit_ips(ExitSort::Traffic, 10, 0, Some(&long))
                .await
        ),
        "invalid_config"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn network_info_from_the_engine_and_live_ips() {
    let f = fx().await;
    let m = &f.env.mgr;
    f.env.engine.set_network_info(NetworkInfo {
        relays_known: Some(7000),
        exit_relays_known: Some(1200),
        exit_countries_known: Some(60),
        taken_at: None,
    });
    make_started(m, 2).await;
    let t = Instant::now();
    while m.stats_overview().await.unwrap().network.relays_known != Some(7000) {
        assert!(
            t.elapsed() < Duration::from_secs(scaled(10)),
            "network info never recorded"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let o = m.stats_overview().await.unwrap();
    assert_eq!(o.network.exit_relays_known, Some(1200));
    assert_eq!(o.network.exit_countries_known, Some(60));
    assert!(o.network.taken_at.is_some());
    assert_eq!(
        o.live_exit_ips, 2,
        "two serving endpoints, two distinct exits"
    );
    m.stop_many(
        &m.list_proxies()
            .await
            .unwrap()
            .iter()
            .map(|p| p.config.id.clone())
            .collect::<Vec<_>>(),
    )
    .await;
    assert_eq!(m.stats_overview().await.unwrap().live_exit_ips, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn unresolved_duplicates_are_counted() {
    let f = fx().await;
    let m = &f.env.mgr;
    let ip: std::net::IpAddr = "198.51.100.1".parse().unwrap();
    let mut ids = vec![];
    for n in ["a", "b"] {
        let p = new_proxy(m, n).await;
        ids.push(m.create_proxy(p).await.unwrap().config.id);
    }
    f.env.engine.script_exits(ids[0].as_str(), vec![ip]);
    f.env.engine.script_exits(ids[1].as_str(), vec![ip; 12]);
    m.start_proxy(&ids[0]).await.unwrap();
    wait_until("a up", || {
        m.get_proxy(&ids[0]).unwrap().status.exit.is_some()
    })
    .await;
    m.start_proxy(&ids[1]).await.unwrap();
    wait_until("b gave up", || {
        m.get_proxy(&ids[1]).unwrap().status.last_error.as_deref()
            == Some(cirquora_daemon::NO_UNIQUE_EXIT)
    })
    .await;
    let o = m.stats_overview().await.unwrap();
    assert!(o.totals.duplicate_unresolved >= 1, "{:?}", o.totals);
    let r = m
        .stats_report(StatsRange::Day, ExitSort::Traffic, None, 0)
        .await
        .unwrap();
    assert!(r.uniqueness_success_rate.unwrap() < 1.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn ipc_round_trip_and_coalesced_event() {
    let f = fx().await;
    let ep = Endpoint::from_path(f.env.dir.path().join("run").join("d.sock"));
    let _server = IpcServer::bind(
        ep.clone(),
        Arc::new(IpcHandler::new(f.env.mgr.clone())),
        ServerConfig::default(),
    )
    .await
    .unwrap();
    let c = IpcClient::connect(&ep).await.unwrap();
    c.subscribe(vec![Topic::Stats]).await.unwrap();
    let mut events = c.events();

    let m = &f.env.mgr;
    let ids = make_started(m, 2).await;
    let a = ep_addr(m, &ids[0]).await;
    for _ in 0..4 {
        traffic(a, 3000).await;
    }

    // the event arrives
    let got = tokio::time::timeout(Duration::from_secs(scaled(5)), async {
        loop {
            if let Ok(Event::StatsUpdated) = events.recv().await {
                break;
            }
        }
    })
    .await;
    assert!(got.is_ok(), "no stats_updated event");

    // commands
    let rep: StatsReport = c
        .call(Command::StatsReport {
            range: StatsRange::Day,
            exit_sort: ExitSort::Traffic,
            limit: Some(5),
            tz_offset_minutes: Some(120),
        })
        .await
        .unwrap();
    assert_eq!(rep.range, StatsRange::Day);
    assert!(rep.overview.totals.bytes_in >= 4 * 3000);
    assert!(rep.top_exits.len() <= 5 && !rep.top_exits.is_empty());
    assert_eq!(rep.heatmap.bytes.len(), 7);
    let ov: StatsOverview = c.call(Command::StatsOverview).await.unwrap();
    assert!(ov.collecting && ov.live_exit_ips == 2);
    let page: StatsExitIpsPage = c
        .call(Command::StatsExitIps {
            sort: ExitSort::Traffic,
            limit: 1,
            offset: 0,
            search: None,
        })
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(page.total >= 2);
    for fmt in [StatsExportFormat::Json, StatsExportFormat::Csv] {
        let e: StatsExportResult = c.call(Command::StatsExport { format: fmt }).await.unwrap();
        assert_eq!(e.format, fmt);
        assert!(e.text.contains(&page.rows[0].ip.to_string()) || e.text.len() > 50);
    }
    // bad parameters are protocol errors, not panics
    let e = c
        .call::<StatsReport>(Command::StatsReport {
            range: StatsRange::Day,
            exit_sort: ExitSort::Traffic,
            limit: None,
            tz_offset_minutes: Some(100_000),
        })
        .await
        .unwrap_err();
    assert!(matches!(e, ClientError::Wire(w) if w.code == "invalid_config"));

    // events are coalesced: at most about one per interval (150 ms) under continuous activity
    let mut n = 0;
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(1200) {
        traffic(a, 100).await;
        while let Ok(ev) = events.try_recv() {
            if matches!(ev, Event::StatsUpdated) {
                n += 1;
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!((1..=10).contains(&n), "stats_updated events in 1.2 s: {n}");

    // reset over IPC
    let _: serde_json::Value = c.call(Command::StatsReset).await.unwrap();
    let ov: StatsOverview = c.call(Command::StatsOverview).await.unwrap();
    assert!(
        ov.totals.exit_ips_seen <= 2,
        "reset empties the table (live probes may re-add their exits)"
    );
}

/// Daemon restart: what was recorded survives, and a clean shutdown flushes what was still queued.
#[tokio::test(flavor = "multi_thread")]
async fn data_survives_restart_and_shutdown_flushes() {
    let f = fx().await;
    let m = &f.env.mgr;
    let ids = make_started(m, 1).await;
    let a = ep_addr(m, &ids[0]).await;
    traffic(a, 7000).await;
    let want = overview_bytes(m);
    m.shutdown().await; // no explicit sync/flush before this
    let Fx { env, .. } = f;
    let env = reopen(env).await;
    let o = env.mgr.stats_overview().await.unwrap();
    assert_eq!((o.totals.bytes_in, o.totals.bytes_out), want);
    assert!(o.since.is_some());
    assert_eq!(o.totals.sessions, 1);
    env.mgr.shutdown().await;
}
