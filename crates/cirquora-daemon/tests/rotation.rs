//! Exit-IP rotation and best-effort exit uniqueness against the deterministic mock engine.

mod common;
use cirquora_core::{HealthState, ProxyId, RotationPolicy};
use cirquora_daemon::{Manager, NO_UNIQUE_EXIT};
use cirquora_engine::MockEngine;
use common::*;
use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn fast_rotation(c: &mut cirquora_daemon::ManagerConfig) {
    c.rotation.delay_min = Duration::from_millis(1);
    c.rotation.delay_max = Duration::from_millis(5);
    c.rotation.tick = Duration::from_millis(20);
    c.rotation.retry_cooldown = Duration::from_secs(60);
    c.rotation.wait_deadline = Duration::from_secs(20);
}

async fn rot_env(tune: impl FnOnce(&mut cirquora_daemon::ManagerConfig)) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    fast_rotation(&mut cfg);
    tune(&mut cfg);
    let mgr = Manager::open(cfg).await.unwrap();
    Env { dir, mgr, engine }
}

async fn wait_until(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let secs = scaled(secs);
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn exit_ip(m: &Manager, id: &ProxyId) -> Option<IpAddr> {
    m.get_proxy(id).unwrap().status.exit.and_then(|e| e.ip)
}

async fn make(m: &Manager, name: &str, f: impl FnOnce(&mut cirquora_core::ProxyConfig)) -> ProxyId {
    let mut p = new_proxy(m, name).await;
    f(&mut p);
    m.create_proxy(p).await.unwrap().config.id
}

#[tokio::test(flavor = "multi_thread")]
async fn pool_of_20_converges_to_unique_exits() {
    let env = rot_env(|_| {}).await;
    // A realistic-ish small network: 120 exits for 20 endpoints (collisions happen naturally).
    env.engine.set_exit_pool(Some(
        (1..=120).map(|i| ip(&format!("203.0.113.{i}"))).collect(),
    ));
    let mut ids = vec![];
    for i in 0..20 {
        ids.push(make(&env.mgr, &format!("e{i}"), |_| {}).await);
    }
    let started = env.mgr.start_many(&ids).await;
    assert!(started.iter().all(|(_, r)| r.is_ok()), "{started:?}");
    wait_until(30, "all unique", || {
        ids.iter()
            .all(|id| env.mgr.get_proxy(id).unwrap().status.exit_unique == Some(true))
    })
    .await;
    let ips: BTreeSet<_> = ids.iter().filter_map(|i| exit_ip(&env.mgr, i)).collect();
    assert_eq!(ips.len(), 20, "20 distinct exit IPs");
    assert_eq!(env.mgr.exit_pool_summary(), (20, 20));
    for id in &ids {
        let v = env.mgr.get_proxy(id).unwrap();
        assert!(v.status.state.is_serving());
        assert!(v.status.ip_changed_at.is_some());
        assert!(v.effective.unique_exit);
    }
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn injected_collision_rotates_only_the_newer_endpoint() {
    let env = rot_env(|_| {}).await;
    let a = make(&env.mgr, "a", |_| {}).await;
    let b = make(&env.mgr, "b", |_| {}).await;
    let c = make(&env.mgr, "c", |_| {}).await;
    env.engine
        .script_exits(a.as_str(), vec![ip("198.51.100.1")]);
    // b collides with a twice, then finds a free exit.
    env.engine.script_exits(
        b.as_str(),
        vec![ip("198.51.100.1"), ip("198.51.100.1"), ip("198.51.100.9")],
    );
    env.engine
        .script_exits(c.as_str(), vec![ip("198.51.100.3")]);
    env.mgr.start_proxy(&a).await.unwrap();
    wait_until(10, "a unique", || {
        env.mgr.get_proxy(&a).unwrap().status.exit_unique == Some(true)
    })
    .await;
    env.mgr.start_proxy(&b).await.unwrap();
    env.mgr.start_proxy(&c).await.unwrap();
    wait_until(10, "b converged", || {
        exit_ip(&env.mgr, &b) == Some(ip("198.51.100.9"))
    })
    .await;
    wait_until(10, "flags", || {
        [&a, &b, &c]
            .iter()
            .all(|i| env.mgr.get_proxy(i).unwrap().status.exit_unique == Some(true))
    })
    .await;
    assert_eq!(env.engine.generation(a.as_str()), 0, "a never rotated");
    assert_eq!(env.engine.generation(c.as_str()), 0, "c never rotated");
    assert_eq!(
        env.engine.generation(b.as_str()),
        2,
        "b used exactly 2 rotations"
    );
    assert_eq!(exit_ip(&env.mgr, &a), Some(ip("198.51.100.1")));
    assert_eq!(exit_ip(&env.mgr, &c), Some(ip("198.51.100.3")));
    assert_eq!(
        env.mgr.get_proxy(&b).unwrap().status.state,
        HealthState::Healthy
    );
    // the change is visible in the activity log
    let log = env.mgr.activity_query(&Default::default());
    assert!(log
        .iter()
        .any(|e| e.component == "rotation" && e.message.contains("198.51.100.9")));
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn exhaustion_degrades_honestly_and_recovers_when_the_exit_frees_up() {
    let env = rot_env(|_| {}).await;
    env.engine.set_exit_pool(Some(vec![ip("203.0.113.7")])); // one exit for everybody
    let a = make(&env.mgr, "a", |_| {}).await;
    let b = make(&env.mgr, "b", |_| {}).await;
    env.mgr.start_proxy(&a).await.unwrap();
    wait_until(5, "a up", || exit_ip(&env.mgr, &a).is_some()).await;
    env.mgr.start_proxy(&b).await.unwrap();
    wait_until(20, "b degraded", || {
        env.mgr.get_proxy(&b).unwrap().status.state == HealthState::Degraded
    })
    .await;
    let vb = env.mgr.get_proxy(&b).unwrap();
    assert_eq!(vb.status.last_error.as_deref(), Some(NO_UNIQUE_EXIT));
    assert_eq!(
        vb.status.exit_unique,
        Some(false),
        "never pretends uniqueness"
    );
    let va = env.mgr.get_proxy(&a).unwrap();
    assert_eq!(va.status.exit_unique, Some(false));
    assert!(va.status.state.is_serving());
    assert!(env.engine.generation(b.as_str()) >= 1 && env.engine.generation(b.as_str()) <= 8);
    // b still forwards traffic while degraded
    let addr = env.mgr.get_proxy(&b).unwrap().config.listen_port;
    let mut s = socks_connect(([127, 0, 0, 1], addr).into(), "x.example", 80, None)
        .await
        .unwrap();
    assert!(echo_roundtrip(&mut s).await);
    // a goes away: b is unique again and the advisory clears by itself
    env.mgr.stop_proxy(&a, false).await.unwrap();
    wait_until(10, "b healthy again", || {
        let v = env.mgr.get_proxy(&b).unwrap();
        v.status.state == HealthState::Healthy && v.status.exit_unique == Some(true)
    })
    .await;
    assert_eq!(env.mgr.get_proxy(&b).unwrap().status.last_error, None);
    assert_eq!(env.mgr.get_proxy(&a).unwrap().status.exit_unique, None);
    assert_eq!(
        env.mgr.exit_pool_summary(),
        (1, 1),
        "registry cleaned on stop"
    );
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unique_exit_off_and_sticky_are_never_rotated_by_uniqueness() {
    let env = rot_env(|_| {}).await;
    env.engine.set_exit_pool(Some(vec![ip("203.0.113.7")]));
    let a = make(&env.mgr, "a", |p| p.unique_exit = false).await;
    let b = make(&env.mgr, "b", |p| p.unique_exit = false).await;
    env.mgr.start_proxy(&a).await.unwrap();
    env.mgr.start_proxy(&b).await.unwrap();
    wait_until(5, "dup flags", || {
        [&a, &b]
            .iter()
            .all(|i| env.mgr.get_proxy(i).unwrap().status.exit_unique == Some(false))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        env.engine.generation(a.as_str()) + env.engine.generation(b.as_str()),
        0
    );
    assert_eq!(
        env.mgr.get_proxy(&b).unwrap().status.state,
        HealthState::Healthy
    );

    // A unique_exit endpoint sharing an exit with a *sticky* one yields to it.
    let s = make(&env.mgr, "s", |p| {
        p.rotation = Some(RotationPolicy {
            interval_secs: None,
            sticky: true,
        })
    })
    .await;
    env.mgr.stop_many(&[a.clone(), b.clone()]).await;
    env.mgr.start_proxy(&s).await.unwrap();
    env.engine.set_exit_pool(None);
    env.engine
        .script_exits(s.as_str(), vec![ip("198.51.100.50")]);
    // m is unique_exit and will first collide with s, then be rotated away
    let m = make(&env.mgr, "m", |_| {}).await;
    env.engine
        .script_exits(m.as_str(), vec![ip("198.51.100.50"), ip("198.51.100.51")]);
    env.mgr.start_proxy(&s).await.ok();
    env.mgr.start_proxy(&m).await.unwrap();
    wait_until(10, "m moved", || {
        exit_ip(&env.mgr, &m) == Some(ip("198.51.100.51"))
    })
    .await;
    assert_eq!(
        env.engine.generation(s.as_str()),
        0,
        "sticky endpoint never rotated"
    );
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rotate_ip_changes_only_the_requested_endpoints() {
    let env = rot_env(|_| {}).await;
    let mut ids = vec![];
    for i in 0..4 {
        ids.push(make(&env.mgr, &format!("e{i}"), |_| {}).await);
    }
    env.mgr.start_many(&ids).await;
    wait_until(10, "unique", || {
        ids.iter()
            .all(|i| env.mgr.get_proxy(i).unwrap().status.exit_unique == Some(true))
    })
    .await;
    let before: HashMap<_, _> = ids
        .iter()
        .map(|i| (i.clone(), exit_ip(&env.mgr, i)))
        .collect();
    let gens: Vec<u64> = ids
        .iter()
        .map(|i| env.engine.generation(i.as_str()))
        .collect();

    let r = env.mgr.rotate_ip(&[ids[1].clone()], true).await.unwrap();
    assert_eq!(r.len(), 1);
    let r = &r[0];
    assert!(r.ok && !r.pending, "{r:?}");
    assert_eq!(r.old_ip, before[&ids[1]]);
    assert!(
        r.new_ip.is_some() && r.new_ip != r.old_ip,
        "really a new IP: {r:?}"
    );
    assert_eq!(r.unique, Some(true));
    assert!(r.attempts >= 1);
    for (n, id) in ids.iter().enumerate() {
        if n == 1 {
            assert_eq!(exit_ip(&env.mgr, id), r.new_ip);
            assert_eq!(
                env.engine.generation(id.as_str()),
                gens[n] + r.attempts as u64
            );
        } else {
            assert_eq!(
                exit_ip(&env.mgr, id),
                before[id],
                "other endpoints untouched"
            );
            assert_eq!(env.engine.generation(id.as_str()), gens[n]);
        }
    }
    // not running / unknown
    let extra = make(&env.mgr, "idle", |_| {}).await;
    let r = env
        .mgr
        .rotate_ip(std::slice::from_ref(&extra), true)
        .await
        .unwrap();
    assert_eq!(r[0].error.as_deref(), Some("endpoint is not running"));
    assert_eq!(
        err_code(env.mgr.rotate_ip(&[ProxyId::from("nope")], true).await),
        "not_found"
    );
    // all
    let all = env.mgr.rotate_ip_all(true).await.unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|r| r.ok && r.new_ip != r.old_ip), "{all:?}");
    let ips: BTreeSet<_> = ids.iter().filter_map(|i| exit_ip(&env.mgr, i)).collect();
    assert_eq!(ips.len(), 4);
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_rotation_honors_interval_and_sticky() {
    // interval 30 s scaled down by 30 => ~1 s in this test
    let env = rot_env(|c| c.rotation.interval_divisor = 30).await;
    let auto = make(&env.mgr, "auto", |p| {
        p.rotation = Some(RotationPolicy {
            interval_secs: Some(30),
            sticky: false,
        })
    })
    .await;
    let sticky = make(&env.mgr, "sticky", |p| {
        p.rotation = Some(RotationPolicy {
            interval_secs: None,
            sticky: true,
        })
    })
    .await;
    let manual = make(&env.mgr, "manual", |_| {}).await;
    env.mgr
        .start_many(&[auto.clone(), sticky.clone(), manual.clone()])
        .await;
    let first = {
        wait_until(5, "first ip", || exit_ip(&env.mgr, &auto).is_some()).await;
        exit_ip(&env.mgr, &auto).unwrap()
    };
    wait_until(15, "two auto rotations", || {
        env.engine.generation(auto.as_str()) >= 2
    })
    .await;
    assert_ne!(exit_ip(&env.mgr, &auto), Some(first), "the IP moved on");
    assert_eq!(env.engine.generation(sticky.as_str()), 0);
    assert_eq!(env.engine.generation(manual.as_str()), 0);
    let v = env.mgr.get_proxy(&auto).unwrap();
    assert!(v.status.ip_changed_at.is_some());
    assert_eq!(v.effective.rotation.unwrap().interval_secs, Some(30));
    // the activity log records the rotations
    assert!(env
        .mgr
        .activity_query(&Default::default())
        .iter()
        .any(|e| e.message.contains("auto-rotation")));
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rotation_policy_is_validated_and_inherited_from_group() {
    let env = rot_env(|_| {}).await;
    let mut p = new_proxy(&env.mgr, "bad").await;
    p.rotation = Some(RotationPolicy {
        interval_secs: Some(5),
        sticky: false,
    });
    assert_eq!(err_code(env.mgr.create_proxy(p).await), "invalid_config");
    let g = cirquora_core::GroupConfig {
        id: cirquora_core::GroupId::new(),
        name: "g".into(),
        defaults: cirquora_core::Overridable {
            rotation: Some(RotationPolicy {
                interval_secs: Some(60),
                sticky: false,
            }),
            ..Default::default()
        },
    };
    env.mgr.upsert_group(g.clone()).await.unwrap();
    let id = make(&env.mgr, "member", |p| p.group = Some(g.id.clone())).await;
    assert_eq!(
        env.mgr
            .get_proxy(&id)
            .unwrap()
            .effective
            .rotation
            .unwrap()
            .interval_secs,
        Some(60)
    );
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn strict_geo_with_few_exits_reports_honestly() {
    let env = rot_env(|_| {}).await;
    // 3 exits for 6 endpoints that all have to exit in DE: at most 3 can be unique.
    env.engine.set_exit_pool(Some(vec![
        ip("203.0.113.1"),
        ip("203.0.113.2"),
        ip("203.0.113.3"),
    ]));
    let geo = cirquora_core::GeoPolicy {
        allow: vec![cirquora_core::CountryCode::new("DE").unwrap()],
        exclude: vec![],
        strict: true,
    };
    let mut ids = vec![];
    for i in 0..6 {
        let g = geo.clone();
        ids.push(
            make(&env.mgr, &format!("de{i}"), move |p| {
                p.overrides.geo = Some(g)
            })
            .await,
        );
    }
    env.mgr.start_many(&ids).await;
    wait_until(30, "settled", || {
        ids.iter()
            .filter(|i| env.mgr.get_proxy(i).unwrap().status.state == HealthState::Degraded)
            .count()
            >= 3
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let views: Vec<_> = ids.iter().map(|i| env.mgr.get_proxy(i).unwrap()).collect();
    let distinct: BTreeSet<_> = views
        .iter()
        .filter_map(|v| v.status.exit.as_ref().and_then(|e| e.ip))
        .collect();
    assert!(distinct.len() <= 3);
    let unique = views
        .iter()
        .filter(|v| v.status.exit_unique == Some(true))
        .count();
    let degraded: Vec<_> = views
        .iter()
        .filter(|v| v.status.state == HealthState::Degraded)
        .collect();
    assert!(unique <= 3, "cannot have more unique endpoints than exits");
    assert!(
        degraded.len() >= 3,
        "at least 3 endpoints cannot be unique: {}",
        degraded.len()
    );
    for d in &degraded {
        assert_eq!(d.status.last_error.as_deref(), Some(NO_UNIQUE_EXIT));
        assert_eq!(
            d.status.exit_unique,
            Some(false),
            "no false uniqueness claims"
        );
    }
    // every claimed-unique endpoint really has a distinct IP
    let uniq_ips: Vec<_> = views
        .iter()
        .filter(|v| v.status.exit_unique == Some(true))
        .filter_map(|v| v.status.exit.as_ref().and_then(|e| e.ip))
        .collect();
    assert_eq!(
        uniq_ips.len(),
        uniq_ips.iter().collect::<BTreeSet<_>>().len()
    );
    env.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn global_refresh_re_establishes_uniqueness() {
    let env = rot_env(|_| {}).await;
    env.engine.set_exit_pool(Some(
        (1..=100).map(|i| ip(&format!("203.0.113.{i}"))).collect(),
    ));
    let mut ids = vec![];
    for i in 0..6 {
        ids.push(make(&env.mgr, &format!("e{i}"), |_| {}).await);
    }
    env.mgr.start_many(&ids).await;
    wait_until(20, "unique", || {
        ids.iter()
            .all(|i| env.mgr.get_proxy(i).unwrap().status.exit_unique == Some(true))
    })
    .await;
    let eng: &Arc<MockEngine> = &env.engine;
    let g0 = eng.generation(ids[0].as_str());
    env.mgr.refresh_circuits().await.unwrap();
    assert!(eng.generation(ids[0].as_str()) > g0);
    // The flags of the previous round are still set right after the refresh, so "all unique"
    // alone can be satisfied by stale state while endpoints are mid-rotation. Wait for one
    // consistent snapshot in which every endpoint is unique AND the exits are 6 distinct IPs.
    wait_until(30, "unique again, 6 distinct exits", || {
        let views: Vec<_> = ids.iter().map(|i| env.mgr.get_proxy(i).unwrap()).collect();
        let ips: BTreeSet<_> = views
            .iter()
            .filter_map(|v| v.status.exit.as_ref().and_then(|e| e.ip))
            .collect();
        views.iter().all(|v| v.status.exit_unique == Some(true)) && ips.len() == 6
    })
    .await;
    env.mgr.shutdown().await;
}
