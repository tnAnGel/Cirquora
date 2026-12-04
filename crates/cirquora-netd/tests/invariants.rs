mod common;
use cirquora_netd::mock::{Fault, FaultWhen};
use cirquora_netd::*;
use common::*;
use rand::{Rng, SeedableRng};
use std::sync::Arc;

fn engine() -> (Engine, Arc<MockBackend>) {
    let m = MockBackend::shared();
    (Engine::new(m.clone()), m)
}

#[tokio::test]
async fn happy_path_order_and_postures() {
    let (e, m) = engine();
    let o = e.connect(&sample_plan()).await.unwrap();
    assert_eq!(o.posture, Posture::Blocking);
    assert!(!m.direct_permitted());
    e.tor_usable().await.unwrap();
    assert_eq!(m.state().fw, Posture::Armed);
    e.tor_unusable().await.unwrap();
    assert_eq!(m.state().fw, Posture::Blocking);
    e.disconnect(DisconnectOptions::default()).await.unwrap();
    assert_eq!(
        m.ok_ops()
            .iter()
            .filter(|o| *o != "status" && *o != "verify")
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            "arm_protection",
            "prepare",
            "unblock",
            "block",
            "block",
            "teardown",
            "disarm"
        ]
    );
    assert!(m.leaks().is_empty());
    assert!(
        m.direct_permitted(),
        "after an explicit disconnect the network is back"
    );
}

#[tokio::test]
async fn detector_catches_wrong_order() {
    // Raw backend (no Engine): prepare before arm must be flagged by the permit model.
    let m = MockBackend::new();
    let ctx = OpCtx::new(false, Arc::new(ScriptedRunner::default()));
    m.prepare(&sample_plan(), &ctx).await.unwrap();
    assert!(!m.leaks().is_empty());
}

#[tokio::test]
async fn guards_refuse_unsafe_order() {
    let (e, m) = engine();
    assert!(matches!(
        e.prepare(&sample_plan()).await,
        Err(NetdError::Order(_))
    ));
    assert!(matches!(e.block().await, Err(NetdError::Order(_))));
    e.connect(&sample_plan()).await.unwrap();
    assert!(
        matches!(e.disarm(false).await, Err(NetdError::Order(_))),
        "tunnel still up"
    );
    assert!(m.leaks().is_empty());
}

#[tokio::test]
async fn failure_at_every_step_never_opens_a_window() {
    for (op, when) in [
        ("arm_protection", FaultWhen::Before),
        ("arm_protection", FaultWhen::After),
        ("prepare", FaultWhen::Before),
        ("prepare", FaultWhen::AfterSubstep(0)),
        ("prepare", FaultWhen::AfterSubstep(1)),
        ("prepare", FaultWhen::After),
        ("verify", FaultWhen::Before),
    ] {
        let (e, m) = engine();
        m.inject(Fault::new(op, 1, when.clone()));
        let err = e.connect(&sample_plan()).await.unwrap_err();
        assert!(m.leaks().is_empty(), "{op} {when:?}: {:?}", m.leaks());
        if op == "arm_protection" && when == FaultWhen::Before {
            assert_eq!(err.posture, Some(Posture::Disarmed));
        } else {
            assert_eq!(err.posture, Some(Posture::Blocking), "{op} {when:?}");
            assert_eq!(m.state().fw, Posture::Blocking);
            assert!(!m.state().tun_up, "partial tunnel removed");
        }
    }
}

#[tokio::test]
async fn unmeasured_or_leaky_verify_is_not_success() {
    let (e, m) = engine();
    m.set_verify_mutator(Some(Box::new(|r| r.default_deny = false)));
    assert!(e.connect(&sample_plan()).await.is_err());
    assert_eq!(m.state().fw, Posture::Blocking, "stays armed");
    let (e, m) = engine();
    m.set_verify_mutator(Some(Box::new(|r| {
        r.leaks.push(LeakFinding {
            kind: LeakKind::Dns,
            detail: "x".into(),
        })
    })));
    assert!(e.connect(&sample_plan()).await.is_err());
    assert!(m.leaks().is_empty());
}

#[tokio::test]
async fn tor_usable_fails_closed_when_measurement_disagrees() {
    let (e, m) = engine();
    e.connect(&sample_plan()).await.unwrap();
    m.set_verify_mutator(Some(Box::new(|r| r.posture = Posture::Blocking)));
    assert!(e.tor_usable().await.is_err());
    assert_eq!(m.state().fw, Posture::Blocking);
}

#[tokio::test]
async fn disconnect_failure_leaves_protection_armed() {
    let (e, m) = engine();
    e.connect(&sample_plan()).await.unwrap();
    e.tor_usable().await.unwrap();
    m.inject(Fault::new("teardown", 1, FaultWhen::AfterSubstep(1)));
    let err = e
        .disconnect(DisconnectOptions::default())
        .await
        .unwrap_err();
    assert_eq!(err.step, "teardown");
    assert_eq!(m.state().fw, Posture::Blocking);
    assert!(m.leaks().is_empty());
    // retry completes
    e.disconnect(DisconnectOptions::default()).await.unwrap();
    assert!(m.state().fw == Posture::Disarmed && !m.state().tun_up);
}

#[tokio::test]
async fn helper_crash_keeps_rules_and_restore_cleans() {
    let (e, m) = engine();
    e.connect(&sample_plan()).await.unwrap();
    m.kill_after(0);
    assert!(e.disconnect(DisconnectOptions::default()).await.is_err());
    assert_eq!(m.state().fw, Posture::Blocking, "rules survive the helper");
    assert!(m.leaks().is_empty());
    m.revive();
    let r = Engine::new(m.clone()).restore().await.unwrap();
    assert!(!r.already_clean && !r.removed.is_empty());
    assert!(m.state().fw == Posture::Disarmed && !m.state().tun_up && !m.state().dns);
}

#[tokio::test]
async fn restore_is_idempotent() {
    let (e, _m) = engine();
    e.connect(&sample_plan()).await.unwrap();
    let a = e.restore().await.unwrap();
    assert!(!a.already_clean);
    let b = e.restore().await.unwrap();
    assert!(b.already_clean && b.removed.is_empty());
    let c = e.restore().await.unwrap();
    assert_eq!(b.removed, c.removed);
}

#[tokio::test]
async fn unprotected_session_connects_without_rules() {
    let (e, m) = engine();
    let mut p = sample_plan();
    p.ip_protection = false;
    let o = e.connect(&p).await.unwrap();
    assert_eq!(o.posture, Posture::Disarmed);
    assert!(matches!(e.tor_unusable().await, Err(NetdError::Order(_))));
    e.disconnect(DisconnectOptions::default()).await.unwrap();
    assert!(m.direct_permitted());
}

#[tokio::test]
async fn set_protection_toggle() {
    let (e, m) = engine();
    let mut p = sample_plan();
    p.ip_protection = false;
    e.connect(&p).await.unwrap();
    e.set_protection(true, &p.protection_plan(false), true)
        .await
        .unwrap();
    assert_eq!(m.state().fw, Posture::Armed);
    e.set_protection(false, &p.protection_plan(false), true)
        .await
        .unwrap();
    assert_eq!(m.state().fw, Posture::Disarmed);
    assert!(m.state().tun_up && !m.direct_permitted());
}

#[tokio::test]
async fn persisted_plan_is_rearmed_blocking_and_cleared_on_disarm() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(store::FileStore::new(dir.path()));
    let m = MockBackend::shared();
    let e = Engine::new(m.clone()).with_store(store.clone());
    e.connect(&sample_plan()).await.unwrap();
    e.tor_usable().await.unwrap();
    assert!(store.path().exists());
    // "reboot": fresh mock (kernel rules gone in the model), fresh engine, same store
    let m2 = MockBackend::shared();
    let e2 = Engine::new(m2.clone()).with_store(store.clone());
    assert!(e2.reapply_persisted().await.unwrap().is_some());
    assert_eq!(m2.state().fw, Posture::Blocking);
    e2.disarm(false).await.unwrap();
    assert!(!store.path().exists());
    assert!(e2.reapply_persisted().await.unwrap().is_none());
}

#[tokio::test]
async fn dry_run_golden_connect_and_restore() {
    let m = MockBackend::shared();
    let e = Engine::new(m.clone()).dry_run(true);
    let o = e.connect(&sample_plan()).await.unwrap();
    let cmds: Vec<String> = o.ops.iter().flat_map(|o| o.commands.clone()).collect();
    assert_eq!(cmds, vec!["+ mock arm_protection", "+ mock prepare"]);
    assert!(!o.report.measured);
    assert_eq!(m.state().fw, Posture::Disarmed, "dry-run changes nothing");
    assert!(m.events().is_empty());
    let r = e.restore().await.unwrap();
    assert!(r.dry_run);
    assert_eq!(r.commands, vec!["+ mock restore"]);
}

#[tokio::test]
async fn dry_run_renders_stdin_scripts_golden() {
    let c = Cmd::new("nft", ["-f", "-"]).with_stdin("add table inet cirquora\nadd chain inet cirquora out { type filter hook output priority 0 ; policy drop ; }\n");
    assert_eq!(
        c.render(),
        "+ nft -f -\n| add table inet cirquora\n| add chain inet cirquora out { type filter hook output priority 0 ; policy drop ; }"
    );
}

/// Random faults and random flow sequences: the permit model must never record a leak.
#[tokio::test]
async fn property_no_leak_under_random_faults() {
    let ops = [
        "arm_protection",
        "prepare",
        "teardown",
        "block",
        "unblock",
        "disarm",
        "verify",
        "status",
    ];
    for seed in 0..600u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let (e, m) = engine();
        for _ in 0..rng.gen_range(0..4) {
            let when = match rng.gen_range(0..4) {
                0 => FaultWhen::Before,
                1 => FaultWhen::After,
                2 => FaultWhen::AfterSubstep(rng.gen_range(0..3)),
                _ => FaultWhen::AfterSubstep(0),
            };
            m.inject(Fault::new(
                ops[rng.gen_range(0..ops.len())],
                rng.gen_range(1..4),
                when,
            ));
        }
        let mut toggled_off = false;
        let plan = sample_plan();
        for _ in 0..rng.gen_range(2..10) {
            match rng.gen_range(0..9) {
                0 | 1 => {
                    let _ = e.connect(&plan).await;
                }
                2 => {
                    let _ = e.tor_usable().await;
                }
                3 => {
                    let _ = e.tor_unusable().await;
                }
                4 => {
                    let _ = e
                        .disconnect(DisconnectOptions {
                            disarm: rng.gen(),
                            full_restore: rng.gen_bool(0.2),
                        })
                        .await;
                }
                5 => {
                    let enable: bool = rng.gen();
                    toggled_off |= !enable;
                    let _ = e
                        .set_protection(enable, &plan.protection_plan(false), rng.gen())
                        .await;
                }
                6 => {
                    let _ = e.update_relay_allowlist(&plan.relay_allowlist).await;
                }
                7 => {
                    if rng.gen_bool(0.3) {
                        m.kill_after(rng.gen_range(0..4));
                    } else {
                        m.revive();
                    }
                }
                _ => {
                    let _ = e.restore().await;
                }
            }
            assert!(m.leaks().is_empty(), "seed {seed}: {:?}", m.leaks());
        }
        if !toggled_off {
            assert_eq!(
                m.disarm_with_tunnel(),
                0,
                "seed {seed}: disarmed with the tunnel up"
            );
        }
        // Whatever happened, the emergency restore always converges to clean.
        m.clear_faults();
        e.restore().await.unwrap();
        let s = m.state();
        assert!(
            s.fw == Posture::Disarmed && !s.tun_up && !s.routes && !s.dns,
            "seed {seed}"
        );
    }
}

/// Raw guarded primitives in random order (what a hostile controller could send).
#[tokio::test]
async fn property_guarded_primitives_never_leak() {
    for seed in 0..400u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(1000 + seed);
        let (e, m) = engine();
        let mut plan = sample_plan();
        let mut allow_up_used = false;
        for _ in 0..rng.gen_range(3..14) {
            plan.ip_protection = rng.gen_bool(0.8);
            match rng.gen_range(0..8) {
                0 => drop(e.arm_protection(&plan.protection_plan(rng.gen())).await),
                1 => drop(e.prepare(&plan).await),
                2 => drop(e.teardown().await),
                3 => drop(e.block().await),
                4 => drop(e.unblock().await),
                5 => {
                    let allow = rng.gen_bool(0.2);
                    allow_up_used |= allow;
                    drop(e.disarm(allow).await)
                }
                6 => drop(e.update_relay_allowlist(&plan.relay_allowlist).await),
                _ => drop(e.verify().await),
            }
            assert!(m.leaks().is_empty(), "seed {seed}: {:?}", m.leaks());
        }
        if !allow_up_used {
            assert_eq!(m.disarm_with_tunnel(), 0);
        }
    }
}
