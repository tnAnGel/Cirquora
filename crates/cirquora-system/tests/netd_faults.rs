//! Order invariant and I1 / I6 / I8 over the netd mock backend's packet-permit model, with fault injection at every step.
mod common;

use cirquora_core::{ProtectionState, SystemState};
use cirquora_netd::mock::{Fault, FaultWhen};
use cirquora_netd::Posture;
use cirquora_system::{SystemError, SystemEvent};
use common::*;
use std::time::Duration;

async fn scenario(name: &str, setup: impl FnOnce(&Rig)) {
    let rig = Rig::new(true);
    setup(&rig);
    let r = rig.ctl.connect().await;
    let armed_now = rig.mock.state().fw != Posture::Disarmed;
    if r.is_ok() {
        let _ = rig
            .ctl
            .wait_for(Duration::from_millis(700), |s| {
                s.state == SystemState::Connected
            })
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    } else if armed_now {
        // I8: a failed connect with rules installed leaves the network BLOCKED and says so.
        let st = rig.ctl.status();
        assert!(
            matches!(st.state, SystemState::Failed { .. }),
            "{name}: {st:?}"
        );
        assert!(
            !matches!(st.protection, ProtectionState::Off | ProtectionState::Armed),
            "{name}: protection must not look off/armed after a failed connect: {:?}",
            st.protection
        );
        assert!(
            !rig.mock.direct_permitted(),
            "{name}: direct traffic permitted after failed connect"
        );
    }
    assert!(
        rig.mock.leaks().is_empty(),
        "{name}: leak after connect: {:?}",
        rig.mock.leaks()
    );

    let _ = rig.ctl.disconnect(false).await;
    assert!(
        rig.mock.leaks().is_empty(),
        "{name}: leak after disconnect: {:?}",
        rig.mock.leaks()
    );

    // Always recoverable: heal the helper, restore, machine is clean; twice (idempotent, I10).
    rig.mock.revive();
    rig.mock.clear_faults();
    rig.ctl
        .restore()
        .await
        .unwrap_or_else(|e| panic!("{name}: restore: {e}"));
    rig.ctl.restore().await.unwrap();
    assert!(
        clean(&rig.mock),
        "{name}: not clean: {:?}",
        rig.mock.state()
    );
    assert_eq!(rig.ctl.status().state, SystemState::Disconnected, "{name}");
    assert!(
        rig.mock.leaks().is_empty(),
        "{name}: leaks {:?}",
        rig.mock.leaks()
    );
    assert_legal_chain(&rig.ev());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fault_at_every_step_never_opens_a_window() {
    let ops = [
        "arm_protection",
        "prepare",
        "verify",
        "status",
        "unblock",
        "block",
        "teardown",
        "disarm",
        "restore",
    ];
    let mut n = 0;
    for op in ops {
        for nth in [1usize, 2] {
            let mut whens = vec![FaultWhen::Before, FaultWhen::After];
            if op == "prepare" || op == "teardown" {
                whens.extend([
                    FaultWhen::AfterSubstep(0),
                    FaultWhen::AfterSubstep(1),
                    FaultWhen::AfterSubstep(2),
                ]);
            }
            for when in whens {
                let name = format!("{op}#{nth} {when:?}");
                let f = Fault::new(op, nth, when);
                scenario(&name, |r| r.mock.inject(f)).await;
                n += 1;
            }
        }
    }
    assert!(n >= 40, "matrix ran {n} scenarios");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helper_dying_after_any_number_of_calls_never_opens_a_window() {
    for k in 0..=40usize {
        scenario(&format!("kill_after({k})"), |r| r.mock.kill_after(k)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helper_missing_is_a_typed_error_with_its_event() {
    let rig = Rig::new(true);
    rig.mock.kill_after(0);
    let e = rig.ctl.connect().await.unwrap_err();
    assert_eq!(e.code(), "helper_missing", "{e}");
    assert!(matches!(e, SystemError::HelperMissing(_)));
    tokio::time::sleep(Duration::from_millis(50)).await; // event collector task
    assert_eq!(
        rig.count_ev(|e| matches!(e, SystemEvent::HelperMissing { .. })),
        1
    );
    let st = rig.ctl.status();
    assert!(matches!(st.state, SystemState::Failed { .. }));
    assert!(
        st.last_error
            .as_deref()
            .unwrap_or("")
            .starts_with("helper_missing"),
        "{:?}",
        st.last_error
    );
    // Nothing was installed, so nothing can be claimed protected.
    assert!(!matches!(st.protection, ProtectionState::Armed));
    // restore also reports it, never pretends.
    assert_eq!(
        rig.ctl.restore().await.unwrap_err().code(),
        "helper_missing"
    );
    rig.mock.revive();
    rig.ctl.restore().await.unwrap();
    assert_eq!(rig.ctl.status().state, SystemState::Disconnected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn verification_that_does_not_show_the_rules_fails_closed() {
    let rig = Rig::new(true);
    // Verification claims the default-deny rule is missing: the connect must fail, the rules stay (blocking).
    rig.mock
        .set_verify_mutator(Some(Box::new(|r| r.default_deny = false)));
    let e = rig.ctl.connect().await.unwrap_err();
    assert_eq!(e.code(), "netd_failed", "{e}");
    let st = rig.ctl.status();
    assert!(matches!(st.state, SystemState::Failed { .. }));
    assert!(
        matches!(st.protection, ProtectionState::Blocking { .. }),
        "{:?}",
        st.protection
    );
    assert!(!rig.mock.direct_permitted());
    assert_eq!(
        rig.ops("unblock"),
        0,
        "never permitted the tunnel on an unverified state"
    );
    // The user can retry once the helper verifies, from Failed.
    rig.mock.set_verify_mutator(None);
    rig.ctl.connect().await.unwrap();
    rig.wait_connected().await;
    assert!(rig.mock.leaks().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tun_acquisition_failure_leaves_the_network_blocked_when_protected() {
    let rig = Rig::new(true);
    rig.tun.fail_next(1);
    let e = rig.ctl.connect().await.unwrap_err();
    assert_eq!(e.code(), "tun");
    assert_eq!(rig.mock.state().fw, Posture::Blocking, "I8: stays blocked");
    assert!(!rig.mock.direct_permitted());
    assert!(matches!(
        rig.ctl.status().protection,
        ProtectionState::Blocking { .. }
    ));
    // Disconnect gives the machine back (explicit user action).
    rig.ctl.disconnect(false).await.unwrap();
    assert!(clean(&rig.mock));
    assert_eq!(rig.ctl.status().state, SystemState::Disconnected);

    // Without protection a failed connect rolls the tunnel back completely.
    let rig = Rig::new(false);
    rig.tun.fail_next(1);
    assert!(rig.ctl.connect().await.is_err());
    assert!(clean(&rig.mock), "{:?}", rig.mock.state());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn order_of_helper_operations_is_the_documented_one() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.ctl.disconnect(false).await.unwrap();
    let ops: Vec<String> = rig
        .mock
        .ok_ops()
        .into_iter()
        .filter(|o| o != "status" && o != "verify")
        .collect();
    let pos = |n: &str| {
        ops.iter()
            .position(|o| o == n)
            .unwrap_or_else(|| panic!("{n} missing in {ops:?}"))
    };
    assert!(pos("arm_protection") < pos("prepare"), "{ops:?}");
    assert!(pos("prepare") < pos("unblock"), "{ops:?}");
    let last = |n: &str| ops.iter().rposition(|o| o == n).unwrap();
    assert!(last("unblock") < last("block"), "{ops:?}");
    assert!(last("block") < last("teardown"), "{ops:?}");
    assert!(last("teardown") < last("disarm"), "{ops:?}");
    assert!(rig.mock.leaks().is_empty());
    assert!(clean(&rig.mock));
    assert!(
        rig.mock.direct_permitted(),
        "after an explicit disconnect the network is back"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rules_that_vanish_or_change_under_us_are_repaired_fail_closed() {
    use cirquora_netd::NetBackend;
    let rig = Rig::new(true);
    rig.up().await;
    // Another program flushes our rules (backend-level, bypassing the engine).
    let ctx = cirquora_netd::OpCtx::new(
        false,
        std::sync::Arc::new(cirquora_netd::ScriptedRunner::default()),
    );
    rig.mock.disarm(&ctx).await.unwrap();
    assert_eq!(rig.mock.state().fw, Posture::Disarmed);
    let st = rig
        .ctl
        .wait_for(Duration::from_secs(5), |_| {
            rig.mock.state().fw == Posture::Armed
        })
        .await;
    assert!(st.is_some(), "controller re-armed the rules");
    assert_eq!(
        rig.count_ev(|e| matches!(e, SystemEvent::ProtectionRepaired { .. })),
        1
    );
    rig.wait_connected().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leak_finding_closes_the_tunnel_and_is_reported() {
    use cirquora_netd::{LeakFinding, LeakKind};
    let rig = Rig::new(true);
    rig.up().await;
    rig.mock.set_verify_mutator(Some(Box::new(|r| {
        r.leaks.push(LeakFinding {
            kind: LeakKind::RouteBypass,
            detail: "route bypasses the tun".into(),
        })
    })));
    let st = rig.wait_state(5, |s| *s == SystemState::Blocked).await;
    assert!(matches!(st.protection, ProtectionState::Blocking { .. }));
    assert_eq!(rig.mock.state().fw, Posture::Blocking);
    assert!(rig.count_ev(|e| matches!(e, SystemEvent::LeakFinding { .. })) >= 1);
}
