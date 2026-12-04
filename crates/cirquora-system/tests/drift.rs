//! Drift (routes / DNS / TUN / kill switch changed by someone else), wake detection and network-change signals,
//! against the netd mock. Repairs always go to the safe side first: no test may ever see a leak.
mod common;

use cirquora_core::{ProtectionState, SystemState};
use cirquora_netd::Posture;
use cirquora_system::{MemTunProvider, SystemEvent, WallClock};
use cirquora_tunstack::testkit::ClientHost;
use common::*;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Clock(AtomicI64);
impl WallClock for Clock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
            + self.0.load(Ordering::SeqCst)
    }
}

async fn wait_ev(rig: &Rig, secs: u64, f: impl Fn(&SystemEvent) -> bool) -> SystemEvent {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(e) = rig.ev().into_iter().find(|e| f(e)) {
            return e;
        }
        assert!(
            std::time::Instant::now() < end,
            "event never came: {:?}",
            rig.ev()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn assert_never_unprotected(rig: &Rig) {
    assert!(rig.mock.leaks().is_empty(), "leak: {:?}", rig.mock.leaks());
    let st = rig.ctl.status();
    assert!(
        !matches!(st.protection, ProtectionState::Off),
        "protection must never look off: {st:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn network_change_signal_repairs_drifted_routes() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.mock.tamper_routes_gone();
    assert!(!rig.mock.state().routes);
    rig.ctl.notify_network_change();
    let e = wait_ev(&rig, 5, |e| matches!(e, SystemEvent::DriftDetected { .. })).await;
    let SystemEvent::DriftDetected {
        reason, reprepared, ..
    } = e
    else {
        unreachable!()
    };
    assert!(reprepared);
    assert!(
        reason.contains("network change") || reason.contains("periodic"),
        "{reason}"
    );
    assert!(rig.mock.state().routes, "routes re-installed");
    rig.wait_connected().await;
    assert_never_unprotected(&rig);
    rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn periodic_reconcile_finds_drift_without_any_signal() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.mock.tamper_routes_gone();
    let e = wait_ev(&rig, 5, |e| matches!(e, SystemEvent::DriftDetected { .. })).await;
    let SystemEvent::DriftDetected { reason, .. } = e else {
        unreachable!()
    };
    assert_eq!(reason, "periodic check");
    assert!(rig.mock.state().routes);
    assert_never_unprotected(&rig);
    rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flushed_rules_are_reasserted_blocking_first_and_never_open_a_window() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.mock.tamper_flush();
    rig.ctl.notify_network_change();
    // Either the measurement path or the helper's reconcile re-arms; both go to Blocking, not Armed.
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while rig.mock.state().fw == Posture::Disarmed {
        assert!(std::time::Instant::now() < end, "rules never re-installed");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        rig.count_ev(|e| matches!(
            e,
            SystemEvent::ProtectionRepaired { .. }
                | SystemEvent::DriftDetected { rearmed: true, .. }
        )) >= 1
            || {
                tokio::time::sleep(Duration::from_millis(100)).await;
                rig.count_ev(|e| {
                    matches!(
                        e,
                        SystemEvent::ProtectionRepaired { .. }
                            | SystemEvent::DriftDetected { rearmed: true, .. }
                    )
                }) >= 1
            }
    );
    rig.wait_connected().await; // hysteresis, then the permit is measured again
    assert_never_unprotected(&rig);
    assert_eq!(rig.mock.state().fw, Posture::Armed);
    rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_vanished_tun_is_recreated_and_the_stack_gets_a_new_device() {
    let rig = Rig::new(true);
    rig.up().await;
    let _old = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    rig.mock.tamper_tun_gone();
    rig.ctl.notify_network_change();
    wait_ev(&rig, 5, |e| {
        matches!(
            e,
            SystemEvent::DriftDetected {
                tun_recreated: true,
                ..
            }
        )
    })
    .await;
    assert!(rig.mock.state().tun_up);
    // The session survived (no tunnel_lost) and a fresh device carries traffic again.
    rig.wait_connected().await;
    assert!(!matches!(
        rig.ctl.status().state,
        SystemState::Failed { .. }
    ));
    let peer = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let host = ClientHost::start(peer, 16 * 1024);
    let s = host
        .connect("93.184.216.34:443".parse().unwrap())
        .await
        .unwrap();
    let (mut r, mut w) = tokio::io::split(s);
    w.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(10), r.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"ping");
    assert_never_unprotected(&rig);
    rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wall_clock_jump_is_a_wake_and_triggers_reverification() {
    let clock = Arc::new(Clock(AtomicI64::new(0)));
    let c2 = clock.clone();
    let rig = Rig::build(
        settings(true),
        cirquora_netd::MockBackend::shared(),
        |rec, _| rec as Arc<dyn cirquora_engine::TorEngine>,
        move |b| b.wall_clock(c2),
    );
    rig.up().await;
    let reconciles_before = rig.mock.events().len();
    rig.mock.tamper_routes_gone();
    clock.0.store(3_600_000, Ordering::SeqCst); // the machine "slept" for an hour
    let w = wait_ev(&rig, 5, |e| matches!(e, SystemEvent::WakeDetected { .. })).await;
    let SystemEvent::WakeDetected { slept_ms } = w else {
        unreachable!()
    };
    assert!(slept_ms > 3_000_000, "{slept_ms}");
    wait_ev(&rig, 5, |e| matches!(e, SystemEvent::DriftDetected { .. })).await;
    assert!(rig.mock.state().routes);
    assert!(rig.mock.events().len() > reconciles_before);
    rig.wait_connected().await;
    assert_never_unprotected(&rig);
    // A steady clock afterwards triggers nothing more.
    let wakes = rig.count_ev(|e| matches!(e, SystemEvent::WakeDetected { .. }));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        rig.count_ev(|e| matches!(e, SystemEvent::WakeDetected { .. })),
        wakes
    );
    rig.ctl.disconnect(false).await.unwrap();
    let _ = MemTunProvider::new(1500);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_helper_that_fails_the_reconcile_is_reported_not_trusted() {
    use cirquora_netd::mock::{Fault, FaultWhen};
    let rig = Rig::new(true);
    rig.up().await;
    // Routes gone AND the repair (prepare) fails: the unrepaired drift is surfaced, the network stays blocked or
    // protected, never opened.
    rig.mock.tamper_routes_gone();
    let n = rig.ops("prepare");
    rig.mock
        .inject(Fault::new("prepare", n + 1, FaultWhen::Before));
    rig.ctl.notify_network_change();
    let e = wait_ev(
        &rig,
        5,
        |e| matches!(e, SystemEvent::DriftDetected { errors, .. } if !errors.is_empty()),
    )
    .await;
    assert!(matches!(e, SystemEvent::DriftDetected { .. }));
    assert_never_unprotected(&rig);
    // The next periodic check repairs it.
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !rig.mock.state().routes {
        assert!(std::time::Instant::now() < end, "never repaired");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_never_unprotected(&rig);
    rig.ctl.disconnect(false).await.unwrap();
}
