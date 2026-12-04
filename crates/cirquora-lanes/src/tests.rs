//! Tests with `MockEngine` (through the per-lane `FaultEngine`). All run on a paused clock:
//! simulated minutes cost milliseconds.

use crate::testkit::FaultEngine;
use crate::*;
use cirquora_core::{CountryCode, DispatchPolicy, HealthState, SystemSettings, SystemStatus};
use cirquora_engine::{IsolationKey, TargetAddr, TorEngine};
use cirquora_health::{IntervalConfig, PassiveConfig};
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

fn settings(n: u8) -> SystemSettings {
    SystemSettings {
        lanes: n,
        ..Default::default()
    }
}

async fn start_with(n: u8, tuning: LaneTuning) -> (Arc<FaultEngine>, LanePool) {
    start_settings(settings(n), tuning).await
}

async fn start_settings(s: SystemSettings, tuning: LaneTuning) -> (Arc<FaultEngine>, LanePool) {
    let engine = FaultEngine::new();
    let pool = LanePool::start(engine.clone() as Arc<dyn TorEngine>, &s, tuning)
        .await
        .unwrap();
    (engine, pool)
}

async fn start(n: u8) -> (Arc<FaultEngine>, LanePool) {
    let (e, p) = start_with(n, LaneTuning::default()).await;
    assert!(p.wait_alive(n as usize, Duration::from_secs(120)).await);
    (e, p)
}

/// Poll `f` on the (paused) clock until true; panics after `secs` simulated seconds.
async fn until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn lane_ip(pool: &LanePool, lane: usize) -> Option<IpAddr> {
    pool.status().lanes[lane].exit.as_ref().and_then(|e| e.ip)
}

fn echo_target() -> TargetAddr {
    TargetAddr::Domain("echo.test".into(), 443)
}

fn drain(rx: &mut tokio::sync::mpsc::Receiver<LaneEvent>) -> Vec<LaneEvent> {
    let mut v = vec![];
    while let Ok(e) = rx.try_recv() {
        v.push(e);
    }
    v
}

#[tokio::test(start_paused = true)]
async fn lanes_come_up_8_12_22() {
    for n in [8u8, 12, 22] {
        let (_e, pool) = start(n).await;
        let s = pool.status();
        assert_eq!(s.lanes_total, n);
        assert_eq!(s.lanes_alive, n);
        assert!(!s.all_dead);
        assert!(s
            .lanes
            .iter()
            .all(|l| l.state == HealthState::Healthy && l.last_ok.is_some()));
        let ips: HashSet<_> = s.lanes.iter().filter_map(|l| l.exit.as_ref()?.ip).collect();
        assert_eq!(ips.len(), n as usize, "distinct exits");
        assert_eq!(s.duplicate_exits, 0);
        assert!(s.median_latency_ms.is_some());
        assert!(!s.exit_countries.is_empty());
        pool.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn lane_count_outside_8_22_is_rejected() {
    for n in [0u8, 7, 23, 255] {
        let engine = FaultEngine::new();
        let r = LanePool::start(
            engine as Arc<dyn TorEngine>,
            &settings(n),
            LaneTuning::default(),
        )
        .await;
        assert!(r.is_err(), "{n}");
    }
}

#[tokio::test(start_paused = true)]
async fn startup_parallelism_is_bounded() {
    let t = LaneTuning {
        startup_parallel: 5,
        interval: IntervalConfig {
            fast: Duration::from_secs(3600),
            normal: Duration::from_secs(3600),
            max: Duration::from_secs(3600),
            growth: 1.0,
            jitter_ratio: 0.0,
        },
        ..LaneTuning::default()
    };
    let engine = FaultEngine::new();
    engine.set_probe_delay(Duration::from_millis(100));
    let pool = LanePool::start(engine.clone() as Arc<dyn TorEngine>, &settings(22), t)
        .await
        .unwrap();
    assert!(pool.wait_alive(22, Duration::from_secs(60)).await);
    let max = engine.max_inflight.load(Ordering::SeqCst);
    assert!((2..=5).contains(&max), "max in flight {max}");
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn killed_lane_is_replaced_with_a_new_identity() {
    let (engine, pool) = start(8).await;
    let mut ev = pool.take_events().unwrap();
    let before: Vec<_> = (0..8).map(|i| lane_ip(&pool, i)).collect();
    engine.kill(3);
    until("lane 3 declared dead", 120, || {
        pool.status().lanes[3].state != HealthState::Healthy
    })
    .await;
    until("lane 3 replaced", 300, || {
        let l = &pool.status().lanes[3];
        l.state == HealthState::Healthy && l.exit.as_ref().and_then(|e| e.ip) != before[3]
    })
    .await;
    let after: Vec<_> = (0..8).map(|i| lane_ip(&pool, i)).collect();
    for i in (0..8).filter(|i| *i != 3) {
        assert_eq!(before[i], after[i], "lane {i} untouched");
    }
    let events = drain(&mut ev);
    let died = events
        .iter()
        .position(|e| e.lane == 3 && matches!(e.kind, LaneEventKind::Died { .. }))
        .expect("Died event");
    let up = events
        .iter()
        .position(|e| {
            e.lane == 3
                && matches!(
                    e.kind,
                    LaneEventKind::Up {
                        replacement: true,
                        ..
                    }
                )
        })
        .expect("replacement Up event");
    assert!(died < up);
    assert_eq!(pool.status().lanes_alive, 8);
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn all_dead_gives_no_lane_signal_and_recovers() {
    let (engine, pool) = start(8).await;
    let mut dead = pool.all_dead();
    assert!(!*dead.borrow());
    engine.fail_all(true);
    until("all dead signal", 300, || *dead.borrow_and_update()).await;
    let s = pool.status();
    assert_eq!(s.lanes_alive, 0);
    assert!(s.all_dead);
    assert!(s.median_latency_ms.is_none() && s.exit_countries.is_empty());
    for _ in 0..50 {
        assert_eq!(pool.pick(&FlowKey::new("a.test", 443)).err(), Some(NoLane));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    engine.fail_all(false);
    until("lanes recover", 900, || pool.status().lanes_alive == 8).await;
    until("signal cleared", 5, || !*dead.borrow_and_update()).await;
    assert!(pool.pick(&FlowKey::new("a.test", 443)).is_ok());
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn all_dead_is_false_while_first_start_is_still_running() {
    let t = LaneTuning::default();
    let engine = FaultEngine::new();
    engine.set_probe_delay(Duration::from_secs(5));
    let pool = LanePool::start(engine as Arc<dyn TorEngine>, &settings(8), t)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let s = pool.status();
    assert_eq!(s.lanes_alive, 0);
    assert!(!s.all_dead, "still starting is not dead");
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn failing_everything_is_rate_limited_and_lanes_rest_in_failed() {
    let t = LaneTuning {
        backoff: cirquora_health::Backoff {
            base: Duration::from_secs(1),
            max: Duration::from_secs(60),
            max_attempts: 3,
        },
        failed_retry: Duration::from_secs(1000),
        ..LaneTuning::default()
    };
    let engine = FaultEngine::new();
    engine.fail_all(true);
    let pool = LanePool::start(engine.clone() as Arc<dyn TorEngine>, &settings(8), t)
        .await
        .unwrap();
    until("every lane Failed", 600, || {
        pool.status()
            .lanes
            .iter()
            .all(|l| l.state == HealthState::Failed)
    })
    .await;
    let n = engine.probes.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(500)).await;
    assert_eq!(
        engine.probes.load(Ordering::SeqCst),
        n,
        "no attempts while resting"
    );
    assert!(pool.status().all_dead);
    // An explicit refresh cuts the rest short; with the engine fixed the lane comes back.
    engine.fail_all(false);
    pool.refresh(&[2]).unwrap();
    until("lane 2 back", 120, || {
        pool.status().lanes[2].state.is_serving()
    })
    .await;
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn permanent_failure_has_bounded_attempt_rate() {
    let engine = FaultEngine::new();
    engine.fail_all(true);
    let pool = LanePool::start(
        engine.clone() as Arc<dyn TorEngine>,
        &settings(8),
        LaneTuning::default(),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_secs(1800)).await;
    let n = engine.probes.load(Ordering::SeqCst);
    // 8 lanes, 30 simulated minutes: a loop without backoff would be thousands.
    assert!(n < 400, "{n} attempts in 30 min");
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn scripted_collision_converges_to_unique_exits() {
    let engine = FaultEngine::new();
    let x = ip("198.51.100.1");
    engine.script_lane(0, &[x, ip("198.51.100.10")]);
    engine.script_lane(1, &[x, ip("198.51.100.11")]);
    let pool = LanePool::start(
        engine.clone() as Arc<dyn TorEngine>,
        &settings(8),
        LaneTuning::default(),
    )
    .await
    .unwrap();
    assert!(pool.wait_alive(8, Duration::from_secs(60)).await);
    let s = pool.status();
    let ips: HashSet<_> = s.lanes.iter().filter_map(|l| l.exit.as_ref()?.ip).collect();
    assert_eq!(ips.len(), 8, "all exits distinct");
    assert_eq!(s.duplicate_exits, 0);
    let holders = [0usize, 1]
        .iter()
        .filter(|i| lane_ip(&pool, **i) == Some(x))
        .count();
    assert_eq!(holders, 1, "exactly one of the colliding lanes kept X");
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn too_few_exits_are_flagged_as_duplicates_not_hidden() {
    let engine = FaultEngine::new();
    engine.inner.set_exit_pool(Some(vec![
        ip("203.0.113.1"),
        ip("203.0.113.2"),
        ip("203.0.113.3"),
    ]));
    let pool = LanePool::start(
        engine.clone() as Arc<dyn TorEngine>,
        &settings(8),
        LaneTuning::default(),
    )
    .await
    .unwrap();
    let mut ev = pool.take_events().unwrap();
    assert!(pool.wait_alive(8, Duration::from_secs(120)).await);
    let s = pool.status();
    let ips: Vec<_> = s
        .lanes
        .iter()
        .map(|l| l.exit.as_ref().unwrap().ip.unwrap())
        .collect();
    assert!(ips.iter().collect::<HashSet<_>>().len() <= 3);
    for (i, l) in s.lanes.iter().enumerate() {
        let shared = ips.iter().filter(|x| **x == ips[i]).count() > 1;
        assert_eq!(l.duplicate_exit, shared, "lane {i}");
    }
    assert!(s.duplicate_exits >= 5);
    assert!(drain(&mut ev)
        .iter()
        .any(|e| matches!(e.kind, LaneEventKind::DuplicateExit { .. })));
    // bounded work: 8 lanes * (1 + unique_attempts) establish probes at most, plus monitoring
    assert!(engine.probes.load(Ordering::SeqCst) <= 8 * 5 + 8);
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_never_hands_out_a_dead_lane() {
    let t = LaneTuning {
        backoff: cirquora_health::Backoff {
            base: Duration::from_secs(20),
            max: Duration::from_secs(60),
            max_attempts: 8,
        },
        ..LaneTuning::default()
    };
    let (engine, pool) = start_with(8, t).await;
    assert!(pool.wait_alive(8, Duration::from_secs(60)).await);
    let f = FlowKey::new("stick.test", 443).with_app("curl");
    let first = pool.pick(&f).unwrap().lane_id();
    for _ in 0..20 {
        assert_eq!(pool.pick(&f).unwrap().lane_id(), first, "sticky");
    }
    engine.kill(first);
    let mut saw_dead = false;
    for i in 0..1600 {
        let h = pool.pick(&f).unwrap();
        assert!(h.lane.state().is_serving(), "dead lane handed out at {i}");
        let other = pool.pick(&FlowKey::new(format!("h{i}.test"), 80)).unwrap();
        assert!(other.lane.state().is_serving());
        if !pool.status().lanes[first as usize].state.is_serving() {
            saw_dead = true;
            assert_ne!(
                h.lane_id(),
                first,
                "sticky flow re-picked while its lane is dead"
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(saw_dead, "the killed lane was observed dead");
    pool.set_dispatch(DispatchPolicy::RoundRobin);
    let mut counts = [0usize; 8];
    let alive = pool.status().lanes_alive as usize;
    for _ in 0..alive * 5 {
        counts[pool.pick(&FlowKey::new("rr.test", 1)).unwrap().lane_id() as usize] += 1;
    }
    assert!(counts.iter().all(|&c| c == 0 || c == 5), "{counts:?}");
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn connect_counts_bytes_and_flows_with_raii_guard() {
    let (_e, pool) = start(8).await;
    let h = pool.pick(&FlowKey::new("echo.test", 443)).unwrap();
    let id = h.lane_id() as usize;
    let mut s = h.connect(&echo_target()).await.unwrap();
    assert_eq!(pool.status().lanes[id].active_flows, 1);
    s.write_all(b"hello").await.unwrap();
    let mut b = [0u8; 5];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!(&b, b"hello");
    let l = pool.status().lanes[id].clone();
    assert_eq!((l.bytes_out, l.bytes_in), (5, 5));
    assert_eq!(pool.status().active_flows, 1);
    drop(s);
    assert_eq!(pool.status().lanes[id].active_flows, 0);
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn flows_of_a_dead_lane_are_closed_not_hung() {
    let (engine, pool) = start(8).await;
    let h = pool.pick(&FlowKey::new("echo.test", 443)).unwrap();
    let id = h.lane_id();
    let mut s = h.connect(&echo_target()).await.unwrap();
    engine.kill(id);
    let mut buf = [0u8; 8];
    let r = tokio::time::timeout(Duration::from_secs(300), s.read(&mut buf))
        .await
        .expect("read must not hang");
    assert_eq!(r.unwrap_err().kind(), std::io::ErrorKind::ConnectionAborted);
    assert!(s.write_all(b"x").await.is_err());
    assert!(s.shutdown().await.is_ok(), "closing stays possible");
    // The lane object is not usable for new flows while dead.
    assert!(
        h.connect(&echo_target()).await.is_err() || h.lane.state().is_serving(),
        "no connect through a dead lane"
    );
    drop(s);
    until("lane replaced", 300, || pool.status().lanes_alive == 8).await;
    assert_eq!(pool.status().lanes[id as usize].active_flows, 0);
    pool.shutdown().await;
}

async fn pick_lane(pool: &LanePool, want: u8) -> LaneHandle {
    pool.set_dispatch(DispatchPolicy::RoundRobin);
    for _ in 0..64 {
        let h = pool.pick(&FlowKey::new("x.test", 1)).unwrap();
        if h.lane_id() == want {
            return h;
        }
    }
    panic!("lane {want} never picked");
}

#[tokio::test(start_paused = true)]
async fn flow_errors_alone_do_not_kill_a_lane_whose_probes_work() {
    let (engine, pool) = start(8).await;
    let mut ev = pool.take_events().unwrap();
    let h = pick_lane(&pool, 2).await;
    engine.block_connect(2);
    for _ in 0..12 {
        assert!(h.connect(&echo_target()).await.is_err());
    }
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert!(pool.status().lanes[2].state.is_serving());
    assert!(!drain(&mut ev)
        .iter()
        .any(|e| e.lane == 2 && matches!(e.kind, LaneEventKind::Died { .. })));
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn flow_errors_confirmed_by_a_failed_probe_kill_fast() {
    let (engine, pool) = start(8).await;
    let mut ev = pool.take_events().unwrap();
    let h = pick_lane(&pool, 5).await;
    engine.kill(5); // probes now fail too
    for _ in 0..6 {
        let _ = h.connect(&echo_target()).await;
    }
    let t0 = Instant::now();
    let mut reason = None;
    until("lane 5 dead", 30, || {
        reason = drain(&mut ev).iter().find_map(|e| match (&e.kind, e.lane) {
            (LaneEventKind::Died { reason }, 5) => Some(reason.clone()),
            _ => None,
        });
        reason.is_some()
    })
    .await;
    assert!(
        t0.elapsed() < Duration::from_secs(10),
        "R2 is faster than R1"
    );
    let reason = reason.unwrap();
    assert!(reason.contains("flow errors"), "{reason}");
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn passive_error_window_marks_degraded_without_death() {
    let t = LaneTuning {
        passive: PassiveConfig {
            min_samples: 4,
            ..PassiveConfig::default()
        },
        dead_after_flow_errors: 1000,
        ..LaneTuning::default()
    };
    let (engine, pool) = start_with(8, t).await;
    assert!(pool.wait_alive(8, Duration::from_secs(60)).await);
    let h = pick_lane(&pool, 1).await;
    engine.block_connect(1);
    for _ in 0..6 {
        let _ = h.connect(&echo_target()).await;
    }
    assert_eq!(pool.status().lanes[1].state, HealthState::Degraded);
    // the immediate probe works, the lane returns to Healthy
    until("healthy again", 60, || {
        pool.status().lanes[1].state == HealthState::Healthy
    })
    .await;
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn staggered_auto_rotation() {
    let s = SystemSettings {
        lanes: 8,
        lane_rotation_secs: Some(60),
        ..Default::default()
    };
    let engine = FaultEngine::new();
    let pool = LanePool::start(
        engine.clone() as Arc<dyn TorEngine>,
        &s,
        LaneTuning::default(),
    )
    .await
    .unwrap();
    let mut rx = pool.take_events().unwrap();
    let start = Instant::now();
    let collector = tokio::spawn(async move {
        let mut v = vec![];
        while let Some(e) = rx.recv().await {
            if let LaneEventKind::Rotated {
                old,
                new,
                automatic,
            } = e.kind
            {
                assert!(automatic);
                assert_ne!(old, Some(new), "rotation yields a new IP");
                v.push((e.lane, start.elapsed()));
            }
        }
        v
    });
    tokio::time::sleep(Duration::from_secs(135)).await;
    assert_eq!(pool.status().lanes_alive, 8, "rotation never costs a lane");
    pool.shutdown().await;
    drop(pool);
    let v = collector.await.unwrap();
    let mut first: Vec<Duration> = (0..8u8)
        .map(|l| {
            v.iter()
                .find(|(x, _)| *x == l)
                .expect("every lane rotated")
                .1
        })
        .collect();
    first.sort();
    assert!(first[0] < Duration::from_secs(12), "{first:?}");
    assert!(
        *first.last().unwrap() <= Duration::from_secs(66),
        "{first:?}"
    );
    for w in first.windows(2) {
        assert!(w[1] - w[0] >= Duration::from_secs(4), "lockstep: {first:?}");
    }
    assert!(v.len() >= 12, "second round happened: {}", v.len());
}

#[tokio::test(start_paused = true)]
async fn refresh_changes_only_the_requested_lanes() {
    let (_e, pool) = start(8).await;
    let before: Vec<_> = (0..8).map(|i| lane_ip(&pool, i)).collect();
    assert_eq!(pool.refresh(&[1, 4]).unwrap(), 2);
    until("new ips", 60, || {
        lane_ip(&pool, 1) != before[1] && lane_ip(&pool, 4) != before[4]
    })
    .await;
    for i in [0usize, 2, 3, 5, 6, 7] {
        assert_eq!(lane_ip(&pool, i), before[i]);
    }
    let l = &pool.status().lanes[1];
    assert!(l.state.is_serving() && !l.duplicate_exit);
    assert!(pool.refresh(&[99]).is_err());
    assert_eq!(pool.refresh(&[]).unwrap(), 8);
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn shutdown_leaves_no_tasks_and_no_references() {
    let (engine, pool) = start(12).await;
    let h = pool.pick(&FlowKey::new("echo.test", 443)).unwrap();
    let mut s = h.connect(&echo_target()).await.unwrap();
    let forgets = engine.forgets.load(Ordering::SeqCst);
    pool.shutdown().await;
    pool.shutdown().await; // idempotent
    assert!(pool
        .status()
        .lanes
        .iter()
        .all(|l| l.state == HealthState::Stopped));
    assert!(engine.forgets.load(Ordering::SeqCst) >= forgets + 12);
    // open flows are cut
    let mut b = [0u8; 1];
    assert!(s.read(&mut b).await.is_err());
    drop(s);
    drop(h);
    drop(pool);
    tokio::task::yield_now().await;
    assert_eq!(
        Arc::strong_count(&engine),
        1,
        "pool dropped every reference"
    );
}

#[tokio::test(start_paused = true)]
async fn dropping_the_pool_without_shutdown_stops_the_tasks() {
    let (engine, pool) = start(8).await;
    drop(pool);
    until("references released", 10, || {
        Arc::strong_count(&engine) == 1
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn memory_is_bounded() {
    let t = LaneTuning {
        sticky_capacity: 100,
        events_capacity: 4,
        ..LaneTuning::default()
    };
    let (_e, pool) = start_with(8, t).await;
    assert!(pool.wait_alive(8, Duration::from_secs(60)).await);
    for i in 0..50_000 {
        let _ = pool.pick(&FlowKey::new(format!("host{i}.test"), 443));
    }
    assert!(pool.sticky_len() <= 100);
    // nobody reads the 4-slot events channel: the overflow is dropped and counted
    for _ in 0..5 {
        pool.refresh(&[]).unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    assert!(pool.events_dropped() > 0);
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn snapshot_stream_is_coalesced_to_four_per_second() {
    let (_e, pool) = start(8).await;
    let mut rx = pool.subscribe();
    rx.borrow_and_update();
    let counter = tokio::spawn(async move {
        let mut n = 0u32;
        while rx.changed().await.is_ok() {
            n += 1;
        }
        n
    });
    for _ in 0..200 {
        let h = pool.pick(&FlowKey::new("echo.test", 443)).unwrap();
        let mut s = h.connect(&echo_target()).await.unwrap();
        s.write_all(b"ab").await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    pool.shutdown().await;
    drop(pool);
    let n = counter.await.unwrap();
    assert!(n > 5, "updates flow: {n}");
    assert!(n <= 45, "10 s of churn gave {n} snapshots (> 4/s)");
}

#[tokio::test(start_paused = true)]
async fn exit_country_policy_is_applied_and_strict() {
    let de = CountryCode::new("DE").unwrap();
    let s = SystemSettings {
        lanes: 8,
        exit_countries: vec![de.clone()],
        ..Default::default()
    };
    let (_e, pool) = start_settings(s, LaneTuning::default()).await;
    assert!(pool.wait_alive(8, Duration::from_secs(60)).await);
    let st = pool.status();
    assert_eq!(st.exit_countries, vec![de]);
    pool.shutdown().await;

    let s = SystemSettings {
        lanes: 8,
        exit_countries: vec![CountryCode::new("JP").unwrap()],
        ..Default::default()
    };
    let (_e, pool) = start_settings(s, LaneTuning::default()).await;
    until("fails closed", 60, || pool.status().all_dead).await;
    assert_eq!(pool.status().lanes_alive, 0);
    assert!(pool.status().last_error.is_some());
    pool.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn snapshot_merges_into_system_status() {
    let (_e, pool) = start(8).await;
    let mut st = SystemStatus::disconnected(&settings(8));
    pool.status().apply_to(&mut st);
    assert_eq!(st.lanes_alive, 8);
    assert_eq!(st.lanes.len(), 8);
    assert!(st.median_latency_ms.is_some());
    pool.shutdown().await;
}

#[test]
fn isolation_keys_of_lanes_do_not_collide_with_endpoint_keys() {
    let k: IsolationKey = lane_key(1, 0);
    assert!(k.0.starts_with("lane:"));
    assert_eq!(k.seed(0), "ep:11:lane:1:1:g0:g0");
}
