//! Measurement: turns what the OS reported (filter enumeration, adapters, routes) into a
//! [`ProtectionReport`]. Pure functions over data, so every rule is tested on the host with synthetic
//! fixtures. Nothing here looks at what we "asked for": the expected values (TUN name, DNS server, routes) come
//! from the WFP provider metadata and the session file only to know WHAT to look for.

use super::native::{AdapterInfo, ObservedFilter, RouteInfo, WfpSnapshot};
use super::plan::{parse_filter_name, Action, Cond, Group, IfRef, Layer, PROTO_TCP, PROTO_UDP};
use super::state::Session;
use crate::cidr::{permitted_lan_supersets, Cidr};
use crate::proto::*;

pub struct Observed {
    pub wfp: WfpSnapshot,
    pub adapters: Vec<AdapterInfo>,
    pub routes: Vec<RouteInfo>,
}

fn leak(kind: LeakKind, detail: impl Into<String>) -> LeakFinding {
    LeakFinding {
        kind,
        detail: detail.into(),
    }
}

fn of_group<'a>(
    snap: &'a WfpSnapshot,
    g: Group,
) -> impl Iterator<Item = (&'a ObservedFilter, Layer)> + 'a {
    snap.filters.iter().filter_map(move |f| {
        let (fg, fl) = parse_filter_name(&f.name)?;
        // The name says the group; the structural check below judges the real conditions/action.
        (fg == g).then_some((f, f.layer.unwrap_or(fl)))
    })
}

/// A block-all filter of a layer: action Block, no conditions, enabled.
fn has_block_all(snap: &WfpSnapshot, l: Layer) -> bool {
    snap.filters.iter().any(|f| {
        f.layer == Some(l) && f.action == Some(Action::Block) && f.conds.is_empty() && !f.disabled
    })
}

fn has_udp_block(snap: &WfpSnapshot, l: Layer) -> bool {
    snap.filters.iter().any(|f| {
        f.layer == Some(l)
            && f.action == Some(Action::Block)
            && !f.disabled
            && f.conds == [Cond::Protocol(PROTO_UDP)]
    })
}

fn has_dns_block(snap: &WfpSnapshot, l: Layer, port: u16) -> bool {
    snap.filters.iter().any(|f| {
        f.layer == Some(l)
            && f.action == Some(Action::Block)
            && !f.disabled
            && f.conds == [Cond::RemotePort(port)]
    })
}

fn tun_adapter<'a>(o: &'a Observed, tun_name: Option<&str>) -> Option<&'a AdapterInfo> {
    let n = tun_name?;
    o.adapters.iter().find(|a| a.name.eq_ignore_ascii_case(n))
}

/// Does a permit filter look like something we would have generated? Anything else is a finding.
fn unexpected_permit(f: &ObservedFilter, g: Group) -> Option<String> {
    use Cond::*;
    let ok = match g {
        Group::Loopback => {
            f.conds.len() == 1
                && match &f.conds[0] {
                    Loopback => true,
                    RemoteAddr(c) => {
                        let lo4: Cidr = "127.0.0.0/8".parse().expect("static");
                        let lo6: Cidr = "::1/128".parse().expect("static");
                        *c == lo4 || *c == lo6
                    }
                    _ => false,
                }
        }
        Group::Link => {
            f.conds.iter().all(|c| {
                matches!(
                    c,
                    Protocol(PROTO_UDP)
                        | LocalPort(68)
                        | RemotePort(67)
                        | LocalPort(546)
                        | RemotePort(547)
                        | Protocol(58)
                        | IcmpTypeRange(133, 137)
                ) || matches!(c, RemoteAddr(a)
                    if a.to_string() == "255.255.255.255/32" || a.to_string() == "ff02::1:2/128")
            }) && !f.conds.is_empty()
        }
        Group::Own => {
            matches!(f.conds.as_slice(), [App(_)])
                // `engine_egress = relays_only`: the app AND one relay endpoint
                || (f.conds.len() == 4
                    && f.conds.iter().any(|c| matches!(c, App(_)))
                    && f.conds.contains(&Protocol(PROTO_TCP))
                    && f.conds.iter().any(|c| matches!(c, RemotePort(p) if *p != 0))
                    && f.conds.iter().any(|c| {
                        matches!(c, RemoteAddr(a) if a.prefix() == if a.is_v4() { 32 } else { 128 })
                    }))
        }
        Group::Relay => f.conds.len() == 3
            && f.conds.contains(&Protocol(PROTO_TCP))
            && f.conds
                .iter()
                .any(|c| matches!(c, RemotePort(p) if *p != 0))
            && f.conds.iter().any(
                |c| matches!(c, RemoteAddr(a) if a.prefix() == if a.is_v4() { 32 } else { 128 }),
            ),
        Group::Tun => matches!(f.conds.as_slice(), [Interface(IfRef::Luid(_))]),
        Group::Lan => match f.conds.as_slice() {
            [RemoteAddr(r)] => permitted_lan_supersets().iter().any(|s| r.is_subnet_of(s)),
            _ => false,
        },
        // Block groups are never permits.
        Group::DnsBlock | Group::UdpBlock | Group::BlockAll => false,
    };
    if ok {
        None
    } else {
        Some(format!(
            "permit filter {} has conditions outside the generated shape: {}",
            f.name,
            f.conds
                .iter()
                .map(Cond::render)
                .collect::<Vec<_>>()
                .join(" ")
        ))
    }
}

/// The measured [`ProtectionReport`]. `session` is the saved session (None when no tunnel was prepared).
pub fn measure(o: &Observed, session: Option<&Session>) -> ProtectionReport {
    let snap = &o.wfp;
    let rules_present = snap.provider && snap.sublayer && !snap.filters.is_empty();
    let mut leaks = vec![];

    // ---- structure of the rule set ------------------------------------------------------------------
    let default_deny = rules_present && Layer::ALL.into_iter().all(|l| has_block_all(snap, l));
    let udp_blocked = rules_present && Layer::ALL.into_iter().all(|l| has_udp_block(snap, l));
    let dns_blocked = rules_present
        && [Layer::ConnectV4, Layer::ConnectV6]
            .into_iter()
            .all(|l| has_dns_block(snap, l, 53) && has_dns_block(snap, l, 853));
    let all_enabled = snap.filters.iter().all(|f| !f.disabled);
    let all_persistent = snap.provider_persistent
        && snap.sublayer_persistent
        && snap.filters.iter().all(|f| f.persistent);
    let rules_active = rules_present && all_enabled && default_deny;

    if rules_present {
        if !dns_blocked {
            leaks.push(leak(LeakKind::Dns, "DNS (53/853) block filters missing"));
        }
        if !all_persistent {
            leaks.push(leak(
                LeakKind::RuleMissing,
                "some provider objects are not persistent: the kill switch would not survive a reboot",
            ));
        }
        if !all_enabled {
            leaks.push(leak(LeakKind::RuleMissing, "a filter is disabled"));
        }
        if !default_deny {
            leaks.push(leak(
                LeakKind::DirectTcp,
                "block-all filter missing on a layer",
            ));
        }
        if !udp_blocked {
            leaks.push(leak(LeakKind::Udp, "UDP block filter missing on a layer"));
        }
    }
    for f in &snap.filters {
        match parse_filter_name(&f.name) {
            None => leaks.push(leak(
                LeakKind::Other,
                format!("filter {:?} of our provider has an unknown name", f.name),
            )),
            Some((g, _)) if f.action == Some(Action::Permit) => {
                if let Some(d) = unexpected_permit(f, g) {
                    leaks.push(leak(LeakKind::Other, d));
                }
            }
            _ => {}
        }
    }

    // ---- IPv6 -------------------------------------------------------------------------------------------
    let route_v6 = snap.meta.as_ref().map(|m| m.ipv6_route).unwrap_or(false);
    let v6_block_all = [Layer::ConnectV6, Layer::RecvAcceptV6]
        .into_iter()
        .all(|l| has_block_all(snap, l));
    let v6_wide_permit = [Group::Tun, Group::Lan]
        .into_iter()
        .any(|g| of_group(snap, g).any(|(f, l)| l.is_v6() && f.action == Some(Action::Permit)));
    let ipv6_blocked = rules_present && v6_block_all && !v6_wide_permit && !route_v6;
    if rules_present && !route_v6 && v6_wide_permit {
        leaks.push(leak(
            LeakKind::Ipv6,
            "IPv6 is supposed to be blocked but a v6 TUN/LAN permit exists",
        ));
    }

    // ---- tunnel, posture -----------------------------------------------------------------------------
    let tun_name = snap
        .meta
        .as_ref()
        .map(|m| m.tun.as_str())
        .or(session.map(|s| s.tun_name.as_str()));
    let tun = tun_adapter(o, tun_name);
    let tun_permits: Vec<_> = of_group(snap, Group::Tun)
        .filter(|(f, l)| !l.is_v6() && f.action == Some(Action::Permit))
        .collect();
    let permit_matches_adapter = match tun {
        Some(a) => tun_permits
            .iter()
            .any(|(f, _)| f.conds == [Cond::Interface(IfRef::Luid(a.luid))] && !f.disabled),
        None => false,
    };
    if !tun_permits.is_empty() && !permit_matches_adapter {
        leaks.push(leak(
            LeakKind::Other,
            "TUN permit filter does not match the current adapter LUID (stale permit)",
        ));
    }
    let posture = if !rules_present {
        Posture::Disarmed
    } else if permit_matches_adapter {
        Posture::Armed
    } else {
        Posture::Blocking
    };

    let (tun_up, routes_ok, dns_ok) = match session {
        Some(s) => {
            let planned: Vec<Cidr> = s.addresses.iter().filter_map(|a| a.parse().ok()).collect();
            let tun_up = tun
                .map(|a| a.up && planned.iter().all(|p| a.addrs.contains(p)))
                .unwrap_or(false);
            let (routes_ok, mut rl) = check_routes(o, s, tun);
            leaks.append(&mut rl);
            let (dns_ok, mut dl) = check_dns(o, s, tun);
            leaks.append(&mut dl);
            (tun_up, routes_ok, dns_ok)
        }
        None => (tun.map(|a| a.up).unwrap_or(false), false, false),
    };

    let relay_rules = of_group(snap, Group::Relay)
        .filter(|(f, l)| l.is_connect() && f.action == Some(Action::Permit))
        .count() as u32;

    ProtectionReport {
        measured: true,
        posture,
        rules_present,
        rules_active,
        default_deny,
        tun_up,
        routes_ok,
        dns_ok,
        ipv6_blocked,
        udp_blocked,
        relay_rules,
        // WFP exposes no per-filter packet counter through the filter API (net events would be needed).
        blocked_udp_packets: None,
        leaks,
    }
}

fn check_routes(o: &Observed, s: &Session, tun: Option<&AdapterInfo>) -> (bool, Vec<LeakFinding>) {
    let mut leaks = vec![];
    let tun_luid = tun.map(|a| a.luid);
    let mut want: Vec<Cidr> = vec![];
    if s.default_routes {
        want.push("0.0.0.0/1".parse().expect("static"));
        want.push("128.0.0.0/1".parse().expect("static"));
        if s.ipv6_route {
            want.push("::/1".parse().expect("static"));
            want.push("8000::/1".parse().expect("static"));
        }
    }
    let halves_ok = want.iter().all(|w| {
        o.routes
            .iter()
            .any(|r| r.dest == *w && Some(r.if_luid) == tun_luid && r.next_hop.is_none())
    });
    let exceptions_ok = s.exceptions.iter().all(|e| {
        o.routes.iter().any(|r| {
            r.dest.to_string() == e.dest
                && r.if_luid == e.if_luid
                && r.next_hop.map(|h| h.to_string()) == Some(e.next_hop.clone())
        })
    });
    // Another VPN (or anything) with its own /1 halves on a different interface competes with ours.
    for r in &o.routes {
        if r.dest.prefix() == 1 && Some(r.if_luid) != tun_luid && r.metric <= 1 {
            leaks.push(leak(
                LeakKind::RouteBypass,
                format!(
                    "route {} on interface {} bypasses the TUN",
                    r.dest, r.if_index
                ),
            ));
        }
    }
    (
        s.default_routes && halves_ok && exceptions_ok && tun.is_some(),
        leaks,
    )
}

fn check_dns(o: &Observed, s: &Session, tun: Option<&AdapterInfo>) -> (bool, Vec<LeakFinding>) {
    let mut leaks = vec![];
    let Some(server) = s.dns_server else {
        return (false, leaks);
    };
    let want = server.to_string();
    let mut ok = tun.is_some();
    for a in &o.adapters {
        let has_v4 = a.addrs.iter().any(|c| c.is_v4());
        if !a.up || !has_v4 {
            continue;
        }
        if a.dns_v4.trim() != want {
            ok = false;
            leaks.push(leak(
                LeakKind::Dns,
                format!(
                    "adapter {} resolves via {:?}, not {}",
                    a.name, a.dns_v4, want
                ),
            ));
        }
    }
    (ok, leaks)
}

pub fn net_status(o: &Observed, session: Option<&Session>, backend: &str) -> NetStatus {
    let r = measure(o, session);
    let tun_name = o
        .wfp
        .meta
        .as_ref()
        .map(|m| m.tun.clone())
        .or_else(|| session.map(|s| s.tun_name.clone()));
    let tun = tun_name.as_deref().and_then(|n| tun_adapter(o, Some(n)));
    let tun_up = tun.map(|a| a.up).unwrap_or(false);
    let routes_installed = tun
        .map(|a| {
            o.routes
                .iter()
                .any(|r| r.if_luid == a.luid && r.dest.prefix() == 1)
        })
        .unwrap_or(false)
        || session
            .map(|s| {
                s.exceptions.iter().any(|e| {
                    o.routes
                        .iter()
                        .any(|r| r.dest.to_string() == e.dest && r.if_luid == e.if_luid)
                })
            })
            .unwrap_or(false);
    let dns_installed = session
        .and_then(|s| s.dns_server)
        .map(|srv| {
            let w = srv.to_string();
            o.adapters.iter().any(|a| a.dns_v4.trim() == w)
        })
        .unwrap_or(false);
    NetStatus {
        backend: backend.into(),
        dry_run: false,
        measured: true,
        posture: r.posture,
        tun_up,
        tun_name: tun.map(|a| a.name.clone()),
        routes_installed,
        dns_installed,
        relay_rules: r.relay_rules,
    }
}
