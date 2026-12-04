//! Deterministic offline checks of the unique-exit guarantee (mock engine, scripted collisions):
//! the attempt cap, the older-wins rule, registry cleanup on stop/delete, boundedness (registry,
//! rotation count) and the honest behaviour when there are fewer exits than endpoints.
//! The quantitative side (how often collisions happen on the real network) is in docs/uniqueness.md.

mod common;
use cirquora_core::{HealthState, ProxyId};
use cirquora_daemon::{Manager, NO_UNIQUE_EXIT};
use common::*;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::time::{Duration, Instant};

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

async fn uenv(cooldown: Duration) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    cfg.rotation.delay_min = Duration::from_millis(1);
    cfg.rotation.delay_max = Duration::from_millis(5);
    cfg.rotation.tick = Duration::from_millis(20);
    cfg.rotation.retry_cooldown = cooldown;
    cfg.rotation.wait_deadline = Duration::from_secs(20);
    let mgr = Manager::open(cfg).await.unwrap();
    Env { dir, mgr, engine }
}

async fn wait_until(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn exit_ip(m: &Manager, id: &ProxyId) -> Option<IpAddr> {
    m.get_proxy(id).unwrap().status.exit.and_then(|e| e.ip)
}

async fn make(m: &Manager, name: &str) -> ProxyId {
    let p = new_proxy(m, name).await;
    m.create_proxy(p).await.unwrap().config.id
}

#[tokio::test(flavor = "multi_thread")]
async fn attempt_cap_is_exactly_eight_then_degraded_and_idle() {
    let env = uenv(Duration::from_secs(600)).await;
    let a = make(&env.mgr, "a").await;
    let b = make(&env.mgr, "b").await;
    env.engine
        .script_exits(a.as_str(), vec![ip("198.51.100.1")]);
    // b collides on every generation: 10 scripted copies, the cap (8) must stop it first.
    env.engine
        .script_exits(b.as_str(), vec![ip("198.51.100.1"); 10]);
    env.mgr.start_proxy(&a).await.unwrap();
    wait_until(10, "a up", || exit_ip(&env.mgr, &a).is_some()).await;
    env.mgr.start_proxy(&b).await.unwrap();
    wait_until(20, "b degraded", || {
        env.mgr.get_proxy(&b).unwrap().status.last_error.as_deref() == Some(NO_UNIQUE_EXIT)
    })
    .await;
    assert_eq!(
        env.engine.generation(b.as_str()),
        8,
        "exactly max_attempts rotations"
    );
    assert_eq!(
        env.engine.generation(a.as_str()),
        0,
        "the older endpoint never rotates"
    );
    // no further rotation while the retry cooldown runs (bounded, no rotation storm)
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(env.engine.generation(b.as_str()), 8, "idle during cooldown");
    let v = env.mgr.get_proxy(&b).unwrap();
    assert_eq!(v.status.state, HealthState::Degraded);
    assert_eq!(
        v.status.exit_unique,
        Some(false),
        "no false uniqueness claim"
    );
    assert_eq!(
        env.mgr.get_proxy(&a).unwrap().status.exit_unique,
        Some(false)
    );
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cooldown_bounds_the_total_rotation_rate() {
    let cooldown = Duration::from_millis(400);
    let env = uenv(cooldown).await;
    env.engine.set_exit_pool(Some(vec![ip("203.0.113.7")])); // one exit for everybody
    let a = make(&env.mgr, "a").await;
    let b = make(&env.mgr, "b").await;
    env.mgr.start_proxy(&a).await.unwrap();
    wait_until(10, "a up", || exit_ip(&env.mgr, &a).is_some()).await;
    let t0 = Instant::now();
    env.mgr.start_proxy(&b).await.unwrap();
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let runs_allowed = 1 + (t0.elapsed().as_millis() / cooldown.as_millis()) as u64;
    let g = env.engine.generation(b.as_str());
    assert!(g >= 8, "at least one full run happened: {g}");
    assert!(
        g <= 8 * runs_allowed,
        "rotations {g} exceed 8 per cooldown window ({runs_allowed} windows)"
    );
    assert_eq!(env.engine.generation(a.as_str()), 0);
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn older_wins_whatever_the_creation_order() {
    let env = uenv(Duration::from_secs(600)).await;
    let a = make(&env.mgr, "a").await; // created first ...
    let b = make(&env.mgr, "b").await;
    env.engine
        .script_exits(a.as_str(), vec![ip("198.51.100.1"), ip("198.51.100.2")]);
    env.engine
        .script_exits(b.as_str(), vec![ip("198.51.100.1"), ip("198.51.100.3")]);
    // ... but b is *observed* first, so b is the older registration and a must yield.
    env.mgr.start_proxy(&b).await.unwrap();
    wait_until(10, "b up", || exit_ip(&env.mgr, &b).is_some()).await;
    env.mgr.start_proxy(&a).await.unwrap();
    wait_until(10, "a moved", || {
        exit_ip(&env.mgr, &a) == Some(ip("198.51.100.2"))
    })
    .await;
    assert_eq!(env.engine.generation(b.as_str()), 0, "older b untouched");
    assert_eq!(env.engine.generation(a.as_str()), 1, "newer a rotated once");
    wait_until(10, "both unique", || {
        [&a, &b]
            .iter()
            .all(|i| env.mgr.get_proxy(i).unwrap().status.exit_unique == Some(true))
    })
    .await;
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_is_cleaned_on_stop_and_delete_and_never_grows() {
    let env = uenv(Duration::from_secs(600)).await;
    // 4 exits for 8 endpoints: collisions and Degraded endpoints are guaranteed.
    env.engine.set_exit_pool(Some(
        (1..=4).map(|i| ip(&format!("203.0.113.{i}"))).collect(),
    ));
    let mut ids = vec![];
    for i in 0..8 {
        ids.push(make(&env.mgr, &format!("e{i}")).await);
    }
    for round in 0..5 {
        let r = env.mgr.start_many(&ids).await;
        assert!(r.iter().all(|(_, r)| r.is_ok()), "round {round}: {r:?}");
        wait_until(60, "all registered", || env.mgr.exit_pool_summary().1 == 8).await;
        let (distinct, len) = env.mgr.exit_pool_summary();
        assert!(len <= 8, "at most one registry entry per endpoint: {len}");
        assert!(
            (1..=4).contains(&distinct),
            "distinct {distinct} <= 4 exits"
        );
        env.mgr.stop_many(&ids).await;
        wait_until(10, "registry empty after stop", || {
            env.mgr.exit_pool_summary() == (0, 0)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            env.mgr.exit_pool_summary(),
            (0, 0),
            "round {round}: registry leak after stop"
        );
    }
    // delete a serving, collided older endpoint: the newer one becomes unique, the advisory clears
    let x = make(&env.mgr, "x").await;
    let y = make(&env.mgr, "y").await;
    env.engine.set_exit_pool(None);
    env.engine
        .script_exits(x.as_str(), vec![ip("198.51.100.1")]);
    env.engine
        .script_exits(y.as_str(), vec![ip("198.51.100.1"); 10]);
    env.mgr.start_proxy(&x).await.unwrap();
    wait_until(10, "x up", || exit_ip(&env.mgr, &x).is_some()).await;
    env.mgr.start_proxy(&y).await.unwrap();
    wait_until(20, "y degraded", || {
        env.mgr.get_proxy(&y).unwrap().status.last_error.as_deref() == Some(NO_UNIQUE_EXIT)
    })
    .await;
    assert_eq!(env.mgr.exit_pool_summary(), (1, 2));
    env.mgr.delete_proxy(&x).await.unwrap();
    assert_eq!(
        env.mgr.exit_pool_summary().1,
        1,
        "deleted endpoint left the registry"
    );
    wait_until(10, "y unique and healthy after x deleted", || {
        let v = env.mgr.get_proxy(&y).unwrap();
        v.status.exit_unique == Some(true) && v.status.last_error.is_none()
    })
    .await;
    env.mgr.delete_proxy(&y).await.unwrap();
    assert_eq!(env.mgr.exit_pool_summary(), (0, 0));
    for id in &ids {
        env.mgr.delete_proxy(id).await.unwrap();
    }
    assert_eq!(env.mgr.exit_pool_summary(), (0, 0));
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn fewer_exits_than_endpoints_hits_the_ceiling_and_says_so() {
    let env = uenv(Duration::from_secs(600)).await;
    let exits: Vec<IpAddr> = (1..=5).map(|i| ip(&format!("203.0.113.{i}"))).collect();
    env.engine.set_exit_pool(Some(exits));
    let mut ids = vec![];
    for i in 0..12 {
        ids.push(make(&env.mgr, &format!("p{i}")).await);
    }
    env.mgr.start_many(&ids).await;
    // 12 endpoints on <= 5 exits: at least 7 can never be unique and are held Degraded.
    wait_until(40, "ceiling reached", || {
        ids.iter()
            .filter(|i| env.mgr.get_proxy(i).unwrap().status.state == HealthState::Degraded)
            .count()
            >= 7
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let views: Vec<_> = ids.iter().map(|i| env.mgr.get_proxy(i).unwrap()).collect();
    let distinct: BTreeSet<_> = views
        .iter()
        .filter_map(|v| v.status.exit.as_ref().and_then(|e| e.ip))
        .collect();
    assert!(distinct.len() <= 5);
    for v in views
        .iter()
        .filter(|v| v.status.state == HealthState::Degraded)
    {
        assert_eq!(v.status.last_error.as_deref(), Some(NO_UNIQUE_EXIT));
        assert_eq!(v.status.exit_unique, Some(false));
        assert!(v.status.state.is_serving(), "Degraded still serves traffic");
    }
    // unbounded-growth guard: every endpoint did at most one 8-attempt run (cooldown 600 s)
    let total: u64 = ids.iter().map(|i| env.engine.generation(i.as_str())).sum();
    assert!(
        total <= 8 * 12,
        "rotations bounded by cap x endpoints: {total}"
    );
    let (d, len) = env.mgr.exit_pool_summary();
    assert_eq!(len, 12);
    assert_eq!(d, distinct.len());
    env.mgr.shutdown().await;
}

/// Regression for the former race (docs/uniqueness.md section 6): after `stop_many` of colliding
/// endpoints a stopped endpoint must not keep a stale `exit_unique = Some(..)` flag.
/// `Inner::publish_unique` now applies its result while holding the pool lock, and `exit_gone`
/// does `remove` + `set_exit_unique(None)` under the same guard.
#[tokio::test(flavor = "multi_thread")]
async fn stopped_endpoints_never_keep_a_stale_exit_unique_flag() {
    let env = uenv(Duration::from_secs(600)).await;
    env.engine.set_exit_pool(Some(
        (1..=4).map(|i| ip(&format!("203.0.113.{i}"))).collect(),
    ));
    let mut ids = vec![];
    for i in 0..8 {
        ids.push(make(&env.mgr, &format!("e{i}")).await);
    }
    for round in 0..10 {
        env.mgr.start_many(&ids).await;
        wait_until(20, "all registered", || env.mgr.exit_pool_summary().1 == 8).await;
        env.mgr.stop_many(&ids).await;
        wait_until(30, "registry empty", || {
            env.mgr.exit_pool_summary() == (0, 0)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        for id in &ids {
            assert_eq!(
                env.mgr.get_proxy(id).unwrap().status.exit_unique,
                None,
                "round {round}: stale flag"
            );
        }
    }
    env.mgr.shutdown().await;
}
