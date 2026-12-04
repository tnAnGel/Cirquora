//! Auto-recover ("Автоподъём при сбое") against the deterministic mock engine: a failed endpoint
//! that the user still wants running comes back on its own (long-tail cadence, never giving up),
//! while anything the user stopped stays stopped - user stop, group stop, engine stop, delete,
//! shutdown / daemon restart - and failure signals arriving while stopped are not failures.

mod common;
use cirquora_core::*;
use cirquora_daemon::Manager;
use cirquora_ipc::ActivityQueryParams;
use common::*;
use std::time::Duration;

async fn make(mgr: &Manager, name: &str, rec: RecoverySettings) -> ProxyId {
    let mut p = new_proxy(mgr, name).await;
    p.overrides.recovery = Some(rec);
    mgr.create_proxy(p).await.unwrap().config.id
}

fn state(mgr: &Manager, id: &ProxyId) -> HealthState {
    mgr.get_proxy(id).unwrap().status.state
}

/// Take the endpoint to `Failed` (engine cannot start, then dies) and keep it broken.
async fn break_it(e: &Env, id: &ProxyId) {
    e.engine.set_fail_start(true);
    e.engine.crash("simulated engine process exit");
    wait_state(&e.mgr, id, |s| s == HealthState::Failed, 20).await;
}

async fn log_has(mgr: &Manager, id: &ProxyId, needle: &str) -> bool {
    for _ in 0..40 {
        let q = ActivityQueryParams {
            proxy: Some(id.clone()),
            text: Some(needle.into()),
            ..Default::default()
        };
        if !mgr.activity_query(&q).is_empty() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn failed_endpoint_auto_recovers_and_logs_it() {
    let e = env().await;
    let id = make(&e.mgr, "p3", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    break_it(&e, &id).await;
    // The UI hint: a next attempt is planned and visible.
    let st = e.mgr.get_proxy(&id).unwrap().status;
    let at = st
        .next_retry_at
        .expect("next_retry_at while Failed with auto-recover");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!(at >= now - 1 && at <= now + 5, "at={at} now={now}");
    // Still broken: it keeps trying (never gives up) and stays Failed in between.
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_ne!(state(&e.mgr, &id), HealthState::Healthy);
    // Cause goes away -> it comes back without any user action.
    e.engine.set_fail_start(false);
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 20).await;
    assert!(e.mgr.get_proxy(&id).unwrap().status.next_retry_at.is_none());
    assert!(log_has(&e.mgr, &id, "auto-recovered").await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn auto_recover_off_stays_failed_even_after_the_cause_is_gone() {
    let e = env().await;
    let id = make(&e.mgr, "p3", fast_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    break_it(&e, &id).await;
    assert!(e.mgr.get_proxy(&id).unwrap().status.next_retry_at.is_none());
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(state(&e.mgr, &id), HealthState::Failed);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn user_stop_stays_stopped_despite_failure_events() {
    let e = env().await;
    let id = make(&e.mgr, "a", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    let port = e.mgr.get_proxy(&id).unwrap().config.listen_port;
    e.mgr.stop_proxy(&id, false).await.unwrap();
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    // Failure events while stopped: engine crashes, cannot start, comes back.
    e.engine.set_fail_start(true);
    e.engine.crash("late failure while stopped");
    tokio::time::sleep(Duration::from_millis(700)).await;
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    assert!(port_is_free(port).await);
    assert!(!log_has(&e.mgr, &id, "auto-recover").await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn user_stop_of_a_failed_endpoint_cancels_the_retry() {
    let e = env().await;
    let id = make(&e.mgr, "a", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    break_it(&e, &id).await;
    e.mgr.stop_proxy(&id, false).await.unwrap();
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    assert!(e.mgr.get_proxy(&id).unwrap().status.next_retry_at.is_none());
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn stopped_state_survives_a_daemon_restart() {
    let e = env().await;
    let id = make(&e.mgr, "a", auto_recovery(2)).await; // not auto_start
    let id2 = make(&e.mgr, "b", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    e.mgr.start_proxy(&id2).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    wait_state(&e.mgr, &id2, |s| s == HealthState::Healthy, 30).await;
    e.mgr.stop_proxy(&id2, false).await.unwrap(); // "b": stopped by the user
                                                  // Restart the daemon; "a" was running but is not auto_start, "b" was stopped.
    let e = reopen(e).await;
    let out = e.mgr.recover().await;
    assert_eq!(out.attempted, 0);
    for pid in [&id, &id2] {
        assert_eq!(state(&e.mgr, pid), HealthState::Stopped);
    }
    // Failure events after the restart do not revive anything either.
    e.engine.set_fail_start(true);
    e.engine.crash("after restart");
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(900)).await;
    for pid in [&id, &id2] {
        assert_eq!(state(&e.mgr, pid), HealthState::Stopped);
    }
    // An explicit start works again, and is wanted from then on.
    e.mgr.start_proxy(&id2).await.unwrap();
    assert!(state(&e.mgr, &id2).is_serving());
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn group_stop_is_a_user_stop() {
    let e = env().await;
    let g = GroupConfig {
        id: GroupId::new(),
        name: "g".into(),
        defaults: Overridable {
            recovery: Some(auto_recovery(2)),
            ..Default::default()
        },
    };
    e.mgr.upsert_group(g.clone()).await.unwrap();
    let mut ids = vec![];
    for n in ["a", "b"] {
        let mut p = new_proxy(&e.mgr, n).await;
        p.group = Some(g.id.clone());
        ids.push(e.mgr.create_proxy(p).await.unwrap().config.id);
    }
    for id in &ids {
        // inherited from the group
        assert!(e.mgr.get_proxy(id).unwrap().effective.recovery.auto_recover);
    }
    for (_, r) in e.mgr.start_many(&ids).await {
        r.unwrap();
    }
    for id in &ids {
        wait_state(&e.mgr, id, |s| s == HealthState::Healthy, 30).await;
    }
    for (_, r) in e.mgr.stop_many(&ids).await {
        r.unwrap();
    }
    e.engine.set_fail_start(true);
    e.engine.crash("after group stop");
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(900)).await;
    for id in &ids {
        assert_eq!(state(&e.mgr, id), HealthState::Stopped);
    }
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn engine_stop_keeps_endpoints_stopped_until_started_by_the_user() {
    let e = env().await;
    let id = make(&e.mgr, "a", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    e.mgr.engine_stop().await.unwrap();
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    // Starting the engine again does not bring the endpoint back (the user stopped it).
    e.mgr.engine_start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(state(&e.mgr, &id), HealthState::Stopped);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn user_start_after_failed_resets_and_recovers_at_once() {
    let e = env().await;
    // Long-tail far away (the test supervisor uses 150..250 ms; a user start must not wait for it).
    let id = make(&e.mgr, "a", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    break_it(&e, &id).await;
    e.engine.set_fail_start(false);
    e.mgr.start_proxy(&id).await.unwrap();
    assert!(state(&e.mgr, &id).is_serving());
    assert!(e.mgr.get_proxy(&id).unwrap().status.next_retry_at.is_none());
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn auto_recover_can_be_switched_while_failed() {
    let e = env().await;
    let id = make(&e.mgr, "a", fast_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    break_it(&e, &id).await;
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(state(&e.mgr, &id), HealthState::Failed);
    // The user switches the option on: the endpoint is revived without a restart of anything.
    let mut cfg = e.mgr.get_proxy(&id).unwrap().config;
    cfg.overrides.recovery = Some(auto_recovery(2));
    e.mgr.update_proxy(cfg).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 20).await;
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn rotation_and_restart_are_not_failures() {
    let e = env().await;
    let id = make(&e.mgr, "a", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    e.mgr
        .rotate_ip(std::slice::from_ref(&id), true)
        .await
        .unwrap();
    assert!(state(&e.mgr, &id).is_serving());
    e.mgr.restart_proxy(&id).await.unwrap();
    assert!(state(&e.mgr, &id).is_serving());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!log_has(&e.mgr, &id, "auto-recover").await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn delete_and_shutdown_leave_nothing_behind() {
    let e = env().await;
    let id = make(&e.mgr, "a", auto_recovery(2)).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    break_it(&e, &id).await;
    let port = e.mgr.get_proxy(&id).unwrap().config.listen_port;
    e.mgr.delete_proxy(&id).await.unwrap();
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(e.mgr.get_proxy(&id).is_err());
    assert!(port_is_free(port).await);
    e.mgr.shutdown().await;
}
