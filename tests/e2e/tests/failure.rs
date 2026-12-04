//! In-process failure injection through `MockEngine` (internet loss / restoration, engine
//! death) on the real `Manager`, observed through the public IPC DTOs.

use cirquora_core::{HealthState, Protocol, ProxyConfig, RecoverySettings};
use cirquora_daemon::{Manager, ManagerConfig};
use cirquora_engine::{MockBehavior, MockEngine, TorEngine};
use cirquora_health::{IntervalConfig, PassiveConfig, SupervisorConfig};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod common;

fn fast_supervisor() -> SupervisorConfig {
    SupervisorConfig {
        interval: IntervalConfig {
            fast: Duration::from_millis(30),
            normal: Duration::from_millis(50),
            max: Duration::from_millis(100),
            growth: 1.2,
            jitter_ratio: 0.1,
        },
        passive: PassiveConfig::default(),
        probe_timeout: Duration::from_secs(2),
        start_timeout: Duration::from_secs(10),
        stop_timeout: Duration::from_secs(3),
        failure_threshold: 2,
        healthy_reset_after: Duration::from_secs(1),
        ..SupervisorConfig::default()
    }
}

struct Env {
    _dir: tempfile::TempDir,
    mgr: Manager,
    engine: Arc<MockEngine>,
}

async fn env() -> Env {
    let dir = common::short_tempdir();
    let engine = MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_millis(5),
        ..MockBehavior::default()
    });
    let mut c = ManagerConfig::new(dir.path().join("cirquora.db"), engine.clone());
    c.supervisor = Some(fast_supervisor());
    c.engine_retry_cooldown = Duration::from_millis(10);
    c.proxy_shutdown_grace = Duration::from_millis(300);
    let mgr = Manager::open(c).await.unwrap();
    Env {
        _dir: dir,
        mgr,
        engine,
    }
}

async fn new_endpoint(e: &Env, name: &str, attempts: u32) -> (cirquora_core::ProxyId, u16) {
    let port = common::free_port();
    let mut p = ProxyConfig::new(name, port, Protocol::Socks5);
    p.overrides.recovery = Some(RecoverySettings {
        enabled: true,
        max_attempts: attempts,
        base_backoff_ms: 30,
        max_backoff_ms: 100,
        // These scenarios pin the bounded, sticky-Failed behaviour.
        auto_recover: false,
    });
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    (id, port)
}

async fn wait_state(
    e: &Env,
    id: &cirquora_core::ProxyId,
    secs: u64,
    f: impl Fn(HealthState) -> bool,
) -> HealthState {
    let t = Instant::now();
    loop {
        let s = e.mgr.get_proxy(id).unwrap().status.state;
        if f(s) {
            return s;
        }
        assert!(
            t.elapsed() < Duration::from_secs(secs),
            "timeout, last state {s:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn internet_loss_degrades_fails_closed_and_recovers_on_restore() {
    let e = env().await;
    let (id, port) = new_endpoint(&e, "net", 200).await;
    wait_state(&e, &id, 5, |s| s == HealthState::Healthy).await;
    assert!(common::serves(port).await);

    // Internet goes away: circuits cannot be built (probe + connect fail).
    e.engine.set_fail_connect(true);
    let s = wait_state(&e, &id, 10, |s| s.is_problem()).await;
    assert!(s.is_problem(), "{s:?}");
    // Fail closed: no data flows while the network is down.
    assert!(
        !common::serves(port).await,
        "must not pass traffic while the engine cannot connect"
    );
    let n_connects = e.engine.connects.load(std::sync::atomic::Ordering::SeqCst);
    assert!(!common::serves(port).await);
    assert_eq!(
        e.engine.connects.load(std::sync::atomic::Ordering::SeqCst),
        n_connects
    );

    // Internet returns: the endpoint heals without any user action.
    e.engine.set_fail_connect(false);
    wait_state(&e, &id, 15, |s| s == HealthState::Healthy).await;
    assert!(common::serves(port).await);
    e.mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn engine_outage_with_failing_bootstrap_recovers_automatically_when_network_returns() {
    let e = env().await;
    let (a, pa) = new_endpoint(&e, "a", 500).await;
    let (b, pb) = new_endpoint(&e, "b", 500).await;
    wait_state(&e, &a, 5, |s| s == HealthState::Healthy).await;
    wait_state(&e, &b, 5, |s| s == HealthState::Healthy).await;

    // Total outage: the client dies and cannot re-bootstrap.
    e.engine.set_fail_start(true);
    e.engine.stop().await.unwrap();
    wait_state(&e, &a, 10, |s| {
        s == HealthState::Recovering || s == HealthState::Failed
    })
    .await;
    wait_state(&e, &b, 10, |s| {
        s == HealthState::Recovering || s == HealthState::Failed
    })
    .await;
    assert!(!common::serves(pa).await && !common::serves(pb).await);
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Restoration.
    e.engine.set_fail_start(false);
    wait_state(&e, &a, 20, |s| s == HealthState::Healthy).await;
    wait_state(&e, &b, 20, |s| s == HealthState::Healthy).await;
    assert!(common::serves(pa).await && common::serves(pb).await);
    e.mgr.shutdown().await;
    assert!(common::port_free(pa) && common::port_free(pb));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_failing_endpoint_does_not_affect_a_healthy_neighbour() {
    let e = env().await;
    let (_a, pa) = new_endpoint(&e, "good", 50).await;
    // Strict geo that no mock country satisfies: this endpoint can never work.
    let port = common::free_port();
    let mut p = ProxyConfig::new("nowhere", port, Protocol::Socks5);
    p.overrides.geo = Some(cirquora_core::GeoPolicy {
        allow: vec![cirquora_core::CountryCode::new("JP").unwrap()],
        exclude: vec![],
        strict: true,
    });
    let bad = e.mgr.create_proxy(p).await.unwrap().config.id;
    let _ = e.mgr.start_proxy(&bad).await;
    for _ in 0..20 {
        assert!(common::serves(pa).await, "healthy endpoint keeps serving");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !common::serves(port).await,
        "strict geo with no exit fails closed"
    );
    e.mgr.shutdown().await;
}
