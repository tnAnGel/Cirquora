//! Hardening that is not about the wire gate: pin enforcement on every arm, the fast liveness check and
//! its `drift` audit record, relays-only engine egress on every backend, connected-subnet LAN.
mod common;
use cirquora_netd::audit::MemAudit;
use cirquora_netd::peer::PeerPolicy;
use cirquora_netd::server::{NetdServer, ServerConfig};
use cirquora_netd::store::MemStore;
use cirquora_netd::validate::sample_plan_for;
use cirquora_netd::*;
use common::*;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn production_engine_refuses_identity_plans_without_a_pin_and_foreign_pins() {
    let mock = MockBackend::shared();
    let e = Engine::new(mock.clone()).with_require_pin(true);
    let p = sample_plan().protection_plan(false);
    let r = e.arm_protection(&p).await;
    assert!(matches!(r, Err(NetdError::Invalid(_))), "{r:?}");
    assert_eq!(mock.state().fw, Posture::Disarmed);
    // with a pin: the pinned identity passes, another one is refused ON EVERY arm
    let pin = config::IdentityPin {
        uids: vec![1000],
        ..Default::default()
    };
    let e = Engine::new(mock.clone())
        .with_require_pin(true)
        .with_identity_pin(pin);
    e.arm_protection(&p).await.unwrap();
    let mut other = p.clone();
    other.identity.uid = Some(1001);
    assert!(e.arm_protection(&other).await.is_err());
    // prepare too
    let mut n = sample_plan();
    n.identity.uid = Some(1001);
    assert!(e.prepare(&n).await.is_err());
}

#[tokio::test]
async fn fast_check_rearms_a_flushed_kill_switch_and_records_drift() {
    let mock = MockBackend::shared();
    let engine = Arc::new(Engine::new(mock.clone()).with_store(Arc::new(MemStore::default())));
    let audit = Arc::new(MemAudit::default());
    let mut c = ServerConfig::new(PeerPolicy::default());
    c.fast_check_every = Some(Duration::from_millis(20));
    c.audit = audit.clone();
    let srv = NetdServer::new(engine.clone(), c);
    engine
        .arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    srv.spawn_reconciler(cancel.clone());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        srv.drift_incidents(),
        0,
        "a healthy kill switch is not drift"
    );
    mock.tamper_flush(); // another tool: `nft flush ruleset`
    let t0 = std::time::Instant::now();
    while mock.state().fw == Posture::Disarmed && t0.elapsed() < Duration::from_secs(2) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    cancel.cancel();
    assert_eq!(
        mock.state().fw,
        Posture::Blocking,
        "re-armed, never `armed`"
    );
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "{:?}",
        t0.elapsed()
    );
    assert_eq!(srv.drift_incidents(), 1);
    let ev = audit.0.lock().unwrap();
    assert!(
        ev.iter()
            .any(|e| e.op == "reconcile" && e.outcome == "drift"),
        "{ev:?}"
    );
}

#[tokio::test]
async fn fast_check_does_not_resurrect_a_plan_the_user_just_removed() {
    let mock = MockBackend::shared();
    let engine = Arc::new(Engine::new(mock.clone()).with_store(Arc::new(MemStore::default())));
    engine
        .arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    engine.restore().await.unwrap(); // clears the store
    assert!(engine.fast_check().await.unwrap().is_none());
    assert_eq!(mock.state().fw, Posture::Disarmed);
}

#[test]
fn macos_and_windows_relays_only_and_dhcp_bound() {
    let p = sample_plan_for(Platform::MacOs).protection_plan(false);
    let a = macos::pfrules::render_anchor_with(
        &p,
        macos::pfrules::PfOpts {
            engine_relays_only: true,
        },
    );
    assert!(!a.contains("cirquora:engine"), "{a}");
    assert!(a.contains("to 203.0.113.7 port 9001 user 1000"), "{a}");
    let any = macos::pfrules::render_anchor(&p);
    let relay_at = any.find("cirquora:relay").unwrap();
    let engine_at = any.find("cirquora:engine").unwrap();
    assert!(
        relay_at < engine_at,
        "relay permits come before the engine's"
    );
    assert!(any.contains("to 255.255.255.255 port 67") && any.contains("to ff02::1:2 port 547"));
    // DNS block before every LAN permit
    assert!(any.find("cirquora:dns").unwrap() < any.find("cirquora:lan").unwrap());

    let mut w = sample_plan().protection_plan(false);
    w.identity = ProcessIdentity {
        app_path: Some(r"C:\Program Files\Cirquora\engine.exe".into()),
        ..Default::default()
    };
    use windows::plan::*;
    let set = build_filter_set_with(
        &w,
        None,
        PlanOpts {
            engine_relays_only: true,
        },
    )
    .unwrap();
    let own: Vec<_> = set.iter().filter(|f| f.group == Group::Own).collect();
    assert!(
        !own.is_empty() && own.iter().all(|f| f.conds.len() == 4),
        "{own:?}"
    );
    let blanket = build_filter_set(&w, None).unwrap();
    let wt = |g: Group| blanket.iter().find(|f| f.group == g).unwrap().weight();
    assert!(
        wt(Group::Relay) > wt(Group::Own),
        "relay allow-list is evaluated before the app permit"
    );
    assert!(
        wt(Group::DnsBlock) > wt(Group::Lan),
        "DNS block above the LAN permit"
    );
    let dhcp = blanket
        .iter()
        .find(|f| f.detail == "dhcp4" && f.layer == Layer::ConnectV4)
        .unwrap();
    assert!(dhcp
        .conds
        .iter()
        .any(|c| matches!(c, Cond::RemoteAddr(a) if a.to_string() == "255.255.255.255/32")));
}

#[test]
fn on_link_lan_is_refused_where_it_is_not_implemented() {
    use backend::BackendPolicy;
    let pol = BackendPolicy {
        lan_scope: config::LanScope::OnLink,
        ..Default::default()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        let ctx = exec::OpCtx::dry_run();
        let m = macos::MacosBackend::new().with_policy(pol);
        let p = sample_plan_for(Platform::MacOs).protection_plan(false);
        assert!(matches!(
            m.arm_protection(&p, &ctx).await,
            Err(NetdError::Unsupported(_))
        ));
        let w = windows::WindowsBackend::new().with_policy(pol);
        let mut p = sample_plan().protection_plan(false);
        p.identity.app_path = Some(r"C:\Program Files\Cirquora\engine.exe".into());
        assert!(matches!(
            w.arm_protection(&p, &ctx).await,
            Err(NetdError::Unsupported(_))
        ));
    });
}
