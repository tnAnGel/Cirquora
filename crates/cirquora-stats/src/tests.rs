use super::*;
use cirquora_storage::{ExitUpsert, HourlyDelta, StatsBatch, StatsCaps, Storage};
use std::net::IpAddr;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const T: i64 = 1_800_000_000; // fixed "now": a Friday in 2027
const DAY: i64 = 86_400;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn fast_cfg() -> StatsConfig {
    StatsConfig {
        flush_interval: Duration::from_millis(50),
        ..Default::default()
    }
}

async fn open() -> (TempDir, Storage) {
    let d = TempDir::new().unwrap();
    let st = Storage::open(d.path().join("c.db")).await.unwrap();
    (d, st)
}

async fn started(cfg: StatsConfig) -> (TempDir, Storage, Stats) {
    let (d, st) = open().await;
    let stats = Stats::start(st.clone(), StatsSettings::default(), cfg);
    (d, st, stats)
}

fn obs(r: &StatsRecorder, src: &str, addr: &str, ts: i64) {
    r.exit_observed(
        src,
        ip(addr),
        Some("de"),
        Some(24940),
        Some("Hetzner"),
        Some("Falkenstein"),
        Some(300),
        ts,
    );
}

#[tokio::test]
async fn migration_creates_tables_on_existing_v3_database() {
    let d = TempDir::new().unwrap();
    let path = d.path().join("c.db");
    {
        let st = Storage::open(&path).await.unwrap();
        let latest = st.schema_version().await.unwrap();
        assert!(
            latest >= 4,
            "the stats tables arrived with schema version 4"
        );
        st.close().await;
    }
    // Downgrade the bookkeeping to v3 to emulate a database created by the previous release.
    {
        use sqlx::{Connection, Executor};
        let mut c = sqlx::SqliteConnection::connect(&format!("sqlite://{}", path.display()))
            .await
            .unwrap();
        for t in [
            "exit_ip_stats",
            "exit_ip_hourly",
            "stats_hourly",
            "stats_endpoint_hourly",
            "stats_endpoint_names",
            "stats_latency_bins",
            "stats_meta",
            "stats_country_totals",
            "stats_asn_totals",
        ] {
            c.execute(sqlx::AssertSqlSafe(format!("DROP TABLE {t}")))
                .await
                .unwrap();
        }
        c.execute("DELETE FROM _sqlx_migrations WHERE version = 4")
            .await
            .unwrap();
        c.close().await.unwrap();
    }
    let st = Storage::open(&path).await.unwrap();
    assert!(st.schema_version().await.unwrap() >= 4);
    let store = StatsStore::new(st);
    let ov = store.overview().await.unwrap();
    assert_eq!(ov.totals, StatsTotals::default());
    assert_eq!(ov.since, None);
}

#[tokio::test]
async fn attribution_follows_the_current_exit() {
    let (_d, _st, stats) = started(fast_cfg()).await;
    let r = stats.recorder();
    let t = T;
    // Unknown exit: traffic is reported honestly as unattributed.
    r.traffic_delta("ep1", 100, 10, 1, t);
    // Probe measures exit A for ep1.
    obs(&r, "ep1", "185.220.101.1", t + 1);
    r.traffic_delta("ep1", 1000, 100, 2, t + 2);
    // ep2 has no exit yet.
    r.traffic_delta("ep2", 7, 3, 1, t + 2);
    // Identity change lands on B.
    r.identity_changed(
        "ep1",
        Some(ip("185.220.101.1")),
        Some(ip("185.220.101.2")),
        t + 3,
    );
    r.traffic_delta("ep1", 5000, 500, 1, t + 4);
    // Identity change with unknown landing: attribution cleared.
    r.identity_changed("ep1", Some(ip("185.220.101.2")), None, t + 5);
    r.traffic_delta("ep1", 40, 4, 1, t + 6);
    r.flush().await;
    let store = stats.store();
    let (rows, total) = store
        .exit_ips(ExitSort::Traffic, 10, 0, None)
        .await
        .unwrap();
    assert_eq!(total, 2);
    let b = &rows[0];
    assert_eq!(b.ip, ip("185.220.101.2"));
    assert_eq!((b.bytes_in, b.bytes_out, b.connections), (5000, 500, 1));
    assert_eq!(b.times_used, 1, "landing via identity change counts once");
    let a = &rows[1];
    assert_eq!((a.bytes_in, a.bytes_out, a.connections), (1000, 100, 2));
    assert_eq!(a.times_used, 1);
    assert_eq!(a.country.as_ref().unwrap().as_str(), "DE");
    let un = store.unattributed().await.unwrap();
    assert_eq!(
        (un.bytes_in, un.bytes_out, un.connections),
        (100 + 7 + 40, 10 + 3 + 4, 3)
    );
    // Totals include everything; per-IP + unattributed adds up exactly.
    let ov = store.overview().await.unwrap();
    assert_eq!(ov.totals.bytes_in, 1000 + 5000 + un.bytes_in);
    assert_eq!(ov.totals.identity_changes, 2);
    let ep = store
        .report_at(T + 100, StatsRange::Day, ExitSort::Traffic, 5, 0)
        .await
        .unwrap();
    assert_eq!(ep.top_endpoints[0].id, "ep1");
    assert_eq!(ep.top_endpoints[0].identity_changes, 2);
    stats.shutdown().await;
}

#[tokio::test]
async fn times_used_and_seconds_used() {
    let (_d, _st, stats) = started(fast_cfg()).await;
    let r = stats.recorder();
    obs(&r, "l1", "10.0.0.1", T);
    obs(&r, "l1", "10.0.0.1", T + 60);
    obs(&r, "l1", "10.0.0.1", T + 90);
    obs(&r, "l1", "10.0.0.2", T + 100);
    obs(&r, "l1", "10.0.0.1", T + 160); // back to the first exit: a new use
    obs(&r, "l1", "10.0.0.1", T + 160 + 5 * 3600); // gap capped at one hour
    r.flush().await;
    let (rows, _) = stats
        .store()
        .exit_ips(ExitSort::TimesUsed, 10, 0, None)
        .await
        .unwrap();
    let a = rows.iter().find(|e| e.ip == ip("10.0.0.1")).unwrap();
    assert_eq!(a.times_used, 2);
    assert_eq!(a.seconds_used, 60 + 30 + 3600);
    assert_eq!(a.first_seen, T);
    assert_eq!(a.last_seen, T + 160 + 5 * 3600);
    assert_eq!(stats.store().overview().await.unwrap().live_exit_ips, 1);
    stats.shutdown().await;
}

#[tokio::test]
async fn batching_by_event_count_without_timer() {
    let cfg = StatsConfig {
        flush_interval: Duration::from_secs(3600),
        flush_events: 5,
        ..Default::default()
    };
    let (_d, _st, stats) = started(cfg).await;
    let r = stats.recorder();
    for i in 0..4 {
        r.traffic_delta("e", 1, 1, 0, T + i);
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        stats.store().overview().await.unwrap().totals.bytes_in,
        0,
        "below threshold: still buffered"
    );
    r.traffic_delta("e", 1, 1, 0, T + 5);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if stats.store().overview().await.unwrap().totals.bytes_in == 5 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "batch was not written at the event threshold"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stats.shutdown().await;
}

#[tokio::test]
async fn overflow_drops_and_counts_never_blocks() {
    let cfg = StatsConfig {
        queue_capacity: 64,
        ..fast_cfg()
    };
    let (_d, _st, stats) = started(cfg).await;
    let r = stats.recorder();
    // Single-threaded runtime and no await: the writer cannot drain while we flood.
    let started_at = Instant::now();
    for i in 0..10_000 {
        r.traffic_delta("e", 1, 0, 0, T + i);
    }
    assert!(
        started_at.elapsed() < Duration::from_secs(1),
        "inputs must not block"
    );
    assert_eq!(r.dropped(), 10_000 - 64);
    r.flush().await;
    assert_eq!(stats.store().overview().await.unwrap().totals.bytes_in, 64);
    stats.shutdown().await;
}

#[tokio::test]
async fn toggle_disables_and_reenables_collection() {
    let (_d, _st, stats) = started(fast_cfg()).await;
    let r = stats.recorder();
    obs(&r, "e", "10.1.1.1", T);
    r.flush().await;
    stats
        .set_settings(StatsSettings {
            enabled: false,
            retention_days: 365,
        })
        .unwrap();
    assert!(!r.is_enabled());
    assert!(!stats.store().overview().await.unwrap().collecting);
    r.traffic_delta("e", 999, 999, 9, T + 1);
    r.probe(true, Some(10));
    r.session_started();
    r.flush().await;
    let t = stats.store().overview().await.unwrap().totals;
    assert_eq!((t.bytes_in, t.probes_ok, t.sessions), (0, 0, 0));
    assert_eq!(
        r.dropped(),
        0,
        "disabled inputs are discarded, not counted as overflow"
    );
    assert_eq!(
        stats.store().overview().await.unwrap().live_exit_ips,
        0,
        "attribution forgotten"
    );
    // Re-enable: attribution state is gone, so traffic is unattributed until the next probe.
    stats
        .set_settings(StatsSettings {
            enabled: true,
            retention_days: 365,
        })
        .unwrap();
    r.traffic_delta("e", 5, 5, 1, T + 2);
    r.flush().await;
    let un = stats.store().unattributed().await.unwrap();
    assert_eq!(un.bytes_in, 5);
    assert!(stats
        .set_settings(StatsSettings {
            enabled: true,
            retention_days: 3
        })
        .is_err());
    stats.shutdown().await;
}

#[tokio::test]
async fn shutdown_flushes_pending_events() {
    let cfg = StatsConfig {
        flush_interval: Duration::from_secs(3600),
        flush_events: 10_000,
        ..Default::default()
    };
    let (_d, st, stats) = started(cfg).await;
    let r = stats.recorder();
    obs(&r, "e", "10.2.2.2", T);
    r.traffic_delta("e", 42, 1, 1, T + 1);
    r.session_started();
    r.engine_ready_secs(77);
    r.duplicate_unresolved();
    r.network_info(NetworkInfo {
        relays_known: Some(8000),
        exit_relays_known: Some(2000),
        exit_countries_known: Some(70),
        taken_at: Some(T),
    });
    stats.shutdown().await;
    let ov = StatsStore::new(st).overview().await.unwrap();
    assert_eq!(ov.totals.bytes_in, 42);
    assert_eq!(ov.totals.sessions, 1);
    assert_eq!(ov.totals.engine_uptime_secs, 77);
    assert_eq!(ov.totals.duplicate_unresolved, 1);
    assert_eq!(ov.network.exit_relays_known, Some(2000));
    assert_eq!(ov.totals.exit_ips_seen, 1);
    assert!(
        ov.since.is_some_and(|s| s <= T),
        "since = earliest event (scalar events use the real clock)"
    );
}

#[tokio::test]
async fn probes_and_latency_tiers() {
    let (_d, _st, stats) = started(fast_cfg()).await;
    let r = stats.recorder();
    for ms in [10, 350, 351, 800, 801, 5000] {
        r.probe(true, Some(ms));
    }
    r.probe(false, None);
    r.probe(true, None); // ok without latency: counted as ok, not in the histogram
    r.flush().await;
    let rep = stats
        .store()
        .report(StatsRange::Day, ExitSort::Traffic, 5)
        .await
        .unwrap();
    assert_eq!(rep.latency.bounds, vec![350, 800]);
    assert_eq!(rep.latency.counts, vec![2, 2, 2]);
    assert_eq!(rep.overview.totals.probes_ok, 7);
    assert_eq!(rep.overview.totals.probes_failed, 1);
    stats.shutdown().await;
}

#[tokio::test]
async fn concurrent_writers_lose_nothing() {
    let (_d, _st, stats) = started(fast_cfg()).await;
    let mut hs = vec![];
    for w in 0..8 {
        let r = stats.recorder();
        hs.push(tokio::spawn(async move {
            let src = format!("ep{w}");
            obs(&r, &src, &format!("10.9.0.{w}"), T);
            for i in 0..500 {
                r.traffic_delta(&src, 2, 1, 1, T + i);
                if i % 50 == 0 {
                    tokio::task::yield_now().await;
                }
            }
        }));
    }
    for h in hs {
        h.await.unwrap();
    }
    stats.recorder().flush().await;
    let ov = stats.store().overview().await.unwrap();
    if stats.recorder().dropped() == 0 {
        assert_eq!(ov.totals.bytes_in, 8 * 500 * 2);
        assert_eq!(ov.totals.connections, 8 * 500);
        let (rows, total) = stats
            .store()
            .exit_ips(ExitSort::Traffic, 20, 0, None)
            .await
            .unwrap();
        assert_eq!(total, 8);
        assert!(rows.iter().all(|r| r.bytes_in == 1000));
    }
    stats.shutdown().await;
}

#[allow(clippy::too_many_arguments)]
fn exit(
    ipv: &str,
    country: &str,
    asn: u32,
    first: i64,
    last: i64,
    bi: u64,
    bo: u64,
    times: u64,
) -> ExitUpsert {
    ExitUpsert {
        ip: Some(ip(ipv)),
        country: Some(country.into()),
        asn: Some(asn),
        asn_org: Some(format!("Org{asn}")),
        city: None,
        first_seen: first,
        last_seen: last,
        times_used: times,
        seconds_used: times * 10,
        bytes_in: bi,
        bytes_out: bo,
        connections: 1,
        latency_ms: None,
    }
}

#[tokio::test]
async fn retention_prune_and_caps() {
    let (_d, st) = open().await;
    let old = T - 400 * DAY;
    let mut b = StatsBatch::default();
    b.exits
        .push(exit("1.1.1.1", "US", 13335, old, old + 10, 10, 10, 1));
    b.exits
        .push(exit("2.2.2.2", "DE", 24940, T - DAY, T - DAY, 20, 20, 1));
    b.exit_hourly.push(cirquora_storage::ExitHourlyDelta {
        ip: ip("1.1.1.1"),
        bucket_hour: old / 3600,
        bytes_in: 10,
        bytes_out: 10,
        connections: 1,
        times_used: 1,
        seconds_used: 1,
    });
    b.hourly.push((
        old / 3600,
        HourlyDelta {
            bytes_in: 10,
            ..Default::default()
        },
    ));
    b.hourly.push((
        (T - DAY) / 3600,
        HourlyDelta {
            bytes_in: 20,
            ..Default::default()
        },
    ));
    b.latency.push((old / DAY, 0, 3));
    b.min_ts = Some(old);
    st.stats_apply(&b).await.unwrap();
    let store = StatsStore::new(st.clone());
    assert_eq!(store.overview().await.unwrap().totals.exit_ips_seen, 2);

    let rep = st.stats_prune(365, T, StatsCaps::default()).await.unwrap();
    assert_eq!(rep.exit_ips, 1);
    assert_eq!(rep.hourly_rows, 2);
    let ov = store.overview().await.unwrap();
    assert_eq!(ov.totals.exit_ips_seen, 1);
    assert_eq!(ov.totals.bytes_in, 20);
    assert_eq!(
        ov.since,
        Some(T - 365 * DAY),
        "since moves up to the retention edge"
    );

    // Row caps: keep the newest.
    let mut b = StatsBatch::default();
    for i in 0..50 {
        b.exits.push(exit(
            &format!("9.9.9.{i}"),
            "NL",
            1,
            T - 1000 + i,
            T - 1000 + i,
            1,
            1,
            1,
        ));
        b.exit_hourly.push(cirquora_storage::ExitHourlyDelta {
            ip: ip(&format!("9.9.9.{i}")),
            bucket_hour: (T - 1000) / 3600 - 100 + i,
            bytes_in: 1,
            bytes_out: 1,
            connections: 0,
            times_used: 0,
            seconds_used: 0,
        });
    }
    st.stats_apply(&b).await.unwrap();
    st.stats_prune(
        365,
        T,
        StatsCaps {
            max_exit_ips: 10,
            max_exit_hourly: 20,
        },
    )
    .await
    .unwrap();
    let (rows, total) = store
        .exit_ips(ExitSort::LastSeen, 100, 0, None)
        .await
        .unwrap();
    assert_eq!(total, 10);
    assert_eq!(rows.len(), 10);
    assert_eq!(rows[0].ip, ip("9.9.9.49"));
}

#[tokio::test]
async fn report_series_buckets_and_shares() {
    let (_d, st) = open().await;
    let mut b = StatsBatch::default();
    // Three days of traffic, one exit in DE (AS1), one in US (AS2).
    b.exits
        .push(exit("5.5.5.5", "DE", 1, T - 3 * DAY, T, 3000, 300, 3));
    b.exits
        .push(exit("6.6.6.6", "US", 2, T - 2 * DAY, T, 1000, 100, 1));
    for (addr, d, bi) in [
        ("5.5.5.5", 3, 1000u64),
        ("5.5.5.5", 1, 2000),
        ("6.6.6.6", 2, 1000),
    ] {
        b.exit_hourly.push(cirquora_storage::ExitHourlyDelta {
            ip: ip(addr),
            bucket_hour: (T - d * DAY) / 3600,
            bytes_in: bi,
            bytes_out: bi / 10,
            connections: 1,
            times_used: 1,
            seconds_used: 10,
        });
        b.hourly.push((
            (T - d * DAY) / 3600,
            HourlyDelta {
                bytes_in: bi,
                bytes_out: bi / 10,
                connections: 1,
                identity_changes: 2,
                duplicate_unresolved: 1,
                ..Default::default()
            },
        ));
    }
    b.min_ts = Some(T - 3 * DAY);
    st.stats_apply(&b).await.unwrap();
    let store = StatsStore::new(st);

    let day = store
        .report_at(T, StatsRange::Day, ExitSort::Traffic, 20, 0)
        .await
        .unwrap();
    assert_eq!(day.series.bucket_secs, 3600);
    assert_eq!(day.series.points.len(), 24);
    assert_eq!(day.overview.totals.bytes_in, 0, "nothing in the last 24h");
    assert_eq!(day.uniqueness_success_rate, None);

    let week = store
        .report_at(T, StatsRange::Week, ExitSort::Traffic, 20, 0)
        .await
        .unwrap();
    assert_eq!(week.series.bucket_secs, 6 * 3600);
    assert!((28..=29).contains(&week.series.points.len()));
    assert_eq!(week.overview.totals.bytes_in, 4000);
    assert_eq!(
        week.series.points.iter().map(|p| p.bytes_in).sum::<u64>(),
        4000
    );
    assert_eq!(
        week.series
            .points
            .iter()
            .map(|p| p.identity_changes)
            .sum::<u64>(),
        6
    );
    assert_eq!(week.top_exits[0].ip, ip("5.5.5.5"));
    assert_eq!(week.top_exits[0].bytes_in, 3000);
    assert_eq!(week.countries.len(), 2);
    assert_eq!(week.countries[0].country.as_str(), "DE");
    assert_eq!(week.countries[0].bytes_in, 3000);
    assert_eq!(week.asns[0].asn, 1);
    assert_eq!(week.asns[0].org.as_deref(), Some("Org1"));
    assert_eq!(week.overview.totals.countries_seen, 2);
    assert_eq!(week.overview.totals.asns_seen, 2);
    assert_eq!(week.overview.totals.exit_ips_seen, 2);
    // 3 duplicates out of 6 changes.
    assert_eq!(week.uniqueness_success_rate, Some(0.5));
    // Heatmap totals equal series totals.
    let heat: u64 = week.heatmap.bytes.iter().flatten().sum();
    assert_eq!(heat, 4400);
    assert_eq!(week.heatmap.bytes.len(), 7);
    assert!(week.heatmap.bytes.iter().all(|r| r.len() == 24));

    let month = store
        .report_at(T, StatsRange::Month, ExitSort::TimesUsed, 20, 0)
        .await
        .unwrap();
    assert_eq!(month.series.bucket_secs, DAY as u64);
    assert_eq!(month.series.points.len(), 30);
    let year = store
        .report_at(T, StatsRange::Year, ExitSort::LastSeen, 20, 0)
        .await
        .unwrap();
    assert_eq!(year.series.bucket_secs, 7 * DAY as u64);
    assert_eq!(year.series.points.len(), 52);
    // Weeks start on Monday (1970-01-05 was a Monday: epoch weeks shifted by 3 days).
    assert_eq!((year.series.points[0].ts / DAY + 3).rem_euclid(7), 0);
    let all = store
        .report_at(T, StatsRange::All, ExitSort::Traffic, 20, 0)
        .await
        .unwrap();
    assert_eq!(
        all.series.points.iter().map(|p| p.bytes_in).sum::<u64>(),
        4000
    );
    assert!(
        all.series.points.len() <= 2,
        "three days span at most two calendar months"
    );
    assert_eq!(all.overview.since, Some(T - 3 * DAY));
}

#[tokio::test]
async fn heatmap_uses_tz_offset() {
    let (_d, st) = open().await;
    // 2027-01-15 (Friday) 23:00 UTC.
    let ts = 1_799_967_600i64;
    let mut b = StatsBatch::default();
    b.hourly.push((
        ts / 3600,
        HourlyDelta {
            bytes_in: 100,
            ..Default::default()
        },
    ));
    st.stats_apply(&b).await.unwrap();
    let store = StatsStore::new(st);
    let utc = store
        .report_at(ts + 60, StatsRange::Day, ExitSort::Traffic, 5, 0)
        .await
        .unwrap();
    let plus3 = store
        .report_at(ts + 60, StatsRange::Day, ExitSort::Traffic, 5, 3 * 3600)
        .await
        .unwrap();
    let find = |h: &cirquora_core::Heatmap| {
        let mut v = vec![];
        for (d, row) in h.bytes.iter().enumerate() {
            for (hh, b) in row.iter().enumerate() {
                if *b > 0 {
                    v.push((d, hh));
                }
            }
        }
        v
    };
    let (d, h) = find(&utc.heatmap)[0];
    assert_eq!(h, ((ts % DAY) / 3600) as usize);
    let (d2, h2) = find(&plus3.heatmap)[0];
    assert_eq!(h2, (h + 3) % 24);
    assert_eq!(
        d2,
        (d + 1) % 7,
        "+3h crosses midnight into the next weekday"
    );
    // 1970-01-01 was Thursday = 3 (Monday = 0).
    assert_eq!(((ts / DAY + 3) % 7) as usize, d);
}

#[tokio::test]
async fn exit_table_pagination_and_search() {
    let (_d, st) = open().await;
    let mut b = StatsBatch::default();
    for i in 0..250u32 {
        let mut e = exit(
            &format!("10.0.{}.{}", i / 100, i % 100),
            if i % 2 == 0 { "DE" } else { "FR" },
            100 + i % 5,
            T - 1000 + i64::from(i),
            T,
            u64::from(i) * 10,
            0,
            1,
        );
        if i == 7 {
            e.asn_org = Some("100%_weird\\org".into());
        }
        b.exits.push(e);
    }
    st.stats_apply(&b).await.unwrap();
    let store = StatsStore::new(st);
    let (p1, total) = store
        .exit_ips(ExitSort::Traffic, 100, 0, None)
        .await
        .unwrap();
    assert_eq!(total, 250);
    assert_eq!(p1.len(), 100);
    assert_eq!(p1[0].bytes_in, 2490);
    let (p3, _) = store
        .exit_ips(ExitSort::Traffic, 100, 200, None)
        .await
        .unwrap();
    assert_eq!(p3.len(), 50);
    assert!(p1.windows(2).all(|w| w[0].bytes_in >= w[1].bytes_in));
    let (s, n) = store
        .exit_ips(ExitSort::Traffic, 500, 0, Some("10.0.2."))
        .await
        .unwrap();
    assert_eq!((s.len(), n), (50, 50));
    let (s, _) = store
        .exit_ips(ExitSort::Traffic, 500, 0, Some("fr"))
        .await
        .unwrap();
    assert_eq!(s.len(), 125);
    let (s, _) = store
        .exit_ips(ExitSort::Traffic, 500, 0, Some("AS100"))
        .await
        .unwrap();
    assert_eq!(s.len(), 50);
    let (s, _) = store
        .exit_ips(ExitSort::Traffic, 500, 0, Some("100%_w"))
        .await
        .unwrap();
    assert_eq!(s.len(), 1, "LIKE wildcards are escaped");
    let (s, n) = store
        .exit_ips(
            ExitSort::Traffic,
            500,
            0,
            Some("zzzz'; DROP TABLE exit_ip_stats;--"),
        )
        .await
        .unwrap();
    assert_eq!((s.len(), n), (0, 0));
    assert_eq!(
        store
            .exit_ips(ExitSort::Traffic, 1, 0, None)
            .await
            .unwrap()
            .1,
        250
    );
}

const ALLOWED_COLUMNS: &[&str] = &[
    "ip",
    "country",
    "asn",
    "asn_org",
    "city",
    "first_seen",
    "last_seen",
    "times_used",
    "seconds_used",
    "bytes_in",
    "bytes_out",
    "connections",
    "last_latency_ms",
    "bucket_hour",
    "identity_changes",
    "new_exit_ips",
    "probes_ok",
    "probes_failed",
    "duplicate_unresolved",
    "endpoint_id",
    "name",
    "updated",
    "bucket_day",
    "bin",
    "count",
    "key",
    "value",
    "exit_ips",
    "org",
];

#[tokio::test]
async fn privacy_schema_and_exports_have_no_destination_or_client_fields() {
    let (_d, st, stats) = started(fast_cfg()).await;
    // Schema: every column of every statistics table is on the allow-list.
    let tables: Vec<String> = {
        use sqlx::Row;
        let p = sqlx::SqlitePool::connect(&format!("sqlite://{}", st.path().display()))
            .await
            .unwrap();
        let t: Vec<String> = sqlx::query("SELECT name FROM sqlite_master WHERE type='table' AND (name LIKE 'exit_ip_%' OR name LIKE 'stats_%')")
            .fetch_all(&p).await.unwrap().iter().map(|r| r.get(0)).collect();
        for tb in &t {
            let q = format!("SELECT name FROM pragma_table_info('{tb}')");
            let cols: Vec<String> = sqlx::query(sqlx::AssertSqlSafe(q))
                .fetch_all(&p)
                .await
                .unwrap()
                .iter()
                .map(|r| r.get(0))
                .collect();
            assert!(!cols.is_empty(), "{tb}");
            for c in cols {
                assert!(
                    ALLOWED_COLUMNS.contains(&c.as_str()),
                    "unexpected column {tb}.{c}"
                );
                for bad in [
                    "host", "domain", "url", "dest", "client", "peer", "remote", "src", "target",
                    "sni", "addr",
                ] {
                    assert!(
                        !c.contains(bad),
                        "{tb}.{c} looks like a destination/client field"
                    );
                }
            }
        }
        p.close().await;
        t
    };
    assert_eq!(tables.len(), 9);
    // Exports: only the same keys.
    let r = stats.recorder();
    obs(&r, "e", "203.0.113.9", T);
    r.traffic_delta("e", 5, 6, 1, T + 1);
    r.flush().await;
    let json: serde_json::Value =
        serde_json::from_slice(&stats.store().export(ExportFormat::Json).await.unwrap()).unwrap();
    fn keys(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, v) in m {
                    out.push(k.clone());
                    keys(v, out);
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| keys(x, out)),
            _ => {}
        }
    }
    let mut ks = vec![];
    keys(&json, &mut ks);
    let allowed_export = [
        "format",
        "version",
        "generated_at",
        "since",
        "totals",
        "network",
        "unattributed",
        "hourly",
        "exit_ips",
        "bytes_in",
        "bytes_out",
        "connections",
        "sessions",
        "engine_uptime_secs",
        "identity_changes",
        "probes_ok",
        "probes_failed",
        "exit_ips_seen",
        "countries_seen",
        "asns_seen",
        "duplicate_unresolved",
        "relays_known",
        "exit_relays_known",
        "exit_countries_known",
        "taken_at",
        "hour_start",
        "new_exit_ips",
        "ip",
        "country",
        "asn",
        "asn_org",
        "city",
        "first_seen",
        "last_seen",
        "times_used",
        "seconds_used",
    ];
    for k in &ks {
        assert!(
            allowed_export.contains(&k.as_str()),
            "unexpected export key {k}"
        );
    }
    assert_eq!(json["exit_ips"][0]["ip"], "203.0.113.9");
    let csv = String::from_utf8(stats.store().export(ExportFormat::Csv).await.unwrap()).unwrap();
    assert_eq!(csv.lines().next().unwrap(), "ip,country,asn,asn_org,city,first_seen,last_seen,times_used,seconds_used,bytes_in,bytes_out,connections");
    assert_eq!(csv.lines().count(), 2);
    stats.shutdown().await;
}

#[tokio::test]
async fn csv_neutralises_formula_injection_and_quotes() {
    let (_d, st) = open().await;
    let mut b = StatsBatch::default();
    let mut e = exit("7.7.7.7", "DE", 5, T, T, 1, 1, 1);
    e.asn_org = Some("=HYPERLINK(\"x\")".into());
    e.city = Some("A,\"B\"".into());
    b.exits.push(e);
    st.stats_apply(&b).await.unwrap();
    let csv =
        String::from_utf8(StatsStore::new(st).export(ExportFormat::Csv).await.unwrap()).unwrap();
    assert!(csv.contains("\"'=HYPERLINK(\"\"x\"\")\""), "{csv}");
    assert!(csv.contains("\"A,\"\"B\"\"\""));
}

#[tokio::test]
async fn reset_clears_everything_and_db_size_reports() {
    let (_d, st, stats) = started(fast_cfg()).await;
    let r = stats.recorder();
    obs(&r, "e", "8.8.8.8", T);
    r.traffic_delta("e", 5, 6, 1, T + 1);
    r.session_started();
    r.flush().await;
    let store = stats.store();
    assert!(store.db_size().await.unwrap() > 0);
    store.reset().await.unwrap();
    let ov = store.overview().await.unwrap();
    assert_eq!(ov.totals, StatsTotals::default());
    assert_eq!(ov.since, None);
    assert_eq!(
        store
            .exit_ips(ExitSort::Traffic, 10, 0, None)
            .await
            .unwrap()
            .1,
        0
    );
    // Collection continues after reset.
    r.traffic_delta("e", 1, 1, 1, T + 9);
    r.flush().await;
    assert_eq!(store.overview().await.unwrap().totals.bytes_in, 1);
    stats.shutdown().await;
    drop(st);
}

#[tokio::test]
async fn deleted_endpoint_keeps_its_name_snapshot() {
    use cirquora_core::{Protocol, ProxyConfig};
    let (_d, st, stats) = started(fast_cfg()).await;
    let mut p = ProxyConfig::new("Work proxy", 19050, Protocol::Socks5);
    p.name = "Work proxy".into();
    let id = p.id.clone();
    st.create_proxy(&p).await.unwrap();
    let r = stats.recorder();
    r.traffic_delta(id.as_str(), 10, 10, 1, T);
    r.flush().await;
    let name = |rep: &StatsReport| rep.top_endpoints[0].name.clone();
    let rep = stats
        .store()
        .report_at(T + 10, StatsRange::Week, ExitSort::Traffic, 5, 0)
        .await
        .unwrap();
    assert_eq!(name(&rep), "Work proxy");
    st.delete_proxy(&id).await.unwrap();
    let rep = stats
        .store()
        .report_at(T + 10, StatsRange::Week, ExitSort::Traffic, 5, 0)
        .await
        .unwrap();
    assert_eq!(name(&rep), "Work proxy", "snapshot survives deletion");
    // A lane id that never was an endpoint falls back to the id.
    r.traffic_delta("lane-3", 1, 1, 1, T);
    r.flush().await;
    let rep = stats
        .store()
        .report_at(T + 10, StatsRange::Week, ExitSort::Traffic, 5, 0)
        .await
        .unwrap();
    assert!(rep.top_endpoints.iter().any(|e| e.name == "lane-3"));
    stats.shutdown().await;
}

#[tokio::test]
async fn million_exit_ips_performance() {
    // Seeding 1M rows takes ~20 s: runs in release builds (`cargo test --release -p cirquora-stats`)
    // or when STATS_PERF=1; thresholds are asserted only in release (SQLite is built -O0 in debug).
    if cfg!(debug_assertions) && std::env::var("STATS_PERF").is_err() {
        return;
    }
    let (_d, st) = open().await;
    let n: i64 = 1_000_000;
    {
        let p = sqlx::SqlitePool::connect(&format!("sqlite://{}", st.path().display()))
            .await
            .unwrap();
        let t0 = Instant::now();
        // Synthetic exits: ip text from the counter, 150 countries, 30k ASNs.
        sqlx::query(
            "WITH RECURSIVE c(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM c WHERE i < ?1 - 1)
             INSERT INTO exit_ip_stats(ip,country,asn,asn_org,city,first_seen,last_seen,times_used,seconds_used,bytes_in,bytes_out,connections)
             SELECT '10.' || (i / 65536) || '.' || ((i / 256) % 256) || '.' || (i % 256),
                    char(65 + (i % 150) / 26, 65 + (i % 150) % 26), 1 + (i * 7919) % 30000, 'Org ' || (i % 30000), NULL,
                    ?2 - (i % 300) * 86400, ?2 - (i % 100) * 60, 1 + i % 9, (i * 31) % 5000, (i * 104729) % 10000000, (i * 7) % 100000, 1 + i % 20
             FROM c",
        )
        .bind(n)
        .bind(T)
        .execute(&p)
        .await
        .unwrap();
        // 300k per-IP-hour rows and a year of hourly rows.
        sqlx::query(
            "WITH RECURSIVE c(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM c WHERE i < 200000 - 1)
             INSERT INTO exit_ip_hourly(ip,bucket_hour,bytes_in,bytes_out,connections,times_used,seconds_used)
             SELECT '10.' || ((i * 3) / 65536) || '.' || (((i * 3) / 256) % 256) || '.' || ((i * 3) % 256),
                    ?1 / 3600 - (i % 8760), (i * 97) % 100000, (i * 13) % 10000, 1, 1, 60 FROM c",
        )
        .bind(T)
        .execute(&p)
        .await
        .unwrap();
        sqlx::query(
            "WITH RECURSIVE c(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM c WHERE i < 8760 - 1)
             INSERT INTO stats_hourly(bucket_hour,bytes_in,bytes_out,connections,identity_changes,new_exit_ips,probes_ok,probes_failed)
             SELECT ?1 / 3600 - i, (i * 977) % 1000000, (i * 31) % 100000, i % 50, i % 7, i % 11, 5, i % 3 FROM c",
        )
        .bind(T)
        .execute(&p)
        .await
        .unwrap();
        sqlx::query("INSERT INTO stats_country_totals SELECT country, COUNT(*), SUM(times_used), SUM(bytes_in), SUM(bytes_out) FROM exit_ip_stats GROUP BY country")
            .execute(&p).await.unwrap();
        sqlx::query("INSERT INTO stats_asn_totals SELECT asn, MAX(asn_org), COUNT(*), SUM(times_used), SUM(bytes_in), SUM(bytes_out) FROM exit_ip_stats GROUP BY asn")
            .execute(&p).await.unwrap();
        sqlx::query("INSERT INTO stats_meta(key,value) VALUES('exit_ip_count', ?1), ('since', ?2)")
            .bind(n.to_string())
            .bind((T - 365 * DAY).to_string())
            .execute(&p)
            .await
            .unwrap();
        sqlx::query("UPDATE exit_ip_hourly SET country = (SELECT country FROM exit_ip_stats s WHERE s.ip = exit_ip_hourly.ip), asn = (SELECT asn FROM exit_ip_stats s WHERE s.ip = exit_ip_hourly.ip)")
            .execute(&p)
            .await
            .unwrap();
        sqlx::query("ANALYZE").execute(&p).await.unwrap();
        println!("PERF seed 1M rows: {:?}", t0.elapsed());
        p.close().await;
    }
    let store = StatsStore::new(st);
    let slack: f64 = std::env::var("STATS_PERF_SLACK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2.0);
    let mut worst_report = Duration::ZERO;
    for range in [
        StatsRange::Day,
        StatsRange::Week,
        StatsRange::Month,
        StatsRange::Year,
        StatsRange::All,
    ] {
        for sort in [ExitSort::Traffic, ExitSort::LastSeen] {
            let t0 = Instant::now();
            let rep = store.report_at(T, range, sort, 20, 0).await.unwrap();
            let el = t0.elapsed();
            println!(
                "PERF report {range:?}/{sort:?}: {el:?} (exits={}, countries={}, asns={})",
                rep.overview.totals.exit_ips_seen,
                rep.countries.len(),
                rep.asns.len()
            );
            worst_report = worst_report.max(el);
        }
    }
    let mut worst_page = Duration::ZERO;
    for (sort, off, search) in [
        (ExitSort::Traffic, 0u32, None),
        (ExitSort::TimesUsed, 500_000, None),
        (ExitSort::LastSeen, 999_900, None),
        (ExitSort::Traffic, 0, Some("10.5.")),
    ] {
        let t0 = Instant::now();
        let (rows, total) = store.exit_ips(sort, 100, off, search).await.unwrap();
        let el = t0.elapsed();
        println!(
            "PERF page {sort:?} off={off} search={search:?}: {el:?} (rows={}, total={total})",
            rows.len()
        );
        if search.is_none() && off <= 100_000 {
            worst_page = worst_page.max(el);
        }
    }
    println!("PERF worst report {worst_report:?}, worst unsearched page {worst_page:?}");
    assert!(
        worst_report.as_secs_f64() < 0.2 * slack,
        "report too slow: {worst_report:?}"
    );
    assert!(
        worst_page.as_secs_f64() < 0.05 * slack,
        "table page too slow: {worst_page:?}"
    );
}
