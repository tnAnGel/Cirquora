//! The fail-closed fallback on every backend (dry-run: nothing is executed), and the engine path around it.
use cirquora_netd::backend::{backend_for, emergency_plan, Platform};
use cirquora_netd::exec::OpCtx;

#[tokio::test]
async fn linux_emergency_script_is_minimal_and_plan_independent() {
    let b = backend_for(Platform::Linux);
    let ctx = OpCtx::dry_run();
    b.emergency_block(&ctx).await.unwrap();
    let log = ctx.take_log().join("\n");
    assert!(log.contains("+ nft -f -"), "{log}");
    assert!(log.contains("| add table inet cirquora"), "{log}");
    assert!(
        log.contains("hook output priority 0 ; policy drop"),
        "{log}"
    );
    assert!(log.contains("hook input priority 0 ; policy drop"), "{log}");
    assert!(
        log.contains("hook forward priority 0 ; policy drop"),
        "{log}"
    );
    assert!(log.contains("cirq:emergency"), "{log}");
    for forbidden in [
        "skuid",
        "skgid",
        "elements",
        "cirq:lan",
        "cirq:engine",
        "tun-permit",
    ] {
        assert!(
            !log.contains(forbidden),
            "emergency script must not contain {forbidden}: {log}"
        );
    }
    // link necessities only
    assert!(log.contains("oifname \"lo\" accept"));
    assert!(log.contains("udp sport 68 udp dport 67 accept"));
}

#[tokio::test]
async fn macos_and_windows_default_emergency_arms_a_no_exemption_plan() {
    for p in [Platform::MacOs, Platform::Windows] {
        let name = match p {
            Platform::MacOs => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        };
        let plan = emergency_plan(name);
        assert!(plan.relay_allowlist.is_empty() && !plan.lan_exempt && !plan.permit_tunnel);
        plan.validate().unwrap();
        let b = backend_for(p);
        let ctx = OpCtx::dry_run();
        b.emergency_block(&ctx)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!ctx.take_log().is_empty(), "{name} recorded its plan");
    }
}
