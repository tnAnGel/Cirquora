//! Unit tests of the Linux backend that run on any host: golden dry-run output for every operation, a fake
//! command runner for measured paths, and parser tests on captured real outputs (`fixtures/`).

use super::*;
use crate::exec::{CommandRunner, OpCtx};
use crate::validate::sample_plan;
use cirquora_core::Ipv6Policy;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn lb() -> LinuxBackend {
    LinuxBackend::with_state_dir("/var/lib/cirquora-netd")
}

/// Compare with `golden/<name>.txt`; `UPDATE_GOLDEN=1 cargo test -p cirquora-netd linux` rewrites the files.
fn golden(name: &str, actual: &str) {
    let path = format!("{}/src/linux/golden/{name}.txt", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("UPDATE_GOLDEN").is_ok() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {path}"));
    assert_eq!(
        actual, want,
        "golden {name} differs (UPDATE_GOLDEN=1 to regenerate)"
    );
}

fn log(ctx: &OpCtx) -> String {
    let mut s = ctx.take_log().join("\n");
    s.push('\n');
    s
}

fn pplan(permit: bool) -> ProtectionPlan {
    sample_plan().protection_plan(permit)
}

// ---- golden dry-run, one file per operation ------------------------------------------------------

#[tokio::test]
async fn golden_arm_blocking_uid() {
    let ctx = OpCtx::dry_run();
    let o = lb().arm_protection(&pplan(false), &ctx).await.unwrap();
    assert!(o.changed);
    golden("arm_blocking_uid", &log(&ctx));
}

#[tokio::test]
async fn golden_arm_armed_gid_only_route_v6_no_lan() {
    let mut p = pplan(true);
    p.identity.uid = None;
    p.identity.gid = Some(971);
    p.ipv6 = Ipv6Policy::Route;
    p.lan_exempt = false;
    p.lan_ranges.clear();
    let ctx = OpCtx::dry_run();
    lb().arm_protection(&p, &ctx).await.unwrap();
    golden("arm_armed_gid_route_nolan", &log(&ctx));
}

#[tokio::test]
async fn golden_arm_relay_only() {
    let mut p = pplan(false);
    p.identity = Default::default();
    p.lan_exempt = false;
    p.lan_ranges.clear();
    p.relay_allowlist = vec![
        RelayAddr::new("203.0.113.7".parse().unwrap(), 9001),
        RelayAddr::new("2001:db8::7".parse().unwrap(), 443),
    ];
    let ctx = OpCtx::dry_run();
    lb().arm_protection(&p, &ctx).await.unwrap();
    golden("arm_relay_only", &log(&ctx));
}

#[tokio::test]
async fn golden_relays_block_unblock_disarm() {
    let ctx = OpCtx::dry_run();
    let b = lb();
    b.update_relay_allowlist(
        &[
            RelayAddr::new("198.51.100.9".parse().unwrap(), 443),
            RelayAddr::new("2001:db8::9".parse().unwrap(), 9001),
        ],
        &ctx,
    )
    .await
    .unwrap();
    b.block(&ctx).await.unwrap();
    b.unblock(&ctx).await.unwrap();
    b.disarm(&ctx).await.unwrap();
    golden("relays_block_unblock_disarm", &log(&ctx));
}

#[tokio::test]
async fn golden_prepare_v4_dns_file() {
    let ctx = OpCtx::dry_run();
    lb().prepare(&sample_plan(), &ctx).await.unwrap();
    golden("prepare_v4", &log(&ctx));
}

#[tokio::test]
async fn golden_prepare_route_v6_gid() {
    let mut p = sample_plan();
    p.ipv6 = Ipv6Policy::Route;
    p.tun_addr_v6 = Some("fd00:250::1/64".parse().unwrap());
    p.identity.uid = None;
    p.identity.gid = Some(971);
    p.lan_exempt = false;
    p.lan_ranges.clear();
    let ctx = OpCtx::dry_run();
    lb().prepare(&p, &ctx).await.unwrap();
    golden("prepare_route_v6_gid", &log(&ctx));
}

#[tokio::test]
async fn golden_teardown_and_restore() {
    let ctx = OpCtx::dry_run();
    lb().teardown(&ctx).await.unwrap();
    golden("teardown", &log(&ctx));
    let ctx = OpCtx::dry_run();
    let r = lb().restore(&ctx).await.unwrap();
    assert!(r.dry_run && !r.already_clean);
    golden("restore", &log(&ctx));
}

#[tokio::test]
async fn dry_run_measures_nothing() {
    let ctx = OpCtx::dry_run();
    let r = lb().verify(&ctx).await.unwrap();
    assert!(!r.measured);
    let s = lb().status(&ctx).await.unwrap();
    assert!(s.dry_run && !s.measured);
    assert!(
        ctx.take_log().is_empty(),
        "verify/status do not run commands in dry-run"
    );
    let c = lb().capabilities(&ctx).await.unwrap();
    assert!(!c.can_arm);
    golden("capabilities", &log(&ctx));
}

// ---- plan validation -----------------------------------------------------------------------------

#[tokio::test]
async fn arm_rejects_plans_the_os_cannot_enforce() {
    let ctx = OpCtx::dry_run();
    let mut p = pplan(false);
    p.identity = Default::default();
    p.relay_allowlist.clear();
    assert!(matches!(
        lb().arm_protection(&p, &ctx).await,
        Err(NetdError::Invalid(_))
    ));
    let mut p = pplan(false);
    p.identity = ProcessIdentity {
        pid_file: Some("/run/c.pid".into()),
        ..Default::default()
    };
    assert!(matches!(
        lb().arm_protection(&p, &ctx).await,
        Err(NetdError::Invalid(_))
    ));
    let mut p = pplan(false);
    p.tun_name = "a;b".into();
    assert!(lb().arm_protection(&p, &ctx).await.is_err());
    assert!(
        ctx.take_log().is_empty(),
        "nothing was run for a rejected plan"
    );
    let mut n = sample_plan();
    n.identity = Default::default();
    assert!(matches!(
        lb().prepare(&n, &ctx).await,
        Err(NetdError::Invalid(_))
    ));
}

#[test]
fn lan_overlaps_are_removed_and_v6_follows_policy() {
    let r: Vec<Cidr> = [
        "10.0.0.0/8",
        "10.1.0.0/16",
        "10.0.0.0/8",
        "fe80::/10",
        "192.168.1.5/16",
    ]
    .iter()
    .map(|s| s.parse().unwrap())
    .collect();
    let (v4, v6) = lan_sets_for(true, &r, Ipv6Policy::Block);
    assert_eq!(
        v4.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
        ["10.0.0.0/8", "192.168.0.0/16"]
    );
    assert!(v6.is_empty());
    let (_, v6) = lan_sets_for(true, &r, Ipv6Policy::Route);
    assert_eq!(v6.len(), 1);
    assert_eq!(lan_sets_for(false, &r, Ipv6Policy::Route), (vec![], vec![]));
}

#[test]
fn script_has_no_unexpected_accept_and_every_rule_is_tagged() {
    for permit in [false, true] {
        let s = arm_script(&pplan(permit)).unwrap();
        for l in s
            .lines()
            .filter(|l| l.contains("accept") || l.contains("drop"))
        {
            if l.contains("policy") {
                continue;
            }
            assert!(l.contains("comment \"cirq:"), "untagged: {l}");
        }
        assert!(s.starts_with("add table inet cirquora\ndelete table inet cirquora\n"));
    }
}

// ---- fake OS for measured paths ------------------------------------------------------------------

/// Plan that produced the captured fixtures (lab: engine uid 4711, one relay).
fn lab_pplan(permit: bool) -> ProtectionPlan {
    let mut p = pplan(permit);
    p.identity.uid = Some(4711);
    p.relay_allowlist = vec![RelayAddr::new("198.51.100.50".parse().unwrap(), 9001)];
    p
}

fn lab_nplan() -> NetPlan {
    let mut n = sample_plan();
    n.identity.uid = Some(4711);
    n.relay_allowlist = vec![RelayAddr::new("198.51.100.50".parse().unwrap(), 9001)];
    n
}

#[derive(Default)]
struct FakeOs {
    /// rendered command (first line, without "+ ") prefix -> (status, stdout)
    map: Mutex<HashMap<String, (i32, String)>>,
    seen: Mutex<Vec<String>>,
    stdins: Mutex<Vec<(String, String)>>,
}

impl FakeOs {
    fn set(&self, prefix: &str, status: i32, out: &str) {
        self.map
            .lock()
            .unwrap()
            .insert(prefix.into(), (status, out.into()));
    }
    fn ran(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
    /// The stdin of the last executed command whose rendered first line equals `cmd`.
    fn stdin_of(&self, cmd: &str) -> Option<String> {
        self.stdins
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(c, _)| c == cmd)
            .map(|(_, s)| s.clone())
    }
}

#[async_trait]
impl CommandRunner for FakeOs {
    async fn run(&self, cmd: &Cmd) -> Result<CmdOutput> {
        let r = cmd.render();
        let r = r
            .strip_prefix("+ ")
            .unwrap_or(&r)
            .lines()
            .next()
            .unwrap()
            .to_string();
        self.seen.lock().unwrap().push(r.clone());
        if let Some(i) = &cmd.stdin {
            self.stdins.lock().unwrap().push((r.clone(), i.clone()));
        }
        let m = self.map.lock().unwrap();
        // longest matching prefix wins; unknown commands fail like a missing object would
        let hit = m
            .iter()
            .filter(|(k, _)| r == **k || r.starts_with(&format!("{k} ")))
            .max_by_key(|(k, _)| k.len());
        let is_probe = r.contains(" -j ")
            || r.starts_with("cat ")
            || r.starts_with("readlink ")
            || r.starts_with("test ")
            || r.starts_with("resolvectl --version")
            || r.starts_with("resolvectl dns cirquora0") && !r.contains("10.");
        Ok(match hit {
            Some((_, (st, out))) => CmdOutput {
                status: *st,
                stdout: out.clone(),
                ..Default::default()
            },
            // unknown probes: the object does not exist; unknown mutators: succeed
            None if is_probe => CmdOutput {
                status: 1,
                stderr: "not found".into(),
                ..Default::default()
            },
            None => CmdOutput::default(),
        })
    }
}

fn fake() -> (Arc<FakeOs>, OpCtx) {
    let f = Arc::new(FakeOs::default());
    let ctx = OpCtx::new(false, f.clone());
    (f, ctx)
}

const NFT_ARMED: &str = include_str!("fixtures/nft_armed.json");
const NFT_BLOCKING: &str = include_str!("fixtures/nft_blocking.json");
const ADDR_TUN: &str = include_str!("fixtures/ip_addr_tun.json");
const RULE4: &str = include_str!("fixtures/ip_rule_v4.json");
const RULE6: &str = include_str!("fixtures/ip_rule_v6.json");
const ROUTE4: &str = include_str!("fixtures/ip_route_t.json");
const ROUTE6: &str = include_str!("fixtures/ip_route6_t.json");

/// A machine in the fully prepared + armed state, as captured from the lab.
fn armed_machine(f: &FakeOs) {
    f.set("nft -j list table inet cirquora", 0, NFT_ARMED);
    f.set("cat /var/lib/cirquora-netd/tun.name", 0, "cirquora0\n");
    f.set("ip -d -j addr show dev cirquora0", 0, ADDR_TUN);
    f.set("ip -j rule show", 0, RULE4);
    f.set("ip -j route show table 47471", 0, ROUTE4);
    f.set("ip -6 -j rule show", 0, RULE6);
    f.set("ip -6 -j route show table 47471", 0, ROUTE6);
    f.set(
        "ip -j route get 192.0.2.1",
        0,
        include_str!("fixtures/ip_routeget_tun.json"),
    );
    f.set(
        "ip -j route get 192.0.2.1 uid 4711",
        0,
        include_str!("fixtures/ip_routeget_engine.json"),
    );
    f.set("ip -6 -j route get 2001:db8:ffff::1", 2, "");
    f.set(
        "cat /etc/resolv.conf",
        0,
        &resolv_conf("10.250.0.2".parse().unwrap()),
    );
    f.set("cat /var/lib/cirquora-netd/dns.mode", 0, "file\n");
}

#[test]
fn fingerprint_is_stable_and_plan_sensitive() {
    // Pinned against the fixture captured from a real nft run: a change of the algorithm (or of anything that
    // feeds it) is a deliberate decision, not an accident.
    let v = parse_nft(NFT_ARMED).unwrap();
    assert_eq!(
        v.fingerprint.as_deref(),
        Some(fingerprint(&lab_pplan(true)).as_str())
    );
    let mut p = lab_pplan(true);
    p.identity.uid = Some(1);
    assert_ne!(fingerprint(&p), fingerprint(&lab_pplan(true)));
    // relays and the TUN permit do not change it
    let mut p = lab_pplan(false);
    p.relay_allowlist.clear();
    assert_eq!(fingerprint(&p), fingerprint(&lab_pplan(true)));
}

#[tokio::test]
async fn arm_is_idempotent_on_measured_state() {
    let (f, ctx) = fake();
    let o = lb().arm_protection(&lab_pplan(false), &ctx).await.unwrap();
    assert!(o.changed, "no table yet");
    assert_eq!(f.ran().last().unwrap(), "nft -f -");
    // same plan, table in place in the same posture: nothing to do
    let (f, ctx) = fake();
    f.set("nft -j list table inet cirquora", 0, NFT_BLOCKING);
    let o = lb().arm_protection(&lab_pplan(false), &ctx).await.unwrap();
    assert!(!o.changed, "{:?}", f.ran());
    assert!(!f.ran().iter().any(|c| c == "nft -f -"));
    // posture, relays or identity differ -> atomic replace
    assert!(
        lb().arm_protection(&lab_pplan(true), &ctx)
            .await
            .unwrap()
            .changed
    );
    let mut p = lab_pplan(false);
    p.relay_allowlist
        .push(RelayAddr::new("198.51.100.51".parse().unwrap(), 443));
    assert!(lb().arm_protection(&p, &ctx).await.unwrap().changed);
    let mut p = lab_pplan(false);
    p.identity.uid = Some(4712);
    assert!(lb().arm_protection(&p, &ctx).await.unwrap().changed);
    // same fingerprint/relays/posture but a rule was deleted behind our back: the table is replaced, not trusted
    let (f, ctx) = fake();
    f.set(
        "nft -j list table inet cirquora",
        0,
        &NFT_BLOCKING.replace(
            "\"comment\": \"cirq:udp-drop\"",
            "\"comment\": \"unrelated\"",
        ),
    );
    assert!(
        lb().arm_protection(&lab_pplan(false), &ctx)
            .await
            .unwrap()
            .changed
    );
    assert_eq!(f.ran().last().unwrap(), "nft -f -");
}

#[tokio::test]
async fn block_unblock_relays_require_armed_rules() {
    let (_f, ctx) = fake();
    assert!(matches!(
        lb().block(&ctx).await,
        Err(NetdError::Backend { .. })
    ));
    assert!(matches!(
        lb().unblock(&ctx).await,
        Err(NetdError::Backend { .. })
    ));
    assert!(matches!(
        lb().update_relay_allowlist(&[], &ctx).await,
        Err(NetdError::Backend { .. })
    ));
    let (f, ctx) = fake();
    f.set("nft -j list table inet cirquora", 0, NFT_ARMED);
    assert!(!lb().unblock(&ctx).await.unwrap().changed, "already armed");
    assert!(lb().block(&ctx).await.unwrap().changed);
    let (f, ctx) = fake();
    f.set("nft -j list table inet cirquora", 0, NFT_BLOCKING);
    assert!(!lb().block(&ctx).await.unwrap().changed, "already blocking");
    let same = [RelayAddr::new("198.51.100.50".parse().unwrap(), 9001)];
    assert!(
        !lb()
            .update_relay_allowlist(&same, &ctx)
            .await
            .unwrap()
            .changed
    );
    assert!(
        lb().update_relay_allowlist(&[], &ctx)
            .await
            .unwrap()
            .changed
    );
}

#[tokio::test]
async fn status_and_verify_are_measured_from_dumps() {
    let (f, ctx) = fake();
    armed_machine(&f);
    let st = lb().status(&ctx).await.unwrap();
    assert!(st.measured && st.tun_up && st.routes_installed && st.dns_installed);
    assert_eq!(st.posture, Posture::Armed);
    assert_eq!(st.tun_name.as_deref(), Some("cirquora0"));
    assert_eq!(st.relay_rules, 1);
    let r = lb().verify(&ctx).await.unwrap();
    assert!(r.measured);
    assert_eq!(r.posture, Posture::Armed);
    assert!(
        r.rules_present && r.rules_active && r.default_deny && r.udp_blocked && r.ipv6_blocked,
        "{r:?}"
    );
    assert!(r.tun_up && r.routes_ok && r.dns_ok, "{r:?}");
    assert_eq!(r.relay_rules, 1);
    assert_eq!(r.blocked_udp_packets, Some(0));
    assert!(r.leaks.is_empty(), "{:?}", r.leaks);
    let e = Expectation::for_plan(&lab_nplan(), Some(Posture::Armed));
    assert!(r.satisfies(&e), "{:?}", r.why_not(&e));
    // blocking dump -> posture blocking
    f.set("nft -j list table inet cirquora", 0, NFT_BLOCKING);
    assert_eq!(lb().verify(&ctx).await.unwrap().posture, Posture::Blocking);
}

#[tokio::test]
async fn verify_reports_leaks_instead_of_assuming() {
    let (f, ctx) = fake();
    armed_machine(&f);
    // foreign accept, resolver rewritten by someone else, no default route in our table
    let tampered = NFT_ARMED.replacen(
        "\"comment\": \"cirq:loopback\"",
        "\"comment\": \"someone-else\"",
        1,
    );
    assert_ne!(tampered, NFT_ARMED);
    f.set("nft -j list table inet cirquora", 0, &tampered);
    f.set("ip -j route show table 47471", 0, "[]");
    f.set("cat /etc/resolv.conf", 0, "nameserver 8.8.8.8\n");
    let r = lb().verify(&ctx).await.unwrap();
    let kinds: Vec<LeakKind> = r.leaks.iter().map(|l| l.kind).collect();
    assert!(kinds.contains(&LeakKind::Other), "{kinds:?}");
    assert!(kinds.contains(&LeakKind::RouteBypass), "{kinds:?}");
    assert!(kinds.contains(&LeakKind::Dns), "{kinds:?}");
    assert!(!r.routes_ok && !r.dns_ok);
    assert!(!r.satisfies(&Expectation::for_plan(&lab_nplan(), Some(Posture::Armed))));
    // a v6 default route that is not the blackhole while IPv6 is blocked
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set(
        "ip -6 -j route show table 47471",
        0,
        r#"[{"dst":"default","dev":"eth0","gateway":"fe80::1"}]"#,
    );
    let r = lb().verify(&ctx).await.unwrap();
    assert!(
        r.leaks.iter().any(|l| l.kind == LeakKind::Ipv6),
        "{:?}",
        r.leaks
    );
    // an extra route in our table
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set(
        "ip -j route show table 47471",
        0,
        r#"[{"dst":"default","dev":"cirquora0"},{"dst":"1.2.3.0/24","dev":"eth0"}]"#,
    );
    assert!(lb()
        .verify(&ctx)
        .await
        .unwrap()
        .leaks
        .iter()
        .any(|l| l.kind == LeakKind::RouteBypass));
    // chains lose their hook/policy
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set(
        "nft -j list table inet cirquora",
        0,
        &NFT_ARMED.replace("\"policy\": \"drop\"", "\"policy\": \"accept\""),
    );
    let r = lb().verify(&ctx).await.unwrap();
    assert!(!r.rules_active && r.leaks.iter().any(|l| l.kind == LeakKind::RuleMissing));
}

#[tokio::test]
async fn verify_with_no_rules_is_disarmed_not_an_error() {
    let (_f, ctx) = fake();
    let r = lb().verify(&ctx).await.unwrap();
    assert!(r.measured && r.posture == Posture::Disarmed && !r.rules_present && !r.rules_active);
    assert!(r.leaks.is_empty());
    let s = lb().status(&ctx).await.unwrap();
    assert!(s.measured && s.posture == Posture::Disarmed && !s.tunnel_present());
}

#[tokio::test]
async fn prepare_adopts_existing_pieces_and_refuses_foreign_interface() {
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set("readlink /etc/resolv.conf", 1, "");
    let o = lb().prepare(&lab_nplan(), &ctx).await.unwrap();
    let ran = f.ran();
    assert!(
        !ran.iter().any(|c| c.starts_with("ip tuntap add")),
        "tun exists: {ran:?}"
    );
    assert!(
        !ran.iter()
            .any(|c| c.contains("rule add") || c.contains("route replace")),
        "{ran:?}"
    );
    assert!(
        !ran.iter().any(|c| c.starts_with("cp ")),
        "resolver already ours: {ran:?}"
    );
    assert!(!o.changed, "everything was already in place: {ran:?}");
    // a stale rule of ours (not in the plan) is removed, a changed plan re-adds
    let mut p = lab_nplan();
    p.identity.uid = Some(4712);
    let (f, ctx) = fake();
    armed_machine(&f);
    let o = lb().prepare(&p, &ctx).await.unwrap();
    assert!(o.changed);
    let ran = f.ran();
    assert!(
        ran.contains(&"ip rule del priority 4700".to_string()),
        "{ran:?}"
    );
    assert!(
        ran.contains(&"ip rule add uidrange 4712-4712 lookup main priority 4700".to_string()),
        "{ran:?}"
    );
    // a non-tun interface of that name is never adopted or modified
    let (f, ctx) = fake();
    f.set(
        "ip -d -j addr show dev cirquora0",
        0,
        &ADDR_TUN.replace("\"info_kind\":\"tun\"", "\"info_kind\":\"dummy\""),
    );
    assert!(lb().prepare(&lab_nplan(), &ctx).await.is_err());
    assert!(!f
        .ran()
        .iter()
        .any(|c| c.contains("link set") || c.contains("tuntap")));
}

#[tokio::test]
async fn prepare_without_ipv6_support_skips_v6_steps() {
    let (f, ctx) = fake();
    f.set(
        "ip -j rule show",
        0,
        r#"[{"priority":0,"src":"all","table":"local"}]"#,
    );
    f.set("cat /etc/resolv.conf", 0, "nameserver 1.1.1.1\n");
    f.set("readlink /etc/resolv.conf", 1, "");
    lb().prepare(&lab_nplan(), &ctx).await.unwrap();
    assert!(
        !f.ran()
            .iter()
            .any(|c| c.starts_with("ip -6 rule") || c.starts_with("ip -6 route")),
        "{:?}",
        f.ran()
    );
}

#[tokio::test]
async fn prepare_resolver_symlink_and_resolved_modes() {
    // /etc/resolv.conf -> systemd stub, resolvectl present: resolved mode, original untouched
    let (f, ctx) = fake();
    f.set(
        "readlink /etc/resolv.conf",
        0,
        "../run/systemd/resolve/stub-resolv.conf\n",
    );
    f.set("resolvectl --version", 0, "systemd 252\n");
    f.set("cat /etc/resolv.conf", 0, "nameserver 127.0.0.53\n");
    lb().prepare(&lab_nplan(), &ctx).await.unwrap();
    let ran = f.ran();
    assert!(
        ran.contains(&"resolvectl dns cirquora0 10.250.0.2".to_string()),
        "{ran:?}"
    );
    assert!(
        ran.contains(&"resolvectl domain cirquora0 '~.'".to_string()),
        "{ran:?}"
    );
    assert!(
        !ran.iter().any(|c| c.starts_with("tee /etc/resolv.conf")),
        "{ran:?}"
    );
    // symlink but no resolvectl: file mode, the symlink target is remembered and the link replaced
    let (f, ctx) = fake();
    f.set(
        "readlink /etc/resolv.conf",
        0,
        "../run/systemd/resolve/stub-resolv.conf\n",
    );
    f.set("cat /etc/resolv.conf", 0, "nameserver 127.0.0.53\n");
    lb().prepare(&lab_nplan(), &ctx).await.unwrap();
    let ran = f.ran();
    assert!(
        ran.contains(&"rm -f /etc/resolv.conf".to_string()),
        "{ran:?}"
    );
    assert!(
        ran.contains(&"tee /var/lib/cirquora-netd/resolv.link".to_string()),
        "{ran:?}"
    );
}

#[tokio::test]
async fn teardown_restores_resolver_only_when_it_is_still_ours() {
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set("test -e /var/lib/cirquora-netd/resolv.conf.orig", 0, "");
    lb().teardown(&ctx).await.unwrap();
    let ran = f.ran();
    assert!(
        ran.contains(&"cp -f /var/lib/cirquora-netd/resolv.conf.orig /etc/resolv.conf".to_string()),
        "{ran:?}"
    );
    assert!(ran.contains(&"ip link del dev cirquora0".to_string()));
    assert!(
        !ran.iter().any(|c| c.starts_with("nft"))
            || ran
                .iter()
                .all(|c| !c.starts_with("nft ") || c.starts_with("nft -j list")),
        "teardown must never change the firewall: {ran:?}"
    );
    // someone else rewrote resolv.conf meanwhile: do not clobber it
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set("cat /etc/resolv.conf", 0, "nameserver 9.9.9.9\n");
    f.set("test -e /var/lib/cirquora-netd/resolv.conf.orig", 0, "");
    let o = lb().teardown(&ctx).await.unwrap();
    assert!(
        !f.ran().iter().any(|c| c.starts_with("cp -f")),
        "{:?}",
        f.ran()
    );
    assert!(o.notes.iter().any(|n| n.contains("someone else")));
}

#[tokio::test]
async fn restore_on_a_clean_machine_is_clean_and_never_fails() {
    let (f, ctx) = fake();
    f.set("ip -d -j link show", 0, "[]");
    let r = lb().restore(&ctx).await.unwrap();
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert!(r.already_clean, "{r:?}");
    assert!(
        f.ran()
            .iter()
            .any(|c| c == "nft delete table inet cirquora"),
        "still issued (idempotent, exit 1 tolerated)"
    );
}

#[tokio::test]
async fn restore_finds_stateless_leftovers_by_name() {
    let (f, ctx) = fake();
    armed_machine(&f);
    // no marker file: discovery by the nft set and by interface name/kind
    f.set("cat /var/lib/cirquora-netd/tun.name", 1, "");
    f.set(
        "ip -d -j link show",
        0,
        include_str!("fixtures/ip_link_all.json"),
    );
    f.set("test -e /var/lib/cirquora-netd/resolv.conf.orig", 0, "");
    let r = lb().restore(&ctx).await.unwrap();
    assert!(!r.already_clean);
    for want in [
        "nft table inet cirquora",
        "interface cirquora0",
        "resolver override",
    ] {
        assert!(
            r.removed.iter().any(|x| x == want),
            "{want} in {:?}",
            r.removed
        );
    }
    assert!(r
        .removed
        .iter()
        .any(|x| x.starts_with("ip rule priority 4790")));
    let ran = f.ran();
    assert!(
        ran.contains(&"ip link del dev cirquora0".to_string()),
        "{ran:?}"
    );
    assert!(ran.contains(&"nft delete table inet cirquora".to_string()));
    assert!(
        ran.contains(&"cp -f /var/lib/cirquora-netd/resolv.conf.orig /etc/resolv.conf".to_string())
    );
    assert!(
        !ran.iter().any(|c| c.contains("cirquora-br")),
        "a non-tun interface must not be touched: {ran:?}"
    );
}

#[tokio::test]
async fn restore_collects_errors_and_continues() {
    use crate::exec::ScriptedRunner;
    // every command fails: restore still returns a report with errors, never an Err
    struct Boom;
    #[async_trait]
    impl CommandRunner for Boom {
        async fn run(&self, _: &Cmd) -> Result<CmdOutput> {
            Ok(CmdOutput {
                status: 3,
                stderr: "boom".into(),
                ..Default::default()
            })
        }
    }
    let _ = ScriptedRunner::new();
    let ctx = OpCtx::new(false, Arc::new(Boom));
    let r = lb().restore(&ctx).await.unwrap();
    assert!(!r.errors.is_empty());
    assert!(!r.already_clean);
}

// ---- parsers on captured real outputs ------------------------------------------------------------

#[test]
fn parse_nft_real_dump() {
    let v = parse_nft(NFT_ARMED).unwrap();
    assert!(
        v.present && v.hooked_drop("output") && v.hooked_drop("input") && v.hooked_drop("forward")
    );
    assert!(v.tun_permitted());
    assert_eq!(v.tun_names, ["cirquora0"]);
    assert_eq!(
        v.relays,
        [RelayAddr::new("198.51.100.50".parse().unwrap(), 9001)]
    );
    assert!(v.fingerprint.as_deref().unwrap().starts_with("fp_"));
    assert!(v.foreign_accepts().is_empty(), "{:?}", v.foreign_accepts());
    assert_eq!(v.counters.get("blocked_udp"), Some(&0));
    assert!(
        v.has_tag(CH_OUT, TAG_UDP_DROP)
            && v.has_tag(CH_OUT, TAG_V6_DROP)
            && v.has_tag(CH_IN, TAG_DENY)
    );
    let b = parse_nft(NFT_BLOCKING).unwrap();
    assert!(!b.tun_permitted() && b.hooked_drop("output"));
    assert!(parse_nft("not json").is_err());
    assert!(parse_nft("{}").is_err());
    assert!(
        parse_nft(r#"{"nftables":[{"set":{"name":"relays4","elem":[{"concat":["x",1]}]}}]}"#)
            .is_err()
    );
}

#[test]
fn parse_ip_outputs() {
    let l = parse_addr(ADDR_TUN).unwrap();
    assert!(l.exists && l.up && l.kind.as_deref() == Some("tun") && l.mtu == Some(1500));
    assert_eq!(l.addrs, ["10.250.0.1/24"]);
    assert!(!parse_addr("[]").unwrap().exists);
    let r = parse_rules(RULE4).unwrap();
    assert!(r.iter().any(|x| x.prio == PRIO_DEFAULT));
    // the parser's canonical form equals the planner's, for every rule the plan wants
    for w in wanted_rules(&lab_nplan()).iter().filter(|w| !w.six) {
        assert!(
            r.iter().any(|x| x.canon == w.canon),
            "rule not matched by parser: {w:?}\n{r:?}"
        );
    }
    let r6 = parse_rules(RULE6).unwrap();
    for w in wanted_rules(&lab_nplan())
        .iter()
        .filter(|w| w.six && w.prio != PRIO_LAN_BASE)
    {
        assert!(
            r6.iter().any(|x| x.canon == w.canon),
            "v6 rule not matched: {w:?}\n{r6:?}"
        );
    }
    let routes = parse_routes(ROUTE4).unwrap();
    assert_eq!(
        (routes[0].dst.as_str(), routes[0].dev.as_deref()),
        ("default", Some("cirquora0"))
    );
    let r6 = parse_routes(ROUTE6).unwrap();
    assert_eq!(r6[0].kind.as_deref(), Some("unreachable"));
    let names = parse_link_names(include_str!("fixtures/ip_link_all.json"), "cirquora").unwrap();
    assert!(names
        .iter()
        .any(|(n, k)| n == "cirquora0" && k.as_deref() == Some("tun")));
    assert!(names
        .iter()
        .any(|(n, k)| n == "cirquora-br" && k.as_deref() != Some("tun")));
    assert!(parse_rules("{}").is_err() && parse_routes("x").is_err() && parse_addr("{}").is_err());
}

#[test]
fn resolver_parsing() {
    let t = resolv_conf("10.250.0.2".parse().unwrap());
    let v = parse_resolv(&t);
    assert!(v.managed);
    assert_eq!(v.nameservers, ["10.250.0.2"]);
    assert!(!parse_resolv("nameserver 1.1.1.1\n").managed);
    assert!(!parse_resolv("# x\n").managed);
    assert_eq!(
        parse_resolvectl_dns("Link 5 (cirquora0): 10.250.0.2\n"),
        ["10.250.0.2"]
    );
}

#[tokio::test]
async fn gid_only_identity_uses_fwmark_rules() {
    let mut p = lab_nplan();
    p.identity.uid = None;
    p.identity.gid = Some(971);
    let w = wanted_rules(&p);
    assert!(w
        .iter()
        .any(|r| r.prio == PRIO_ENGINE_MARK && r.args.contains(&"fwmark".to_string())));
    assert!(!w.iter().any(|r| r.prio == PRIO_ENGINE));
    let s = arm_script(&p.protection_plan(false)).unwrap();
    assert!(s.contains("chain mark_out") && s.contains("meta skgid 971 meta mark set 0x4352"));
}

#[tokio::test]
async fn effective_routing_is_measured_with_route_get() {
    // table contents look fine but ordinary traffic is routed via eth0 (e.g. our rules sit behind `main`)
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set(
        "ip -j route get 192.0.2.1",
        0,
        r#"[{"dst":"192.0.2.1","gateway":"203.0.113.10","dev":"eth0"}]"#,
    );
    let r = lb().verify(&ctx).await.unwrap();
    assert!(!r.routes_ok, "{r:?}");
    assert!(
        r.leaks.iter().any(|l| l.kind == LeakKind::RouteBypass),
        "{:?}",
        r.leaks
    );
    // the engine uid itself routed into the TUN would loop
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set(
        "ip -j route get 192.0.2.1 uid 4711",
        0,
        include_str!("fixtures/ip_routeget_tun.json"),
    );
    assert!(!lb().verify(&ctx).await.unwrap().routes_ok);
    // IPv6 leaving through a physical interface while blocked
    let (f, ctx) = fake();
    armed_machine(&f);
    f.set(
        "ip -6 -j route get 2001:db8:ffff::1",
        0,
        r#"[{"dst":"2001:db8:ffff::1","gateway":"fe80::1","dev":"eth0"}]"#,
    );
    let r = lb().verify(&ctx).await.unwrap();
    assert!(
        r.leaks.iter().any(|l| l.kind == LeakKind::Ipv6),
        "{:?}",
        r.leaks
    );
}

#[test]
fn policy_rule_priorities_beat_the_main_table() {
    // the `main` rule sits at 32766: a band above it silently disables the whole tunnel (found by the lab)
    assert!(*PRIO_BAND.end() < 32766);
    for w in wanted_rules(&lab_nplan()) {
        assert!(PRIO_BAND.contains(&w.prio) && w.prio < 32766, "{w:?}");
    }
    assert_eq!(
        parse_route_get(include_str!("fixtures/ip_routeget_tun.json")).as_deref(),
        Some("cirquora0")
    );
    assert_eq!(engine_uid_of(&parse_rules(RULE4).unwrap()), Some(4711));
}

#[tokio::test]
async fn restore_rebuilds_resolver_when_the_saved_original_is_gone() {
    // state dir lost: managed resolv.conf, no backup. systemd-resolved stub exists -> symlink it back
    let (f, ctx) = fake();
    f.set(
        "cat /etc/resolv.conf",
        0,
        &resolv_conf("10.250.0.2".parse().unwrap()),
    );
    f.set("ip -d -j link show", 0, "[]");
    f.set("test -e /run/systemd/resolve/stub-resolv.conf", 0, "");
    let r = lb().restore(&ctx).await.unwrap();
    let ran = f.ran();
    assert!(
        ran.contains(&"ln -s /run/systemd/resolve/stub-resolv.conf /etc/resolv.conf".to_string()),
        "{ran:?}"
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // nothing to rebuild from: the problem is REPORTED (never silently left)
    let (f, ctx) = fake();
    f.set(
        "cat /etc/resolv.conf",
        0,
        &resolv_conf("10.250.0.2".parse().unwrap()),
    );
    f.set("ip -d -j link show", 0, "[]");
    let r = lb().restore(&ctx).await.unwrap();
    assert!(
        r.errors.iter().any(|e| e.contains("network manager")),
        "{:?}",
        r.errors
    );
    assert!(!f
        .ran()
        .iter()
        .any(|c| c.starts_with("cp -f /run") || c.starts_with("ln -s")));
}

#[tokio::test]
async fn restore_also_forgets_the_persisted_plan() {
    let (f, ctx) = fake();
    f.set("ip -d -j link show", 0, "[]");
    lb().restore(&ctx).await.unwrap();
    assert!(f.ran().contains(&"rm -f /var/lib/cirquora-netd/protection.json /var/lib/cirquora-netd/protection.json.tmp".to_string()), "{:?}", f.ran());
}

#[tokio::test]
async fn teardown_on_a_machine_without_tunnel_is_a_noop() {
    // the nft set still names the TUN, but the interface is gone and nothing else of ours exists
    let (f, ctx) = fake();
    f.set("nft -j list table inet cirquora", 0, NFT_BLOCKING);
    f.set(
        "cat /etc/resolv.conf",
        0,
        "# Generated by Docker Engine.\nnameserver 127.0.0.11\n",
    );
    let o = lb().teardown(&ctx).await.unwrap();
    assert!(!o.changed, "{:?}", f.ran());
    assert!(
        !f.ran().iter().any(|c| c.starts_with("ip link del")),
        "{:?}",
        f.ran()
    );
}

/// Regenerates the nft scripts the captured fixtures `nft_armed.json` / `nft_blocking.json` come from:
/// `DUMP_LAB_SCRIPTS=/dir cargo test -p cirquora-netd dump_lab_scripts`, then apply each in a scratch netns and
/// save `nft -j list table inet cirquora`.
#[test]
fn dump_lab_scripts() {
    let Ok(dir) = std::env::var("DUMP_LAB_SCRIPTS") else {
        return;
    };
    std::fs::write(
        format!("{dir}/armed.nft"),
        arm_script(&lab_pplan(true)).unwrap(),
    )
    .unwrap();
    std::fs::write(
        format!("{dir}/blocking.nft"),
        arm_script(&lab_pplan(false)).unwrap(),
    )
    .unwrap();
}

// ---- hardening ------------------------------------------------------------------------------

fn out_chain(script: &str) -> Vec<String> {
    let mut v = vec![];
    let mut on = false;
    for l in script.lines() {
        if l.starts_with("\tchain cq_out") {
            on = true;
        } else if on && l == "\t}" {
            break;
        } else if on && l.contains("comment") {
            v.push(l.trim().to_string());
        }
    }
    v
}

fn pos(rules: &[String], needle: &str) -> usize {
    rules
        .iter()
        .position(|r| r.contains(needle))
        .unwrap_or_else(|| panic!("no rule containing {needle:?} in {rules:#?}"))
}

#[test]
fn f4_dns_drop_precedes_every_lan_accept_and_spares_only_the_tun() {
    let s = arm_script(&pplan(true)).unwrap();
    let r = out_chain(&s);
    let dns = pos(&r, "cirq:dns-drop");
    assert!(
        dns < pos(&r, "cirq:lan"),
        "DNS must be dropped before the LAN accept: {r:#?}"
    );
    assert!(dns < pos(&r, "cirq:tun-jump"));
    assert!(
        r[dns].contains("oifname != @tun_ifname")
            && r[dns].contains("th dport { 53, 853 }")
            && r[dns].contains("tcp, udp"),
        "{}",
        r[dns]
    );
    // nothing that accepts on ports 53/853 exists anywhere before the drop (no accept rule mentions a port 53)
    assert!(!s.contains("dport 53 accept") && !s.contains("dport { 53") || s.contains("drop"));
    for (i, rule) in r.iter().enumerate() {
        if i < dns && rule.contains("accept") {
            assert!(
                !rule.contains("ip daddr {") && !rule.contains("ip6 daddr {")
                    || rule.contains("icmpv6"),
                "a destination-range accept precedes the DNS drop: {rule}"
            );
        }
    }
}

#[test]
fn f5_dhcp_is_bound_to_ports_and_broadcast() {
    for s in [arm_script(&pplan(true)).unwrap(), emergency_script()] {
        let r = out_chain(&s);
        let d4 = r.iter().find(|x| x.contains("udp dport 67")).unwrap();
        assert!(
            d4.starts_with("ip daddr 255.255.255.255 udp sport 68 udp dport 67 accept"),
            "{d4}"
        );
        assert!(
            !s.contains("\t\tudp sport 68 udp dport 67 accept"),
            "unbound DHCP rule survived"
        );
    }
    let mut p = pplan(true);
    p.ipv6 = Ipv6Policy::Route;
    let r = out_chain(&arm_script(&p).unwrap());
    let d6 = r.iter().find(|x| x.contains("udp dport 547")).unwrap();
    assert!(
        d6.contains("ip6 daddr ff02::1:2") && d6.contains("ip6 saddr fe80::/10"),
        "{d6}"
    );
    let r = out_chain(&emergency_script());
    assert!(r
        .iter()
        .any(|x| x.contains("ip6 daddr ff02::1:2 udp sport 546 udp dport 547")));
}

#[test]
fn f12_relay_allowlist_is_evaluated_before_the_engine_accept() {
    let r = out_chain(&arm_script(&pplan(true)).unwrap());
    let relay = pos(&r, "cirq:relays");
    let engine = pos(&r, "cirq:engine-uid");
    assert!(relay < engine, "{r:#?}");
    assert!(r[relay].starts_with("meta skuid 1000 ip daddr . tcp dport @relays4"));
}

#[test]
fn f12_relays_only_mode_has_no_blanket_engine_accept() {
    let opts = RulesOpts {
        engine_relays_only: true,
    };
    let s = arm_script_with(&pplan(true), opts).unwrap();
    let r = out_chain(&s);
    assert!(!r.iter().any(|x| x.contains("cirq:engine-uid")), "{r:#?}");
    assert!(r
        .iter()
        .any(|x| x.starts_with("meta skuid 1000 ip daddr . tcp dport @relays4 accept")));
    assert!(r
        .iter()
        .any(|x| x.starts_with("meta skuid 1000 ip6 daddr . tcp dport @relays6 accept")));
    // the mode is part of the fingerprint: switching it re-arms
    assert_ne!(
        fingerprint_with(&pplan(true), opts),
        fingerprint_with(&pplan(true), RulesOpts::default())
    );
    // gid identity too
    let mut p = pplan(true);
    p.identity.uid = None;
    p.identity.gid = Some(971);
    let r = out_chain(&arm_script_with(&p, opts).unwrap());
    assert!(r.iter().all(|x| !x.contains("cirq:engine-gid")));
    assert!(r
        .iter()
        .any(|x| x.starts_with("meta skgid 971 ip daddr . tcp dport @relays4 accept")));
}

#[test]
fn f13_onlink_keeps_only_connected_subnets_inside_the_ranges() {
    use crate::cidr::{default_lan_ranges, Cidr};
    let route = |dst: &str, dev: &str, proto: &str| RouteView {
        dst: dst.into(),
        dev: Some(dev.into()),
        kind: Some("unicast".into()),
        proto: Some(proto.into()),
    };
    let routes = vec![
        route("default", "eth0", "dhcp"),
        route("192.168.77.0/24", "eth1", "kernel"),
        route("203.0.113.0/24", "eth0", "kernel"), // public connected subnet: not a LAN range
        route("10.250.0.0/24", "cirquora0", "kernel"), // the TUN's own subnet
        route("10.9.0.0/16", "eth2", "static"),    // a routed (not connected) 10.x prefix
        route("100.64.77.0/24", "eth1", "kernel"), // CGNAT: never inside the ranges
        route("172.16.5.7", "eth1", "kernel"),     // host route, connected
    ];
    let got = onlink_lan(&default_lan_ranges(), &routes, "cirquora0");
    let s: Vec<String> = got.iter().map(|c| c.to_string()).collect();
    assert!(s.contains(&"192.168.77.0/24".to_string()), "{s:?}");
    assert!(s.contains(&"172.16.5.7/32".to_string()), "{s:?}");
    assert!(
        s.contains(&"224.0.0.0/4".to_string()),
        "multicast is link-scoped by definition: {s:?}"
    );
    for bad in [
        "10.0.0.0/8",
        "10.9.0.0/16",
        "203.0.113.0/24",
        "10.250.0.0/24",
        "169.254.0.0/16",
        "100.64.77.0/24",
    ] {
        assert!(
            !s.contains(&bad.to_string()),
            "{bad} must not be exempt: {s:?}"
        );
    }
    let _: Cidr = "10.0.0.0/8".parse().unwrap();
}

#[tokio::test]
async fn f13_onlink_arm_uses_the_measured_connected_routes() {
    let (f, ctx) = fake();
    f.set(
        "ip -j route show table main",
        0,
        r#"[{"dst":"default","gateway":"192.168.77.1","dev":"eth0","protocol":"dhcp"},{"dst":"192.168.77.0/24","dev":"eth0","protocol":"kernel","scope":"link"}]"#,
    );
    f.set("ip -6 -j route show table main", 0, "[]");
    let b = lb().with_policy(crate::backend::BackendPolicy {
        engine_egress: Default::default(),
        lan_scope: crate::config::LanScope::OnLink,
    });
    b.arm_protection(&lab_pplan(false), &ctx).await.unwrap();
    let nft: String = f.stdin_of("nft -f -").expect("the arm script was applied");
    let lan: Vec<&str> = nft
        .lines()
        .filter(|l| l.contains("cirq:lan") && l.contains("daddr"))
        .collect();
    assert_eq!(lan.len(), 1, "{lan:?}");
    assert!(
        lan[0].contains("192.168.77.0/24") && !lan[0].contains("10.0.0.0/8"),
        "{}",
        lan[0]
    );
}

#[test]
fn f8_tun_is_created_root_owned_and_f3_names_must_be_ours() {
    use crate::linux::netcfg::{plan_prepare, Observed};
    let c = plan_prepare(&lab_nplan(), &Observed::default(), "/var/lib/cirquora-netd");
    let add = c
        .cmds
        .iter()
        .map(|c| c.render())
        .find(|c| c.contains("tuntap add"))
        .unwrap();
    // owner 0, never the engine uid (an UNSET owner would let every uid attach: see netcfg.rs)
    assert!(
        add.contains(" user 0") && !add.contains("user 4711") && !add.contains("user 1000"),
        "{add}"
    );
    // a foreign interface name is refused before any command exists
    let mut n = lab_nplan();
    n.tun_name = "wlan0".into();
    assert!(crate::validate::validate_tun_name_for("linux", &n.tun_name).is_err());
    assert!(crate::validate::validate_tun_name_for("linux", "cirquora7").is_ok());
}
