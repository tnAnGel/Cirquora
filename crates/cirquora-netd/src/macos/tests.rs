//! Backend tests: golden dry-run command sequences for every operation, whole-sequence runs against the
//! stateful fake of the tools (`testkit`), crash convergence, tamper detection by `verify`, exact restore.

use super::testkit::*;
use super::*;
use crate::exec::OpCtx;
use std::path::Path;

fn backend(fake: &Arc<FakeMac>, dir: &Path) -> MacosBackend {
    MacosBackend::new()
        .with_state_dir(dir.join("st"))
        .with_pf_conf(dir.join("pf.conf"))
        .with_tun_provider(fake.provider())
}

/// Only the command lines ("+ ..."), without script bodies.
fn cmds_of(ctx: &OpCtx) -> Vec<String> {
    ctx.take_log()
        .into_iter()
        .flat_map(|c| {
            c.lines()
                .filter(|l| l.starts_with("+ "))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

async fn armed(b: &MacosBackend, fake: &Arc<FakeMac>) {
    let ctx = fake.ctx();
    b.arm_protection(&protection_plan(), &ctx).await.unwrap();
}

// ---------------------------------------------------------------------------------------------
// golden dry-run
// ---------------------------------------------------------------------------------------------

const PROBE_PF: [&str; 3] = [
    "+ pfctl -si",
    "+ pfctl -sr",
    "+ pfctl -a com.cirquora -sr -vv",
];
const PROBE_PF_PLAIN: [&str; 3] = ["+ pfctl -si", "+ pfctl -sr", "+ pfctl -a com.cirquora -sr"];

#[tokio::test]
async fn golden_dry_run_arm() {
    let d = tempfile::tempdir().unwrap();
    let b = backend(&FakeMac::new(), d.path());
    let ctx = OpCtx::dry_run();
    let o = b.arm_protection(&protection_plan(), &ctx).await.unwrap();
    assert!(o.changed);
    let log = ctx.take_log();
    let heads: Vec<&str> = log
        .iter()
        .flat_map(|c| c.lines().filter(|l| l.starts_with("+ ")))
        .collect();
    let mut want: Vec<&str> = PROBE_PF.to_vec();
    want.extend([
        "+ pfctl -a com.cirquora -n -f -",
        "+ pfctl -n -f -",
        "+ pfctl -E",
        "+ pfctl -a com.cirquora -f -",
        "+ pfctl -f -",
        "+ pfctl -F states",
    ]);
    assert_eq!(heads, want);
    // script bodies: the anchor twice (check + load), the main ruleset twice, in the documented shape
    let anchor = render_anchor(&protection_plan());
    let body = |c: &str| {
        c.lines()
            .skip(1)
            .map(|l| l.trim_start_matches("| ").to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let a: Vec<&String> = log
        .iter()
        .filter(|c| {
            c.starts_with("+ pfctl -a com.cirquora -n -f -")
                || c.starts_with("+ pfctl -a com.cirquora -f -")
        })
        .collect();
    assert_eq!(a.len(), 2);
    for c in a {
        assert_eq!(body(c), anchor.trim_end());
    }
    let m = log.iter().find(|c| c.starts_with("+ pfctl -f -")).unwrap();
    assert_eq!(
        body(m),
        "scrub-anchor \"com.apple/*\"\nnat-anchor \"com.apple/*\"\nrdr-anchor \"com.apple/*\"\ndummynet-anchor \"com.apple/*\"\nanchor \"com.cirquora\"\nanchor \"com.apple/*\"\nload anchor \"com.apple\" from \"/etc/pf.anchors/com.apple\""
    );
}

#[tokio::test]
async fn golden_dry_run_block_unblock_update() {
    let d = tempfile::tempdir().unwrap();
    let b = backend(&FakeMac::new(), d.path());
    let ctx = OpCtx::dry_run();
    b.arm_protection(&protection_plan(), &ctx).await.unwrap();
    ctx.take_log();
    b.unblock(&ctx).await.unwrap();
    let mut want: Vec<&str> = PROBE_PF.to_vec();
    want.extend([
        "+ pfctl -a com.cirquora -n -f -",
        "+ pfctl -a com.cirquora -f -",
    ]);
    let log = ctx.take_log();
    let heads: Vec<&str> = log
        .iter()
        .flat_map(|c| c.lines().filter(|l| l.starts_with("+ ")))
        .collect();
    assert_eq!(heads, want);
    assert!(log
        .iter()
        .any(|c| c
            .contains("| pass out quick on utun9 proto tcp all no state label \"cirquora:tun\"")));
    b.block(&ctx).await.unwrap();
    let log = ctx.take_log();
    assert!(!log.iter().any(|c| c.contains("cirquora:tun\"")));
    // relay update re-renders the anchor with the new set
    b.update_relay_allowlist(&[RelayAddr::new("192.0.2.77".parse().unwrap(), 8443)], &ctx)
        .await
        .unwrap();
    let log = ctx.take_log();
    assert!(log.iter().any(|c| c.contains("| pass out quick inet proto tcp from any to 192.0.2.77 port 8443 no state label \"cirquora:relay\"")));
    assert!(!log.iter().any(|c| c.contains("203.0.113.7")));
}

#[tokio::test]
async fn golden_dry_run_prepare() {
    let d = tempfile::tempdir().unwrap();
    let b = backend(&FakeMac::new(), d.path());
    let ctx = OpCtx::dry_run();
    let o = b.prepare(&net_plan(), &ctx).await.unwrap();
    assert!(o.notes[0].starts_with("would create utun9 via the utun control socket"));
    assert_eq!(
        cmds_of(&ctx),
        vec![
            "+ ifconfig utun9",
            "+ ifconfig utun9 inet 10.250.0.1 10.250.0.2 netmask 255.255.255.0 mtu 1380 up",
            "+ route -n get default",
            "+ netstat -rn -f inet",
            "+ route -n add -host 198.51.100.9 '<original-gateway>'",
            "+ route -n add -host 203.0.113.7 '<original-gateway>'",
            "+ route -n add -net 10.0.0.0/8 '<original-gateway>'",
            "+ route -n add -net 172.16.0.0/12 '<original-gateway>'",
            "+ route -n add -net 192.168.0.0/16 '<original-gateway>'",
            "+ route -n add -net 0.0.0.0/1 10.250.0.2",
            "+ route -n add -net 128.0.0.0/1 10.250.0.2",
            "+ networksetup -listallnetworkservices",
            "+ networksetup -setdnsservers '<each-enabled-network-service>' 10.250.0.2",
            "+ dscacheutil -flushcache",
            "+ killall -HUP mDNSResponder",
        ]
    );
}

#[tokio::test]
async fn golden_dry_run_teardown_disarm_restore_verify_status() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    // a real prepare in the temp state dir so that teardown has records to plan from
    armed(&b, &fake).await;
    b.prepare(&net_plan(), &fake.ctx()).await.unwrap();
    let ctx = OpCtx::dry_run();
    b.teardown(&ctx).await.unwrap();
    assert_eq!(
        cmds_of(&ctx),
        vec![
            "+ networksetup -setdnsservers Wi-Fi Empty",
            "+ networksetup -setdnsservers 'USB 10/100 LAN' 9.9.9.9",
            "+ dscacheutil -flushcache",
            "+ killall -HUP mDNSResponder",
            "+ route -n delete -net 128.0.0.0/1 10.250.0.2",
            "+ route -n delete -net 0.0.0.0/1 10.250.0.2",
            "+ route -n delete -net 192.168.0.0/16 192.0.2.1",
            "+ route -n delete -net 172.16.0.0/12 192.0.2.1",
            "+ route -n delete -net 10.0.0.0/8 192.0.2.1",
            "+ route -n delete -host 203.0.113.7 192.0.2.1",
            "+ route -n delete -host 198.51.100.9 192.0.2.1",
            "+ netstat -rn -f inet",
            "+ ifconfig utun9 inet 10.250.0.1 delete",
            "+ ifconfig utun9 down",
        ]
    );
    // dry-run disarm, restore, verify, status
    b.disarm(&ctx).await.unwrap();
    let c = cmds_of(&ctx);
    assert_eq!(&c[..3], &PROBE_PF_PLAIN);
    assert_eq!(c[3], "+ pfctl -f -");
    assert_eq!(c[4], "+ pfctl -a com.cirquora -F rules");
    assert_eq!(c[5], "+ pfctl -X '<pf-enable-token>'");
    let r = b.restore(&ctx).await.unwrap();
    assert!(r.dry_run);
    let c = cmds_of(&ctx);
    assert!(c.contains(&"+ pfctl -a com.cirquora -F rules".to_string()));
    let rep = b.verify(&ctx).await.unwrap();
    assert!(!rep.measured);
    let st = b.status(&ctx).await.unwrap();
    assert!(!st.measured && st.dry_run);
    // dry-run never reached the fake
    assert!(
        fake.mutations().iter().all(|m| !m.contains("delete")),
        "{:?}",
        fake.mutations()
    );
}

#[tokio::test]
async fn golden_dry_run_restore_without_state_and_capabilities() {
    let d = tempfile::tempdir().unwrap();
    let b = backend(&FakeMac::new(), d.path());
    let ctx = OpCtx::dry_run();
    let r = b.restore(&ctx).await.unwrap();
    assert!(!r.already_clean, "dry-run cannot know");
    let mut want: Vec<&str> = vec![];
    want.extend(PROBE_PF_PLAIN);
    want.extend(["+ pfctl -f -", "+ pfctl -a com.cirquora -F rules"]);
    assert_eq!(cmds_of(&ctx), want);
    let c = b.capabilities(&ctx).await.unwrap();
    assert!(!c.can_arm);
    assert_eq!(
        cmds_of(&ctx),
        vec![
            "+ id -u",
            "+ pfctl -si",
            "+ sw_vers -productVersion",
            "+ networksetup -listallnetworkservices"
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// real sequences against the fake
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn arm_then_verify_blocking() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let ctx = fake.ctx();
    let o = b.arm_protection(&protection_plan(), &ctx).await.unwrap();
    assert!(o.changed);
    assert!(fake.with(|i| i.pf_enabled && i.tokens.len() == 1 && i.states_flushed == 1));
    assert!(fake.with(|i| i.main_text.contains("anchor \"com.cirquora\"")));
    let r = b.verify(&ctx).await.unwrap();
    assert!(r.measured);
    assert_eq!(r.posture, Posture::Blocking);
    assert!(r.rules_present && r.rules_active && r.default_deny && r.udp_blocked && r.ipv6_blocked);
    assert_eq!(r.relay_rules, 3);
    assert_eq!(r.blocked_udp_packets, Some(0));
    assert!(r.leaks.is_empty(), "{:?}", r.leaks);
    assert!(!r.tun_up && !r.routes_ok && !r.dns_ok);
    let exp = Expectation {
        protection: true,
        posture: Some(Posture::Blocking),
        ipv6_blocked: true,
        ..Default::default()
    };
    assert!(r.satisfies(&exp));
    fake.with(|i| i.udp_packets = 41);
    assert_eq!(b.verify(&ctx).await.unwrap().blocked_udp_packets, Some(41));
    let s = b.status(&ctx).await.unwrap();
    assert_eq!(
        (s.posture, s.relay_rules, s.tun_up),
        (Posture::Blocking, 3, false)
    );
    assert!(
        fake.with(|i| i.unhandled.is_empty()),
        "{:?}",
        fake.with(|i| i.unhandled.clone())
    );
}

#[tokio::test]
async fn arm_is_idempotent() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    armed(&b, &fake).await;
    fake.clear_log();
    let o = b
        .arm_protection(&protection_plan(), &fake.ctx())
        .await
        .unwrap();
    assert!(!o.changed);
    assert!(fake.mutations().is_empty(), "{:?}", fake.mutations());
    assert_eq!(
        fake.with(|i| i.tokens.len()),
        1,
        "no second enable reference"
    );
}

#[tokio::test]
async fn arm_converges_after_crash_between_anchor_and_main() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    fake.with(|i| i.fail_on = vec!["+ pfctl -f -".into()]);
    assert!(b
        .arm_protection(&protection_plan(), &fake.ctx())
        .await
        .is_err());
    // anchor loaded, but not referenced: verify must say "not active"
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(r.rules_present && !r.rules_active);
    assert!(r
        .leaks
        .iter()
        .any(|l| l.detail.contains("does not reference")));
    fake.with(|i| i.fail_on.clear());
    let o = b
        .arm_protection(&protection_plan(), &fake.ctx())
        .await
        .unwrap();
    assert!(o.changed);
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(r.rules_active && r.leaks.is_empty(), "{:?}", r.leaks);
    assert_eq!(fake.with(|i| i.tokens.len()), 1);
}

#[tokio::test]
async fn rejected_ruleset_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    fake.with(|i| i.fail_on = vec!["pfctl -a com.cirquora -n -f -".into()]);
    assert!(b
        .arm_protection(&protection_plan(), &fake.ctx())
        .await
        .is_err());
    assert!(fake
        .with(|i| !i.pf_enabled && i.anchor_text.is_empty() && !i.main_text.contains("cirquora")));
}

#[tokio::test]
async fn full_connect_disconnect_cycle_restores_everything() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let ctx = fake.ctx();
    let rows_before = fake.with(|i| i.rows.len());
    b.arm_protection(&protection_plan(), &ctx).await.unwrap();
    let o = b.prepare(&net_plan(), &ctx).await.unwrap();
    assert!(o.changed);
    // measured tunnel facts
    let r = b.verify(&ctx).await.unwrap();
    assert!(r.tun_up && r.routes_ok && r.dns_ok, "{r:?}");
    assert!(r.leaks.is_empty(), "{:?}", r.leaks);
    assert_eq!(r.posture, Posture::Blocking);
    assert!(
        fake.has_row("0/1")
            && fake.has_row("128/1")
            && fake.has_row("203.0.113.7")
            && fake.has_row("10/8")
    );
    assert_eq!(fake.dns_of("Wi-Fi"), vec!["10.250.0.2"]);
    assert_eq!(fake.dns_of("USB 10/100 LAN"), vec!["10.250.0.2"]);
    assert!(
        fake.dns_of("iPhone USB").is_empty(),
        "disabled service untouched"
    );
    // unblock -> Armed, block -> Blocking
    assert!(b.unblock(&ctx).await.unwrap().changed);
    let r = b.verify(&ctx).await.unwrap();
    assert_eq!(r.posture, Posture::Armed);
    assert!(
        r.satisfies(&Expectation::for_plan(&net_plan(), Some(Posture::Armed))),
        "{:?}",
        r.why_not(&Expectation::for_plan(&net_plan(), Some(Posture::Armed)))
    );
    assert!(!b.unblock(&ctx).await.unwrap().changed);
    assert!(b.block(&ctx).await.unwrap().changed);
    assert!(!b.block(&ctx).await.unwrap().changed);
    assert_eq!(b.status(&ctx).await.unwrap().posture, Posture::Blocking);
    // teardown: kill switch stays, DNS exactly as before, routes gone, device down
    b.teardown(&ctx).await.unwrap();
    assert!(fake.dns_of("Wi-Fi").is_empty());
    assert_eq!(fake.dns_of("USB 10/100 LAN"), vec!["9.9.9.9"]);
    assert_eq!(fake.with(|i| i.rows.len()), rows_before);
    assert!(fake.with(|i| !i.ifaces["utun9"].up));
    assert_eq!(b.status(&ctx).await.unwrap().posture, Posture::Blocking);
    assert!(b.state.net().unwrap().is_none());
    assert!(
        b.take_tun_handle().is_none(),
        "handle was dropped by teardown"
    );
    // second teardown is a no-op
    assert!(!b.teardown(&ctx).await.unwrap().changed);
    // disarm: user's ruleset byte for byte, enable reference released, pf off again
    b.disarm(&ctx).await.unwrap();
    assert!(fake.with(|i| i.main_text == STOCK_PF_CONF.to_string() + ""
        && i.anchor_text.is_empty()
        && !i.pf_enabled
        && i.tokens.is_empty()));
    assert_eq!(b.status(&ctx).await.unwrap().posture, Posture::Disarmed);
    assert!(!b.disarm(&ctx).await.unwrap().changed);
    assert!(
        fake.with(|i| i.unhandled.is_empty()),
        "{:?}",
        fake.with(|i| i.unhandled.clone())
    );
}

#[tokio::test]
async fn prepare_is_idempotent_and_exception_routes_come_before_the_default_route() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let ctx = fake.ctx();
    armed(&b, &fake).await;
    fake.clear_log();
    b.prepare(&net_plan(), &ctx).await.unwrap();
    let m = fake.mutations();
    let pos = |s: &str| {
        m.iter()
            .position(|x| x.contains(s))
            .unwrap_or_else(|| panic!("{s} in {m:?}"))
    };
    assert!(pos("CREATE") < pos("ifconfig utun9 inet"));
    assert!(pos("ifconfig utun9 inet") < pos("-host 203.0.113.7"));
    assert!(pos("-host 203.0.113.7") < pos("-net 0.0.0.0/1"));
    assert!(pos("-net 128.0.0.0/1") < pos("setdnsservers"));
    fake.clear_log();
    let o = b.prepare(&net_plan(), &ctx).await.unwrap();
    assert!(!o.changed);
    assert!(fake.mutations().is_empty(), "{:?}", fake.mutations());
    // the second prepare must not have overwritten the saved ORIGINAL dns
    let st = b.state.net().unwrap().unwrap();
    assert_eq!(
        st.dns
            .unwrap()
            .iter()
            .find(|d| d.service == "USB 10/100 LAN")
            .unwrap()
            .servers,
        vec!["9.9.9.9"]
    );
}

#[tokio::test]
async fn prepare_failure_midway_is_recoverable() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    armed(&b, &fake).await;
    fake.with(|i| i.fail_on = vec!["setdnsservers Wi-Fi".into()]);
    assert!(b.prepare(&net_plan(), &fake.ctx()).await.is_err());
    // routes are in, DNS originals were recorded BEFORE the first change
    assert!(fake.has_row("0/1"));
    let st = b.state.net().unwrap().unwrap();
    assert!(st.dns.is_some());
    // the kill switch is untouched
    assert_eq!(
        b.status(&fake.ctx()).await.unwrap().posture,
        Posture::Blocking
    );
    fake.with(|i| i.fail_on.clear());
    b.teardown(&fake.ctx()).await.unwrap();
    assert!(!fake.has_row("0/1"));
    assert!(fake.dns_of("Wi-Fi").is_empty() && fake.dns_of("USB 10/100 LAN") == vec!["9.9.9.9"]);
    // converge instead: prepare again after clearing the fault
    fake.with(|i| i.fail_on.clear());
    b.prepare(&net_plan(), &fake.ctx()).await.unwrap();
    assert!(b.verify(&fake.ctx()).await.unwrap().routes_ok);
}

#[tokio::test]
async fn disarm_preserves_user_pf_rules_and_foreign_enable_reference() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let user = "set skip on lo0\nscrub in all\nblock in all\npass out all keep state\n";
    std::fs::write(d.path().join("pf.conf"), user).unwrap();
    // the user (or another tool) already enabled pf with their own token
    fake.with(|i| {
        i.pf_enabled = true;
        i.tokens.push(5);
        i.main_text = user.into();
    });
    let b = backend(&fake, d.path());
    armed(&b, &fake).await;
    assert!(fake.with(|i| i
        .main_text
        .contains("anchor \"com.cirquora\"\nblock in all")));
    b.disarm(&fake.ctx()).await.unwrap();
    assert!(fake.with(|i| i.main_text == user && i.pf_enabled && i.tokens == vec![5]));
}

#[tokio::test]
async fn restore_is_stateless_for_pf_and_exact_with_state() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let ctx = fake.ctx();
    b.arm_protection(&protection_plan(), &ctx).await.unwrap();
    b.prepare(&net_plan(), &ctx).await.unwrap();
    // a fresh backend object (daemonless restore binary) with the same state dir
    let r = backend(&fake, d.path()).restore(&ctx).await.unwrap();
    assert!(!r.already_clean && r.errors.is_empty(), "{r:?}");
    assert!(r
        .removed
        .iter()
        .any(|x| x.contains("pf anchor com.cirquora")));
    assert!(r
        .removed
        .iter()
        .any(|x| x.contains("dns override on network service 'Wi-Fi'")));
    assert!(
        fake.with(|i| i.main_text == STOCK_PF_CONF && i.anchor_text.is_empty() && !i.pf_enabled)
    );
    assert!(fake.dns_of("Wi-Fi").is_empty() && fake.dns_of("USB 10/100 LAN") == vec!["9.9.9.9"]);
    assert!(!fake.has_row("0/1") && !fake.has_row("203.0.113.7"));
    // idempotent
    let r2 = backend(&fake, d.path()).restore(&ctx).await.unwrap();
    assert!(
        r2.already_clean && r2.errors.is_empty() && r2.removed.is_empty(),
        "{r2:?}"
    );
}

#[tokio::test]
async fn restore_without_any_state_still_removes_pf_and_leftover_routes() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    b.arm_protection(&protection_plan(), &fake.ctx())
        .await
        .unwrap();
    b.prepare(&net_plan(), &fake.ctx()).await.unwrap();
    std::fs::remove_file(d.path().join("st/net.json")).unwrap(); // lost, marker tun.name remains
    std::fs::remove_file(d.path().join("st/pf.json")).unwrap(); // token lost
    let r = backend(&fake, d.path()).restore(&fake.ctx()).await.unwrap();
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // pf rules and the reference from the main ruleset are gone; the default-route halves on the utun are found by marker
    assert!(fake.with(|i| i.main_text == STOCK_PF_CONF && i.anchor_text.is_empty()));
    assert!(!fake.has_row("0/1") && !fake.has_row("128/1"));
    // the lost token cannot be released: pf stays enabled (documented limit)
    assert!(fake.with(|i| i.pf_enabled));
}

#[tokio::test]
async fn restore_continues_after_errors_and_keeps_records_for_retry() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    b.arm_protection(&protection_plan(), &fake.ctx())
        .await
        .unwrap();
    b.prepare(&net_plan(), &fake.ctx()).await.unwrap();
    fake.with(|i| i.fail_on = vec!["setdnsservers Wi-Fi".into()]);
    let r = b.restore(&fake.ctx()).await.unwrap();
    assert!(r.errors.iter().any(|e| e.contains("setdnsservers")));
    // everything else was still done
    assert!(fake.with(|i| i.anchor_text.is_empty() && i.main_text == STOCK_PF_CONF));
    assert!(!fake.has_row("0/1"));
    assert!(b.state.net().unwrap().is_some(), "records kept for a retry");
    fake.with(|i| i.fail_on.clear());
    let r = b.restore(&fake.ctx()).await.unwrap();
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert!(fake.dns_of("Wi-Fi").is_empty());
    assert!(b.state.net().unwrap().is_none());
}

#[tokio::test]
async fn update_relay_allowlist_swaps_permits_and_routes() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let ctx = fake.ctx();
    b.arm_protection(&protection_plan(), &ctx).await.unwrap();
    b.prepare(&net_plan(), &ctx).await.unwrap();
    let new = vec![
        RelayAddr::new("203.0.113.7".parse().unwrap(), 9001),
        RelayAddr::new("192.0.2.77".parse().unwrap(), 8443),
    ];
    let o = b.update_relay_allowlist(&new, &ctx).await.unwrap();
    assert!(o.changed);
    assert!(fake.with(|i| i.anchor_text.contains("192.0.2.77 port 8443")
        && !i.anchor_text.contains("198.51.100.9")));
    assert!(
        fake.has_row("192.0.2.77") && !fake.has_row("198.51.100.9") && fake.has_row("203.0.113.7")
    );
    let r = b.verify(&ctx).await.unwrap();
    assert_eq!(r.relay_rules, 2);
    assert!(r.leaks.is_empty() && r.routes_ok, "{:?}", r.leaks);
    // same set again: nothing to do
    fake.clear_log();
    assert!(!b.update_relay_allowlist(&new, &ctx).await.unwrap().changed);
    assert!(fake.mutations().is_empty(), "{:?}", fake.mutations());
}

#[tokio::test]
async fn operations_require_an_armed_kill_switch() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    for r in [
        b.block(&fake.ctx()).await,
        b.unblock(&fake.ctx()).await,
        b.update_relay_allowlist(&[], &fake.ctx()).await,
    ] {
        assert!(matches!(r, Err(NetdError::Order(_))), "{r:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// verify detects what contradicts the plan
// ---------------------------------------------------------------------------------------------

async fn ready() -> (tempfile::TempDir, Arc<FakeMac>, MacosBackend) {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    b.arm_protection(&protection_plan(), &fake.ctx())
        .await
        .unwrap();
    b.prepare(&net_plan(), &fake.ctx()).await.unwrap();
    b.unblock(&fake.ctx()).await.unwrap();
    (d, fake, b)
}

#[tokio::test]
async fn verify_flags_an_unknown_permit_rule() {
    let (_d, fake, b) = ready().await;
    fake.with(|i| {
        let t = i.anchor_text.replace("block drop out quick all", "pass out quick proto tcp from any to any no state label \"x\"\nblock drop out quick all");
        i.anchor_text = t;
    });
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(
        r.leaks
            .iter()
            .any(|l| l.kind == LeakKind::DirectTcp && l.detail.contains("without a known label")),
        "{:?}",
        r.leaks
    );
    assert!(
        r.leaks.iter().any(|l| l.detail.contains("rule sequence")),
        "{:?}",
        r.leaks
    );
    assert!(!r.satisfies(&Expectation::for_plan(&net_plan(), None)));
}

#[tokio::test]
async fn verify_flags_relay_not_in_plan_and_lan_outside_private() {
    let (_d, fake, b) = ready().await;
    fake.with(|i| {
        i.anchor_text = i
            .anchor_text
            .replace("to 198.51.100.9 port 443", "to 8.8.8.8 port 443");
        i.anchor_text = i.anchor_text.replace("to 10.0.0.0/8", "to 8.0.0.0/8");
    });
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(
        r.leaks
            .iter()
            .any(|l| l.detail.contains("relay permit not in the plan")),
        "{:?}",
        r.leaks
    );
    assert!(
        r.leaks
            .iter()
            .any(|l| l.detail.contains("LAN permit outside")),
        "{:?}",
        r.leaks
    );
}

#[tokio::test]
async fn verify_flags_disabled_pf_missing_deny_and_foreign_resolver() {
    let (_d, fake, b) = ready().await;
    fake.with(|i| i.pf_enabled = false);
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(r.rules_present && !r.rules_active);
    assert!(r.leaks.iter().any(|l| l.detail.contains("pf is disabled")));
    fake.with(|i| {
        i.pf_enabled = true;
        let lines: Vec<&str> = i
            .anchor_text
            .lines()
            .filter(|l| !l.contains("cirquora:deny"))
            .collect();
        i.anchor_text = lines.join("\n") + "\n";
    });
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(!r.default_deny);
    assert!(r.leaks.iter().any(|l| l.kind == LeakKind::RuleMissing));
    // another tool resets DNS
    fake.with(|i| i.services[0].2 = vec!["8.8.8.8".into()]);
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(!r.dns_ok);
    assert!(r
        .leaks
        .iter()
        .any(|l| l.kind == LeakKind::Dns && l.detail.contains("8.8.8.8")));
}

#[tokio::test]
async fn verify_flags_route_bypass_and_missing_default_halves() {
    let (_d, fake, b) = ready().await;
    fake.with(|i| {
        i.rows.push(Row {
            dest: "1.2.3/24".into(),
            gw: GW.into(),
            flags: "UGSc".into(),
            netif: "en0".into(),
        })
    });
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(
        r.leaks
            .iter()
            .any(|l| l.kind == LeakKind::RouteBypass && l.detail.contains("1.2.3.0/24")),
        "{:?}",
        r.leaks
    );
    fake.with(|i| i.rows.retain(|r| r.dest != "0/1"));
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(!r.routes_ok);
}

#[tokio::test]
async fn verify_flags_rules_that_differ_from_the_plan() {
    let (_d, fake, b) = ready().await;
    fake.with(|i| i.anchor_text = i.anchor_text.replace("user 299", "user 300"));
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(
        r.leaks.iter().any(|l| l.detail.contains("identity")),
        "{:?}",
        r.leaks
    );
    // a changed plan (other relay set) is reported as a different ruleset
    let mut other = protection_plan();
    other.relay_allowlist.pop();
    other.permit_tunnel = true;
    *b.plan.lock().unwrap() = Some(other);
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(
        r.leaks
            .iter()
            .any(|l| l.detail.contains("differs from the planned")),
        "{:?}",
        r.leaks
    );
}

// ---------------------------------------------------------------------------------------------
// plan validation
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn os_specific_plan_validation() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let mut p = protection_plan();
    p.tun_name = "cirquora0".into();
    assert!(matches!(
        b.arm_protection(&p, &fake.ctx()).await,
        Err(NetdError::Invalid(_))
    ));
    let mut p = protection_plan();
    p.identity.uid = Some(0);
    assert!(matches!(
        b.arm_protection(&p, &fake.ctx()).await,
        Err(NetdError::Invalid(_))
    ));
    let mut p = protection_plan();
    p.identity.uid = None;
    p.relay_allowlist.clear();
    assert!(matches!(
        b.arm_protection(&p, &fake.ctx()).await,
        Err(NetdError::Invalid(_))
    ));
    p.identity.gid = Some(299);
    assert!(b.arm_protection(&p, &fake.ctx()).await.is_ok());
    let mut n = net_plan();
    n.tun_name = "en0".into();
    assert!(matches!(
        b.prepare(&n, &fake.ctx()).await,
        Err(NetdError::Invalid(_))
    ));
    // nothing was executed for rejected plans
    assert!(!fake.mutations().iter().any(|m| m.contains("en0")));
}

#[tokio::test]
async fn prepare_without_a_provider_is_a_clear_error_not_a_silent_success() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = MacosBackend::new()
        .with_state_dir(d.path().join("st"))
        .with_pf_conf(d.path().join("pf.conf"));
    let e = b.prepare(&net_plan(), &fake.ctx()).await.unwrap_err();
    assert!(matches!(e, NetdError::Unsupported(_)), "{e:?}");
    // an adopted, pre-existing utun works without a provider
    fake.with(|i| {
        i.ifaces.insert("utun9".into(), Iface::default());
    });
    assert!(b.prepare(&net_plan(), &fake.ctx()).await.unwrap().changed);
}

#[test]
fn peer_address_derivation() {
    let mut p = net_plan();
    let (l, peer, pf) = derive_p2p(&p).unwrap();
    assert_eq!(
        (l.to_string(), peer.to_string(), pf),
        ("10.250.0.1".into(), "10.250.0.2".into(), 24)
    );
    p.dns_server = None;
    p.dns_redirect = false;
    assert_eq!(derive_p2p(&p).unwrap().1.to_string(), "10.250.0.2");
    p.tun_addr_v4 = "10.250.0.2/24".parse().unwrap();
    assert_eq!(derive_p2p(&p).unwrap().1.to_string(), "10.250.0.1");
    p.tun_addr_v4 = "10.250.0.1/30".parse().unwrap();
    assert_eq!(derive_p2p(&p).unwrap().1.to_string(), "10.250.0.2");
}

#[tokio::test]
async fn capabilities_report_privileges_and_boot_persistence() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let c = b.capabilities(&fake.ctx()).await.unwrap();
    assert!(c.can_arm && c.can_tun);
    assert!(c.notes.iter().any(|n| n.contains("macOS 15.7.7")));
    // not root
    struct NonRoot;
    #[async_trait]
    impl crate::exec::CommandRunner for NonRoot {
        async fn run(&self, c: &crate::exec::Cmd) -> Result<CmdOutput> {
            Ok(match c.program.as_str() {
                "id" => CmdOutput::ok("501\n"),
                _ => CmdOutput::ok(""),
            })
        }
    }
    let e = b
        .capabilities(&OpCtx::new(false, Arc::new(NonRoot)))
        .await
        .unwrap_err();
    assert!(matches!(e, NetdError::Permission(_)));
}

#[test]
fn shipped_pf_examples_match_the_generator() {
    // macos/pf/* are documentation of the generated rules; regenerate with CIRQUORA_UPDATE_EXAMPLES=1.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("macos/pf");
    let mut armed = protection_plan();
    armed.permit_tunnel = true;
    let files = [
        (
            "com.cirquora.blocking.anchor.example",
            render_anchor(&protection_plan()),
        ),
        ("com.cirquora.armed.anchor.example", render_anchor(&armed)),
        ("pf.conf.with-anchor.example", compose_main(STOCK_PF_CONF)),
    ];
    for (name, want) in files {
        if std::env::var_os("CIRQUORA_UPDATE_EXAMPLES").is_some() {
            std::fs::write(dir.join(name), &want).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(dir.join(name)).unwrap(),
            want,
            "{name} is stale"
        );
    }
}

#[tokio::test]
async fn ipv6_route_policy_adds_v6_halves_exceptions_and_addresses() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    let mut p = protection_plan();
    p.ipv6 = Ipv6Policy::Route;
    b.arm_protection(&p, &fake.ctx()).await.unwrap();
    let mut n = net_plan();
    n.ipv6 = Ipv6Policy::Route;
    n.tun_addr_v6 = Some("fd00:250::1/64".parse().unwrap());
    let ctx = OpCtx::dry_run();
    b.prepare(&n, &ctx).await.unwrap();
    let c = cmds_of(&ctx);
    assert!(
        c.contains(&"+ ifconfig utun9 inet6 fd00:250::1 prefixlen 64 alias".to_string()),
        "{c:?}"
    );
    assert!(c.contains(&"+ route -n get -inet6 default".to_string()));
    assert!(
        c.contains(&"+ route -n add -inet6 -host 2001:db8::7 '<original-gateway-v6>'".to_string()),
        "{c:?}"
    );
    assert!(c.contains(&"+ route -n add -inet6 -net ::/1 -interface utun9".to_string()));
    assert!(c.contains(&"+ route -n add -inet6 -net 8000::/1 -interface utun9".to_string()));
    // the Route policy installs no explicit v6 drop rule
    assert!(!fake.with(|i| i.anchor_text.contains(L_V6)));
    let r = b.verify(&fake.ctx()).await.unwrap();
    assert!(!r.ipv6_blocked && r.leaks.is_empty(), "{:?}", r.leaks);
}

#[tokio::test]
async fn missing_default_route_is_an_error_not_a_guess() {
    struct NoDefault(Arc<FakeMac>);
    #[async_trait]
    impl crate::exec::CommandRunner for NoDefault {
        async fn run(&self, c: &crate::exec::Cmd) -> Result<CmdOutput> {
            if c.program == "route" && c.args.get(1).map(String::as_str) == Some("get") {
                return Ok(CmdOutput {
                    status: 1,
                    stderr: "route: writing to routing socket: not in table".into(),
                    ..Default::default()
                });
            }
            self.0.run(c).await
        }
    }
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    let b = backend(&fake, d.path());
    armed(&b, &fake).await;
    let e = b
        .prepare(
            &net_plan(),
            &OpCtx::new(false, Arc::new(NoDefault(fake.clone()))),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("original default gateway"), "{e}");
    assert!(
        !fake.has_row("0/1"),
        "no default route may be installed without a known exception path"
    );
}

#[tokio::test]
async fn arm_refuses_to_drop_dynamically_inserted_pf_anchors() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeMac::new();
    fake.with(|i| {
        i.main_text
            .push_str("anchor \"com.apple.internet-sharing\"\n")
    });
    let b = backend(&fake, d.path());
    let e = b
        .arm_protection(&protection_plan(), &fake.ctx())
        .await
        .unwrap_err();
    assert!(e.to_string().contains("com.apple.internet-sharing"), "{e}");
    // nothing was loaded or enabled
    assert!(fake.with(|i| !i.pf_enabled && i.anchor_text.is_empty()));
}
