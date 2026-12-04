//! Planning of the tunnel part: TUN device, addresses, policy routing, resolver. Pure: given the plan and what
//! was observed on the machine, produce the minimal list of commands (argument arrays; the `ip`/`resolvectl`/
//! `cp`/`tee` tools). With nothing observed (dry-run) this is the full plan.
//!
//! Routing design (never touches the main table, so the machine's own default route stays intact and a
//! flushed/deleted TUN simply leaves traffic on routes that the kill switch drops):
//!
//! ```text
//! prio 4700   uidrange U-U            lookup main      (engine egress keeps the physical default route)
//! prio 4701   uidrange U-U            unreachable      (engine never falls through into the TUN)
//! prio 471x   to <LAN range>          suppress_prefixlength 0 lookup main   (on-link LAN stays on the wire)
//! prio 4790                           lookup 47471     (everything else: table 47471 = default dev TUN)
//! ```
//! gid-only identity uses `fwmark 0x4352` (set by the nft `mark_out` route chain) instead of `uidrange`.

use super::measure::*;
use super::ruleset::{lan_sets_for, FWMARK};
use crate::exec::Cmd;
use crate::proto::NetPlan;
use cirquora_core::Ipv6Policy;
use std::net::IpAddr;

pub const ROUTE_TABLE: u32 = 47471;
pub const PRIO_ENGINE: u32 = 4700;
pub const PRIO_ENGINE_BLOCK: u32 = 4701;
pub const PRIO_ENGINE_MARK: u32 = 4702;
pub const PRIO_ENGINE_MARK_BLOCK: u32 = 4703;
pub const PRIO_LAN_BASE: u32 = 4710;
pub const PRIO_DEFAULT: u32 = 4790;
/// Every policy rule we own has a priority in this band (stateless discovery by `restore`).
/// Must stay below 32766: the `main` table rule is evaluated at 32766, ours have to win against it.
pub const PRIO_BAND: std::ops::RangeInclusive<u32> = 4700..=4799;
pub const DEFAULT_TUN: &str = "cirquora0";
pub const TUN_PREFIX: &str = "cirquora";
pub const RESOLV_CONF: &str = "/etc/resolv.conf";

pub fn ip(args: &[&str]) -> Cmd {
    Cmd::new("ip", args.iter().copied())
}
pub fn ip_f(six: bool, args: &[&str]) -> Cmd {
    let mut v: Vec<&str> = vec![];
    if six {
        v.push("-6");
    }
    v.extend_from_slice(args);
    Cmd::new("ip", v)
}

/// One wanted policy rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WantRule {
    pub six: bool,
    pub prio: u32,
    pub canon: String,
    /// Arguments after `ip [-6] rule add`.
    pub args: Vec<String>,
}

fn mark_s() -> String {
    format!("{FWMARK:#x}")
}

pub fn wanted_rules(plan: &NetPlan) -> Vec<WantRule> {
    let mut out = vec![];
    let id = &plan.identity;
    for six in [false, true] {
        let mut mk = |prio: u32, sel: Vec<String>, canon: String| {
            out.push(WantRule {
                six,
                prio,
                canon,
                args: sel,
            });
        };
        let lookup_main = |prio: u32, sel: &[&str]| -> Vec<String> {
            let mut v: Vec<String> = sel.iter().map(|s| s.to_string()).collect();
            v.extend([
                "lookup".into(),
                "main".into(),
                "priority".into(),
                prio.to_string(),
            ]);
            v
        };
        let unreachable = |prio: u32, sel: &[&str]| -> Vec<String> {
            let mut v: Vec<String> = sel.iter().map(|s| s.to_string()).collect();
            v.extend(["unreachable".into(), "priority".into(), prio.to_string()]);
            v
        };
        if let Some(u) = id.uid {
            let r = format!("{u}-{u}");
            mk(
                PRIO_ENGINE,
                lookup_main(PRIO_ENGINE, &["uidrange", &r]),
                canon_rule(PRIO_ENGINE, Some(&r), None, None, false, "lookup main"),
            );
            mk(
                PRIO_ENGINE_BLOCK,
                unreachable(PRIO_ENGINE_BLOCK, &["uidrange", &r]),
                canon_rule(
                    PRIO_ENGINE_BLOCK,
                    Some(&r),
                    None,
                    None,
                    false,
                    "unreachable",
                ),
            );
        }
        if let Some(_g) = id.gid {
            let m = mark_s();
            mk(
                PRIO_ENGINE_MARK,
                lookup_main(PRIO_ENGINE_MARK, &["fwmark", &m]),
                canon_rule(PRIO_ENGINE_MARK, None, Some(&m), None, false, "lookup main"),
            );
            mk(
                PRIO_ENGINE_MARK_BLOCK,
                unreachable(PRIO_ENGINE_MARK_BLOCK, &["fwmark", &m]),
                canon_rule(
                    PRIO_ENGINE_MARK_BLOCK,
                    None,
                    Some(&m),
                    None,
                    false,
                    "unreachable",
                ),
            );
        }
        let (l4, l6) = lan_sets_for(plan.lan_exempt, &plan.lan_ranges, plan.ipv6);
        for (i, c) in (if six { &l6 } else { &l4 }).iter().enumerate() {
            let prio = PRIO_LAN_BASE + i as u32;
            let to = c.to_string();
            mk(
                prio,
                vec![
                    "to".into(),
                    to.clone(),
                    "suppress_prefixlength".into(),
                    "0".into(),
                    "lookup".into(),
                    "main".into(),
                    "priority".into(),
                    prio.to_string(),
                ],
                canon_rule(prio, None, None, Some(&to), true, "lookup main"),
            );
        }
        if plan.default_route_via_tun {
            mk(
                PRIO_DEFAULT,
                vec![
                    "lookup".into(),
                    ROUTE_TABLE.to_string(),
                    "priority".into(),
                    PRIO_DEFAULT.to_string(),
                ],
                canon_rule(
                    PRIO_DEFAULT,
                    None,
                    None,
                    None,
                    false,
                    &format!("lookup {ROUTE_TABLE}"),
                ),
            );
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DnsMode {
    #[default]
    File,
    Resolved,
}

/// What was observed on the machine before planning `prepare`.
#[derive(Clone, Debug, Default)]
pub struct Observed {
    pub link: LinkView,
    pub rules4: Vec<RuleView>,
    pub rules6: Vec<RuleView>,
    pub routes4: Vec<RouteView>,
    pub routes6: Vec<RouteView>,
    pub dns_mode: DnsMode,
    /// `ip -6` works on this machine (IPv6 enabled in the kernel/namespace).
    pub v6_available: bool,
    /// `/etc/resolv.conf` is currently a symlink to this target.
    pub resolv_symlink: Option<String>,
    pub resolv: ResolvView,
}

pub struct Planned {
    pub cmds: Vec<Cmd>,
    pub notes: Vec<String>,
}

/// Write a root-only marker file (the daemon's umask may be permissive: chmod explicitly).
fn write_marker(c: &mut Vec<Cmd>, path: &str, content: String) {
    c.push(Cmd::new("tee", [path]).with_stdin(content));
    c.push(Cmd::new("chmod", ["0600", path]));
}

pub fn state_file(state: &str, name: &str) -> String {
    format!("{}/{}", state.trim_end_matches('/'), name)
}

pub fn plan_prepare(plan: &NetPlan, obs: &Observed, state: &str) -> Planned {
    let mut c: Vec<Cmd> = vec![];
    let mut notes = vec![];
    let tun = plan.tun_name.as_str();

    c.push(Cmd::new(
        "install",
        ["-d", "-m", "0700", "-o", "root", "-g", "root", state],
    ));
    write_marker(&mut c, &state_file(state, "tun.name"), format!("{tun}\n"));
    // 1. TUN device: persistent and owned by uid 0. The kernel lets ANY process attach to a persistent TUN
    // whose owner is UNSET (`tun_not_capable`: an invalid owner/group means "no restriction"; found by the leak lab:
    // a device created without `user` could be attached to by every uid), so the owner is set explicitly to 0:
    // only euid 0 / CAP_NET_ADMIN can attach, not the engine uid and not any user of a multi-user host. The
    // helper attaches and hands the descriptor only to the authenticated controller (`tun_handoff`).
    if !obs.link.exists {
        c.push(ip(&[
            "tuntap", "add", "dev", tun, "mode", "tun", "user", "0",
        ]));
    }
    let mtu = plan.mtu.to_string();
    if !obs.link.exists || !obs.link.up || obs.link.mtu != Some(plan.mtu as u32) {
        c.push(ip(&["link", "set", "dev", tun, "mtu", &mtu, "up"]));
    }
    // 2. addresses
    let mut want_addrs = vec![plan.tun_addr_v4.to_string()];
    if let Some(a6) = plan.tun_addr_v6 {
        want_addrs.push(a6.to_string());
    }
    for a in &want_addrs {
        if !obs.link.addrs.contains(a) {
            c.push(ip(&["addr", "add", a, "dev", tun]));
        }
    }
    // 3. policy rules: stale ones of ours out, missing ones in (engine exceptions first, default rule last)
    let want = wanted_rules(plan);
    for six in [false, true] {
        if six && !obs.v6_available {
            continue;
        }
        let have = if six { &obs.rules6 } else { &obs.rules4 };
        let wfam: Vec<&WantRule> = want.iter().filter(|w| w.six == six).collect();
        for h in have.iter().filter(|h| PRIO_BAND.contains(&h.prio)) {
            if !wfam.iter().any(|w| w.canon == h.canon) {
                c.push(
                    ip_f(six, &["rule", "del", "priority", &h.prio.to_string()]).allow_codes(&[2]),
                );
            }
        }
        for w in wfam {
            if !have.iter().any(|h| h.canon == w.canon) {
                let mut a: Vec<&str> = vec!["rule", "add"];
                a.extend(w.args.iter().map(|s| s.as_str()));
                c.push(ip_f(six, &a));
            }
        }
    }
    // 4. the TUN default route lives in its own table (the final rule above activates it)
    if plan.default_route_via_tun {
        let t = ROUTE_TABLE.to_string();
        let has4 = obs
            .routes4
            .iter()
            .any(|r| r.dst == "default" && r.dev.as_deref() == Some(tun));
        if !has4 {
            c.push(ip(&[
                "route", "replace", "default", "dev", tun, "table", &t,
            ]));
        }
        match plan.ipv6 {
            _ if !obs.v6_available => {}
            Ipv6Policy::Route => {
                if !obs
                    .routes6
                    .iter()
                    .any(|r| r.dst == "default" && r.dev.as_deref() == Some(tun))
                {
                    c.push(ip_f(
                        true,
                        &["route", "replace", "default", "dev", tun, "table", &t],
                    ));
                }
            }
            Ipv6Policy::Block => {
                if !obs
                    .routes6
                    .iter()
                    .any(|r| r.dst == "default" && r.kind.as_deref() == Some("unreachable"))
                {
                    c.push(ip_f(
                        true,
                        &["route", "replace", "unreachable", "default", "table", &t],
                    ));
                }
            }
        }
    }
    // 5. resolver
    if plan.dns_redirect {
        if let Some(dns) = plan.dns_server {
            c.extend(plan_dns_set(dns, tun, obs, state, &mut notes));
        }
    }
    Planned { cmds: c, notes }
}

fn plan_dns_set(
    dns: IpAddr,
    tun: &str,
    obs: &Observed,
    state: &str,
    notes: &mut Vec<String>,
) -> Vec<Cmd> {
    let mut c = vec![];
    let dns_s = dns.to_string();
    match obs.dns_mode {
        DnsMode::Resolved => {
            c.push(Cmd::new("resolvectl", ["dns", tun, &dns_s]));
            c.push(Cmd::new("resolvectl", ["domain", tun, "~."]));
            c.push(Cmd::new("resolvectl", ["default-route", tun, "yes"]));
            c.push(Cmd::new("resolvectl", ["llmnr", tun, "no"]));
            c.push(Cmd::new("resolvectl", ["mdns", tun, "no"]));
            write_marker(&mut c, &state_file(state, "dns.mode"), "resolved\n".into());
            notes.push(
                "dns: systemd-resolved link settings on the TUN (vanish with the interface)".into(),
            );
        }
        DnsMode::File => {
            let want = resolv_conf(dns);
            let orig = state_file(state, "resolv.conf.orig");
            let link = state_file(state, "resolv.link");
            if !obs.resolv.managed {
                // remember the original BEFORE overwriting
                if let Some(t) = &obs.resolv_symlink {
                    write_marker(&mut c, &link, format!("{t}\n"));
                } else {
                    c.push(Cmd::new("rm", ["-f", link.as_str()]));
                }
                c.push(Cmd::new("cp", ["-p", RESOLV_CONF, orig.as_str()]));
                if obs.resolv_symlink.is_some() {
                    c.push(Cmd::new("rm", ["-f", RESOLV_CONF]));
                }
            }
            c.push(Cmd::new("tee", [RESOLV_CONF]).with_stdin(want));
            c.push(Cmd::new("chmod", ["0644", RESOLV_CONF]));
            write_marker(&mut c, &state_file(state, "dns.mode"), "file\n".into());
            notes.push("dns: /etc/resolv.conf overridden, original saved in the state dir".into());
        }
    }
    c
}

/// Everything `prepare` did, reversed. `names`: TUN interface(s) to delete. `dns`: observed resolver state.
/// Where a usable resolver configuration can be rebuilt from when the saved original is gone (state dir lost).
pub const RESOLV_FALLBACKS: &[(&str, bool)] = &[
    ("/run/systemd/resolve/stub-resolv.conf", true),
    ("/run/NetworkManager/no-stub-resolv.conf", false),
    ("/run/NetworkManager/resolv.conf", false),
    ("/run/resolvconf/resolv.conf", false),
];

pub struct TeardownObs {
    /// First existing entry of [`RESOLV_FALLBACKS`] (probed only when there is no saved original).
    pub resolv_fallback: Option<(String, bool)>,
    pub tun_names: Vec<String>,
    pub rules4: Vec<RuleView>,
    pub rules6: Vec<RuleView>,
    pub v6_available: bool,
    pub dns_mode: Option<DnsMode>,
    pub resolv_managed: bool,
    pub resolv_link_target: Option<String>,
    pub orig_exists: bool,
}

impl TeardownObs {
    /// What a dry run assumes (no probing): default TUN, the default LAN rule layout, file-mode DNS.
    pub fn assumed() -> Self {
        let lan = crate::cidr::default_lan_ranges();
        let (v4, v6) = lan_sets_for(true, &lan, Ipv6Policy::Route);
        let mk = |n: usize, extra: &[u32]| -> Vec<RuleView> {
            let mut v: Vec<RuleView> = extra
                .iter()
                .map(|p| RuleView {
                    prio: *p,
                    canon: String::new(),
                })
                .collect();
            v.extend((0..n).map(|i| RuleView {
                prio: PRIO_LAN_BASE + i as u32,
                canon: String::new(),
            }));
            v.push(RuleView {
                prio: PRIO_DEFAULT,
                canon: String::new(),
            });
            v
        };
        let both = [
            PRIO_ENGINE,
            PRIO_ENGINE_BLOCK,
            PRIO_ENGINE_MARK,
            PRIO_ENGINE_MARK_BLOCK,
        ];
        Self {
            tun_names: vec![DEFAULT_TUN.into()],
            v6_available: true,
            rules4: mk(v4.len(), &both),
            rules6: mk(v6.len(), &both),
            dns_mode: Some(DnsMode::File),
            resolv_managed: true,
            resolv_link_target: None,
            resolv_fallback: None,
            orig_exists: true,
        }
    }
}

/// Reverse of `plan_prepare`: DNS, rules (priority order reversed), routes, TUN. Tolerates missing pieces.
pub fn plan_teardown(o: &TeardownObs, state: &str, notes: &mut Vec<String>) -> Vec<Cmd> {
    let mut c = vec![];
    // DNS first (restore the original resolver)
    c.extend(plan_dns_restore(o, state, notes));
    // activation rule first when removing: default (4790) down to engine rules
    for six in [false, true] {
        if six && !o.v6_available {
            continue;
        }
        let mut rs: Vec<u32> = (if six { &o.rules6 } else { &o.rules4 })
            .iter()
            .filter(|r| PRIO_BAND.contains(&r.prio))
            .map(|r| r.prio)
            .collect();
        rs.sort_unstable_by(|a, b| b.cmp(a));
        for p in rs {
            c.push(ip_f(six, &["rule", "del", "priority", &p.to_string()]).allow_codes(&[2]));
        }
        c.push(
            ip_f(six, &["route", "flush", "table", &ROUTE_TABLE.to_string()]).allow_codes(&[1, 2]),
        );
    }
    for n in &o.tun_names {
        c.push(ip(&["link", "del", "dev", n]).allow_codes(&[1, 2]));
    }
    c.push(Cmd::new(
        "rm",
        ["-f", state_file(state, "tun.name").as_str()],
    ));
    c
}

pub fn plan_dns_restore(o: &TeardownObs, state: &str, notes: &mut Vec<String>) -> Vec<Cmd> {
    let mut c = vec![];
    let orig = state_file(state, "resolv.conf.orig");
    let link = state_file(state, "resolv.link");
    let mode = state_file(state, "dns.mode");
    match o.dns_mode {
        Some(DnsMode::Resolved) => {
            for n in &o.tun_names {
                c.push(Cmd::new("resolvectl", ["revert", n]).allow_codes(&[1]));
            }
            c.push(Cmd::new("rm", ["-f", mode.as_str()]));
        }
        Some(DnsMode::File) | None => {
            if o.resolv_managed {
                if let Some(t) = &o.resolv_link_target {
                    c.push(Cmd::new("rm", ["-f", RESOLV_CONF]));
                    c.push(Cmd::new("ln", ["-s", t.as_str(), RESOLV_CONF]));
                } else if o.orig_exists {
                    c.push(Cmd::new("cp", ["-f", orig.as_str(), RESOLV_CONF]));
                } else if let Some((src, symlink)) = &o.resolv_fallback {
                    if *symlink {
                        c.push(Cmd::new("rm", ["-f", RESOLV_CONF]));
                        c.push(Cmd::new("ln", ["-s", src.as_str(), RESOLV_CONF]));
                    } else {
                        c.push(Cmd::new("cp", ["-f", src.as_str(), RESOLV_CONF]));
                    }
                    notes.push(format!(
                        "dns: no saved original; rebuilt /etc/resolv.conf from {src}"
                    ));
                } else {
                    notes.push(
                        "dns: our resolv.conf is in place but no saved original exists; run your network manager to regenerate it"
                            .into(),
                    );
                }
            } else if o.dns_mode.is_some() {
                notes.push(
                    "dns: /etc/resolv.conf was changed by someone else since; left untouched"
                        .into(),
                );
            }
            c.push(Cmd::new(
                "rm",
                ["-f", orig.as_str(), link.as_str(), mode.as_str()],
            ));
        }
    }
    c
}
