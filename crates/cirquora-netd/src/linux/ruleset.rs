//! Pure generation of the nftables scripts (fed to `nft -f -` on stdin). No I/O: golden-testable anywhere.
//!
//! Table `inet cirquora`, three base chains (`out`, `in`, `fwd`; hook output/input/forward, policy drop) and
//! two helper chains (`permit_tun_out`, `permit_tun_in`) that hold the TUN permit. `block`/`unblock` only
//! flush/refill those two chains, so the posture change is one atomic transaction that cannot touch any other
//! permit. Every rule carries a `comment "cirq:<tag>"`, which `verify` uses to recognise our rules and to flag
//! foreign accepts.
//!
//! Replacement of an existing ruleset is ONE `nft -f` transaction:
//! `add table` (no-op when present) + `delete table` + `table { ... }`. nftables commits it atomically, so there is
//! never an instant with a half set (and never an instant without the deny).

use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use crate::proto::{ProtectionPlan, RelayAddr};
use cirquora_core::Ipv6Policy;
use std::fmt::Write as _;

pub const TABLE: &str = "cirquora";
pub const FAMILY: &str = "inet";
/// Packet mark set for the gid-matched engine egress (policy routing keeps it out of the TUN).
pub const FWMARK: u32 = 0x4352;

pub const CH_OUT: &str = "cq_out";
pub const CH_IN: &str = "cq_in";
pub const CH_FWD: &str = "cq_fwd";
pub const CH_PERMIT_OUT: &str = "permit_tun_out";
pub const CH_PERMIT_IN: &str = "permit_tun_in";
pub const CH_MARK: &str = "mark_out";
pub const SET_RELAYS4: &str = "relays4";
pub const SET_RELAYS6: &str = "relays6";
pub const SET_TUN: &str = "tun_ifname";
pub const CTR_UDP: &str = "blocked_udp";
pub const CTR_DNS: &str = "blocked_dns";
pub const FP_PREFIX: &str = "fp_";

pub const TAG_LOOPBACK: &str = "cirq:loopback";
pub const TAG_ENGINE_UID: &str = "cirq:engine-uid";
pub const TAG_ENGINE_GID: &str = "cirq:engine-gid";
pub const TAG_RELAYS: &str = "cirq:relays";
pub const TAG_DHCP: &str = "cirq:dhcp";
pub const TAG_ND: &str = "cirq:nd";
pub const TAG_LAN: &str = "cirq:lan";
pub const TAG_JUMP_TUN: &str = "cirq:tun-jump";
pub const TAG_TUN_PERMIT: &str = "cirq:tun-permit";
pub const TAG_CT: &str = "cirq:ct-established";
pub const TAG_DNS_DROP: &str = "cirq:dns-drop";
pub const TAG_UDP_DROP: &str = "cirq:udp-drop";
pub const TAG_V6_DROP: &str = "cirq:ipv6-drop";
pub const TAG_DENY: &str = "cirq:default-deny";
pub const TAG_FWD_DENY: &str = "cirq:forward-deny";
pub const TAG_MARK: &str = "cirq:mark-gid";
pub const TAG_EMERGENCY: &str = "cirq:emergency";

/// Knobs of the generated rule set that come from the helper's install-time config (`NetdConfig`), not from the
/// controller's plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RulesOpts {
    /// The engine identity may reach ONLY the plan's relay allow-list: `meta skuid U ip daddr . tcp dport
    /// @relays4 accept` instead of the blanket `meta skuid U accept`.
    pub engine_relays_only: bool,
}

/// DHCPv4 client request: bound to the limited broadcast address (never forwarded beyond the L2 segment) and
/// the DHCP ports. Unicast renewals to the server are NOT permitted: clients fall back to a broadcast REBIND
/// (before this rule any process that could bind port 68 could send UDP to any host on port 67).
pub const DHCP4_OUT: &str = "ip daddr 255.255.255.255 udp sport 68 udp dport 67 accept";
/// DHCPv6 client: link-local source to the All_DHCP_Relay_Agents_and_Servers multicast address only.
pub const DHCP6_OUT: &str =
    "ip6 saddr fe80::/10 ip6 daddr ff02::1:2 udp sport 546 udp dport 547 accept";

/// What the kill switch needs on Linux, or `Invalid` (BACKENDS.md: the OS-specific required fields).
pub fn check_plan(plan: &ProtectionPlan) -> Result<()> {
    plan.validate()?;
    let id = &plan.identity;
    if id.pid_file.is_some() && id.uid.is_none() && id.gid.is_none() {
        return Err(NetdError::Invalid(
            "linux backend matches the engine by identity.uid or identity.gid (pid_file is not supported)"
                .into(),
        ));
    }
    if id.uid.is_none() && id.gid.is_none() && plan.relay_allowlist.is_empty() {
        return Err(NetdError::Invalid(
            "linux backend needs identity.uid or identity.gid, or a non-empty relay allowlist that covers all egress"
                .into(),
        ));
    }
    Ok(())
}

/// Deduplicated, normalised LAN ranges split by family. A range contained in another one is dropped (nft
/// rejects overlapping intervals in one anonymous set). IPv6 ranges are dropped when IPv6 is blocked.
pub fn lan_sets(plan: &ProtectionPlan) -> (Vec<Cidr>, Vec<Cidr>) {
    lan_sets_for(plan.lan_exempt, &plan.lan_ranges, plan.ipv6)
}

pub fn lan_sets_for(exempt: bool, ranges: &[Cidr], v6: Ipv6Policy) -> (Vec<Cidr>, Vec<Cidr>) {
    if !exempt {
        return (vec![], vec![]);
    }
    let nets: Vec<Cidr> = ranges.iter().map(|c| c.network()).collect();
    let mut keep: Vec<Cidr> = vec![];
    for (i, c) in nets.iter().enumerate() {
        let dup_or_inside = nets.iter().enumerate().any(|(j, o)| {
            i != j && c.is_subnet_of(o) && (c != o || j < i) // exact duplicate: keep the first
        });
        if !dup_or_inside {
            keep.push(*c);
        }
    }
    let v4: Vec<Cidr> = keep.iter().copied().filter(|c| c.is_v4()).collect();
    let v6l: Vec<Cidr> = if v6 == Ipv6Policy::Route {
        keep.iter().copied().filter(|c| !c.is_v4()).collect()
    } else {
        vec![]
    };
    (v4, v6l)
}

fn join_cidrs(v: &[Cidr]) -> String {
    v.iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn sorted_relays(relays: &[RelayAddr]) -> Vec<RelayAddr> {
    let mut v = relays.to_vec();
    v.sort();
    v.dedup();
    v
}

fn relay_elems(relays: &[RelayAddr], v4: bool) -> Vec<String> {
    sorted_relays(relays)
        .into_iter()
        .filter(|r| r.ip.is_ipv4() == v4)
        .map(|r| format!("{} . {}", r.ip, r.port))
        .collect()
}

/// Stable fingerprint of everything in the plan except the relay set and the TUN permit. Stored as the name
/// of an empty marker set so `arm_protection` can tell "already in this state" without reading rules back.
pub fn fingerprint(plan: &ProtectionPlan) -> String {
    fingerprint_with(plan, RulesOpts::default())
}

pub fn fingerprint_with(plan: &ProtectionPlan, o: RulesOpts) -> String {
    let (l4, l6) = lan_sets(plan);
    let s = format!(
        "v2|{}|{:?}|{:?}|{:?}|{}|{}|{}",
        plan.tun_name,
        plan.identity.uid,
        plan.identity.gid,
        plan.ipv6,
        join_cidrs(&l4),
        join_cidrs(&l6),
        o.engine_relays_only
    );
    // FNV-1a 64: a change detector, not a security primitive.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{FP_PREFIX}{h:016x}")
}

fn set_decl(name: &str, ty: &str, elems: &[String]) -> String {
    let mut s = format!("\tset {name} {{\n\t\ttype {ty}\n");
    if !elems.is_empty() {
        let _ = writeln!(s, "\t\telements = {{ {} }}", elems.join(", "));
    }
    s.push_str("\t}\n");
    s
}

fn rule(s: &mut String, body: &str, tag: &str) {
    let _ = writeln!(s, "\t\t{body} comment \"{tag}\"");
}

fn permit_tun_rules(out: bool) -> String {
    let d = if out { "oifname" } else { "iifname" };
    format!("{d} @{SET_TUN} accept comment \"{TAG_TUN_PERMIT}\"")
}

/// The full atomic replacement script for `arm_protection`.
pub fn arm_script(plan: &ProtectionPlan) -> Result<String> {
    arm_script_with(plan, RulesOpts::default())
}

pub fn arm_script_with(plan: &ProtectionPlan, opts: RulesOpts) -> Result<String> {
    check_plan(plan)?;
    let (lan4, lan6) = lan_sets(plan);
    let route6 = plan.ipv6 == Ipv6Policy::Route;
    let id = &plan.identity;
    let mut s = String::new();
    let _ = writeln!(s, "add table {FAMILY} {TABLE}");
    let _ = writeln!(s, "delete table {FAMILY} {TABLE}");
    let _ = writeln!(s, "table {FAMILY} {TABLE} {{");
    let _ = writeln!(s, "\tcounter {CTR_UDP} {{ }}");
    let _ = writeln!(s, "\tcounter {CTR_DNS} {{ }}");
    s.push_str(&set_decl(
        SET_TUN,
        "ifname",
        &[format!("\"{}\"", plan.tun_name)],
    ));
    s.push_str(&set_decl(
        SET_RELAYS4,
        "ipv4_addr . inet_service",
        &relay_elems(&plan.relay_allowlist, true),
    ));
    s.push_str(&set_decl(
        SET_RELAYS6,
        "ipv6_addr . inet_service",
        &relay_elems(&plan.relay_allowlist, false),
    ));
    s.push_str(&set_decl(&fingerprint_with(plan, opts), "ifname", &[]));

    // Helper chains holding the TUN permit (flushed by `block`, refilled by `unblock`).
    let _ = writeln!(s, "\tchain {CH_PERMIT_OUT} {{");
    if plan.permit_tunnel {
        let _ = writeln!(s, "\t\t{}", permit_tun_rules(true));
    }
    let _ = writeln!(s, "\t}}");
    let _ = writeln!(s, "\tchain {CH_PERMIT_IN} {{");
    if plan.permit_tunnel {
        let _ = writeln!(s, "\t\t{}", permit_tun_rules(false));
    }
    let _ = writeln!(s, "\t}}");

    if id.uid.is_none() && id.gid.is_some() {
        // gid-only identity: policy routing cannot match gids, so mark the engine's packets (route-type
        // chain re-routes after marking). Not a permit: the filter chain below accepts by `skgid`.
        let _ = writeln!(
            s,
            "\tchain {CH_MARK} {{\n\t\ttype route hook output priority -150 ; policy accept ;"
        );
        rule(
            &mut s,
            &format!(
                "meta skgid {} meta mark set {FWMARK:#x}",
                id.gid.unwrap_or(0)
            ),
            TAG_MARK,
        );
        let _ = writeln!(s, "\t}}");
    }

    // ---- output ----
    let _ = writeln!(
        s,
        "\tchain {CH_OUT} {{\n\t\ttype filter hook output priority 0 ; policy drop ;"
    );
    rule(&mut s, "oifname \"lo\" accept", TAG_LOOPBACK);
    // Own egress. The relay allow-list rule of each selector is evaluated BEFORE its blanket accept, so the
    // allow-list is what decides in `relays_only` mode and what counts first otherwise.
    let mut sels: Vec<(String, &str)> = vec![];
    if let Some(u) = id.uid {
        sels.push((format!("meta skuid {u}"), TAG_ENGINE_UID));
    }
    if let Some(g) = id.gid {
        sels.push((format!("meta skgid {g}"), TAG_ENGINE_GID));
    }
    for (sel, _) in &sels {
        rule(
            &mut s,
            &format!("{sel} ip daddr . tcp dport @{SET_RELAYS4} accept"),
            TAG_RELAYS,
        );
        rule(
            &mut s,
            &format!("{sel} ip6 daddr . tcp dport @{SET_RELAYS6} accept"),
            TAG_RELAYS,
        );
    }
    if !opts.engine_relays_only {
        for (sel, tag) in &sels {
            rule(&mut s, &format!("{sel} accept"), tag);
        }
    }
    if sels.is_empty() {
        // Relay-only mode: the destination allowlist is all there is.
        rule(
            &mut s,
            &format!("ip daddr . tcp dport @{SET_RELAYS4} accept"),
            TAG_RELAYS,
        );
        rule(
            &mut s,
            &format!("ip6 daddr . tcp dport @{SET_RELAYS6} accept"),
            TAG_RELAYS,
        );
    }
    rule(&mut s, DHCP4_OUT, TAG_DHCP);
    if route6 {
        rule(&mut s, DHCP6_OUT, TAG_DHCP);
        rule(
            &mut s,
            "ip6 daddr { fe80::/10, ff02::/16 } icmpv6 type { nd-router-solicit, nd-neighbor-solicit, nd-neighbor-advert } accept",
            TAG_ND,
        );
    }
    // DNS never goes anywhere but into the tunnel. This drop sits BEFORE the LAN accepts (a LAN host or a
    // hotspot's RFC1918 resolver must not see query names) and applies to everything not leaving through the TUN.
    rule(
        &mut s,
        &format!(
            "oifname != @{SET_TUN} meta l4proto {{ tcp, udp }} th dport {{ 53, 853 }} counter name {CTR_DNS} drop"
        ),
        TAG_DNS_DROP,
    );
    if !lan4.is_empty() {
        rule(
            &mut s,
            &format!("ip daddr {{ {} }} accept", join_cidrs(&lan4)),
            TAG_LAN,
        );
    }
    if !lan6.is_empty() {
        rule(
            &mut s,
            &format!("ip6 daddr {{ {} }} accept", join_cidrs(&lan6)),
            TAG_LAN,
        );
    }
    rule(&mut s, &format!("jump {CH_PERMIT_OUT}"), TAG_JUMP_TUN);
    rule(
        &mut s,
        &format!("meta l4proto udp counter name {CTR_UDP} drop"),
        TAG_UDP_DROP,
    );
    if !route6 {
        rule(&mut s, "meta nfproto ipv6 counter drop", TAG_V6_DROP);
    }
    rule(&mut s, "counter drop", TAG_DENY);
    let _ = writeln!(s, "\t}}");

    // ---- input ----
    let _ = writeln!(
        s,
        "\tchain {CH_IN} {{\n\t\ttype filter hook input priority 0 ; policy drop ;"
    );
    rule(&mut s, "iifname \"lo\" accept", TAG_LOOPBACK);
    rule(&mut s, "ct state established,related accept", TAG_CT);
    rule(&mut s, "udp sport 67 udp dport 68 accept", TAG_DHCP);
    if route6 {
        rule(
            &mut s,
            "ip6 saddr fe80::/10 udp sport 547 udp dport 546 accept",
            TAG_DHCP,
        );
        rule(
            &mut s,
            "icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert } accept",
            TAG_ND,
        );
    }
    if !lan4.is_empty() {
        rule(
            &mut s,
            &format!("ip saddr {{ {} }} accept", join_cidrs(&lan4)),
            TAG_LAN,
        );
    }
    if !lan6.is_empty() {
        rule(
            &mut s,
            &format!("ip6 saddr {{ {} }} accept", join_cidrs(&lan6)),
            TAG_LAN,
        );
    }
    rule(&mut s, &format!("jump {CH_PERMIT_IN}"), TAG_JUMP_TUN);
    rule(&mut s, "counter drop", TAG_DENY);
    let _ = writeln!(s, "\t}}");

    // ---- forward: nothing may be routed through this host (Docker/VM bridges, V21) ----
    let _ = writeln!(
        s,
        "\tchain {CH_FWD} {{\n\t\ttype filter hook forward priority 0 ; policy drop ;"
    );
    rule(&mut s, "counter drop", TAG_FWD_DENY);
    let _ = writeln!(s, "\t}}");
    let _ = writeln!(s, "}}");
    Ok(s)
}

/// The fail-closed fallback (`NetBackend::emergency_block`): independent of any plan or state file. Table
/// `inet cirquora` (so `restore`/`disarm`/the next `arm_protection` replace it atomically), policy drop on
/// output/input/forward, and ONLY: loopback, DHCPv4/DHCPv6 client traffic, IPv6 neighbour discovery and
/// replies to what we sent. No relays, no LAN, no engine exemption, no TUN permit (empty `tun_ifname` set).
/// Marked with the rule tag `cirq:emergency` so tools can tell a fallback table from a planned one.
pub fn emergency_script() -> String {
    let mut s = String::new();
    let _ = writeln!(s, "add table {FAMILY} {TABLE}");
    let _ = writeln!(s, "delete table {FAMILY} {TABLE}");
    let _ = writeln!(s, "table {FAMILY} {TABLE} {{");
    let _ = writeln!(s, "\tcounter {CTR_UDP} {{ }}");
    let _ = writeln!(s, "\tcounter {CTR_DNS} {{ }}");
    s.push_str(&set_decl(SET_TUN, "ifname", &[]));
    s.push_str(&set_decl(SET_RELAYS4, "ipv4_addr . inet_service", &[]));
    s.push_str(&set_decl(SET_RELAYS6, "ipv6_addr . inet_service", &[]));
    let _ = writeln!(s, "\tchain {CH_PERMIT_OUT} {{\n\t}}");
    let _ = writeln!(s, "\tchain {CH_PERMIT_IN} {{\n\t}}");
    let _ = writeln!(
        s,
        "\tchain {CH_OUT} {{\n\t\ttype filter hook output priority 0 ; policy drop ;"
    );
    rule(&mut s, "oifname \"lo\" accept", TAG_LOOPBACK);
    rule(&mut s, DHCP4_OUT, TAG_DHCP);
    rule(&mut s, DHCP6_OUT, TAG_DHCP);
    rule(
        &mut s,
        "ip6 daddr { fe80::/10, ff02::/16 } icmpv6 type { nd-router-solicit, nd-neighbor-solicit, nd-neighbor-advert } accept",
        TAG_ND,
    );
    rule(&mut s, &format!("jump {CH_PERMIT_OUT}"), TAG_JUMP_TUN);
    rule(&mut s, "counter drop", TAG_DENY);
    rule(&mut s, "counter drop", TAG_EMERGENCY);
    let _ = writeln!(s, "\t}}");
    let _ = writeln!(
        s,
        "\tchain {CH_IN} {{\n\t\ttype filter hook input priority 0 ; policy drop ;"
    );
    rule(&mut s, "iifname \"lo\" accept", TAG_LOOPBACK);
    rule(&mut s, "ct state established,related accept", TAG_CT);
    rule(&mut s, "udp sport 67 udp dport 68 accept", TAG_DHCP);
    rule(
        &mut s,
        "ip6 saddr fe80::/10 udp sport 547 udp dport 546 accept",
        TAG_DHCP,
    );
    rule(
        &mut s,
        "icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert, nd-router-advert } accept",
        TAG_ND,
    );
    rule(&mut s, &format!("jump {CH_PERMIT_IN}"), TAG_JUMP_TUN);
    rule(&mut s, "counter drop", TAG_DENY);
    let _ = writeln!(s, "\t}}");
    let _ = writeln!(
        s,
        "\tchain {CH_FWD} {{\n\t\ttype filter hook forward priority 0 ; policy drop ;"
    );
    rule(&mut s, "counter drop", TAG_FWD_DENY);
    let _ = writeln!(s, "\t}}");
    let _ = writeln!(s, "}}");
    s
}

/// Replace only the relay sets (one transaction).
pub fn relays_script(relays: &[RelayAddr]) -> String {
    let mut s = String::new();
    for (name, v4) in [(SET_RELAYS4, true), (SET_RELAYS6, false)] {
        let _ = writeln!(s, "flush set {FAMILY} {TABLE} {name}");
        let e = relay_elems(relays, v4);
        if !e.is_empty() {
            let _ = writeln!(
                s,
                "add element {FAMILY} {TABLE} {name} {{ {} }}",
                e.join(", ")
            );
        }
    }
    s
}

/// `Armed -> Blocking`: stop permitting the TUN (one transaction).
pub fn block_script() -> String {
    format!("flush chain {FAMILY} {TABLE} {CH_PERMIT_OUT}\nflush chain {FAMILY} {TABLE} {CH_PERMIT_IN}\n")
}

/// `Blocking -> Armed`: permit the TUN again (one transaction). The interface name comes from the
/// `tun_ifname` set, so the script is static.
pub fn unblock_script() -> String {
    format!(
        "flush chain {FAMILY} {TABLE} {CH_PERMIT_OUT}\nflush chain {FAMILY} {TABLE} {CH_PERMIT_IN}\nadd rule {FAMILY} {TABLE} {CH_PERMIT_OUT} oifname @{SET_TUN} accept comment \"{TAG_TUN_PERMIT}\"\nadd rule {FAMILY} {TABLE} {CH_PERMIT_IN} iifname @{SET_TUN} accept comment \"{TAG_TUN_PERMIT}\"\n"
    )
}

/// `(chain, tag) -> number of rules` as written in a script produced by [`arm_script`]. Compared with the
/// same count read back from the kernel to decide that a ruleset is still intact (a deleted or added rule
/// changes the counts).
pub fn expected_tag_counts(script: &str) -> std::collections::BTreeMap<(String, String), usize> {
    let mut m = std::collections::BTreeMap::new();
    let mut chain: Option<String> = None;
    for l in script.lines() {
        if let Some(rest) = l.strip_prefix("\tchain ") {
            chain = rest.split_whitespace().next().map(String::from);
        } else if l == "\t}" {
            chain = None;
        } else if let (Some(c), Some(i)) = (&chain, l.find("comment \"cirq:")) {
            let tag = l[i + 9..].trim_end_matches('"').to_string();
            *m.entry((c.clone(), tag)).or_insert(0) += 1;
        }
    }
    m
}
