//! Builders of every command the macOS backend runs (argument arrays, never a shell). Pure functions so the
//! exact command lines are golden-testable. Values come from validated plan fields or from the OS itself
//! (service names are checked by [`safe_service_name`]).

use super::pfrules::ANCHOR;
use super::state::RouteRec;
use crate::exec::Cmd;
use std::net::Ipv4Addr;

pub fn pfctl<I: IntoIterator<Item = S>, S: Into<String>>(args: I) -> Cmd {
    Cmd::new("pfctl", args)
}

/// Parse-only check of the anchor script (`-n`: nothing is loaded).
pub fn anchor_check(script: &str) -> Cmd {
    pfctl(["-a", ANCHOR, "-n", "-f", "-"]).with_stdin(script)
}
/// Atomic replacement of the anchor ruleset.
pub fn anchor_load(script: &str) -> Cmd {
    pfctl(["-a", ANCHOR, "-f", "-"]).with_stdin(script)
}
pub fn main_check(script: &str) -> Cmd {
    pfctl(["-n", "-f", "-"]).with_stdin(script)
}
pub fn main_load(script: &str) -> Cmd {
    pfctl(["-f", "-"]).with_stdin(script)
}
pub fn anchor_flush() -> Cmd {
    pfctl(["-a", ANCHOR, "-F", "rules"]).allow_codes(&[1])
}
pub fn pf_enable() -> Cmd {
    pfctl(["-E"])
}
pub fn pf_release(token: &str) -> Cmd {
    pfctl(["-X", token]).allow_codes(&[1])
}
pub fn pf_flush_states() -> Cmd {
    pfctl(["-F", "states"])
}
pub fn pf_info() -> Cmd {
    pfctl(["-si"])
}
pub fn pf_main_rules() -> Cmd {
    pfctl(["-sr"])
}
pub fn pf_anchor_rules(verbose: bool) -> Cmd {
    if verbose {
        pfctl(["-a", ANCHOR, "-sr", "-vv"])
    } else {
        pfctl(["-a", ANCHOR, "-sr"])
    }
}

pub fn prefix_to_mask(p: u8) -> Ipv4Addr {
    let v: u32 = if p == 0 {
        0
    } else {
        u32::MAX << (32 - p as u32)
    };
    Ipv4Addr::from(v)
}

pub fn ifconfig_show(name: &str) -> Cmd {
    Cmd::new("ifconfig", [name])
}
pub fn ifconfig_set_v4(tun: &str, local: &str, peer: &str, prefix: u8, mtu: u16) -> Cmd {
    Cmd::new(
        "ifconfig",
        [
            tun.to_string(),
            "inet".into(),
            local.into(),
            peer.into(),
            "netmask".into(),
            prefix_to_mask(prefix).to_string(),
            "mtu".into(),
            mtu.to_string(),
            "up".into(),
        ],
    )
}
pub fn ifconfig_set_v6(tun: &str, addr: &str, prefix: u8) -> Cmd {
    Cmd::new(
        "ifconfig",
        [
            tun,
            "inet6",
            addr,
            "prefixlen",
            &prefix.to_string(),
            "alias",
        ],
    )
}
pub fn ifconfig_del_v4(tun: &str, local: &str) -> Cmd {
    Cmd::new("ifconfig", [tun, "inet", local, "delete"]).allow_codes(&[1])
}
pub fn ifconfig_del_v6(tun: &str, addr: &str) -> Cmd {
    Cmd::new("ifconfig", [tun, "inet6", addr, "delete"]).allow_codes(&[1])
}
pub fn ifconfig_down(tun: &str) -> Cmd {
    Cmd::new("ifconfig", [tun, "down"]).allow_codes(&[1])
}

fn route_args(verb: &str, r: &RouteRec) -> Vec<String> {
    let mut a: Vec<String> = vec!["-n".into(), verb.into()];
    if r.family == "inet6" {
        a.push("-inet6".into());
    }
    a.push(if r.kind == "host" { "-host" } else { "-net" }.into());
    a.push(r.dest.clone());
    match (&r.gateway, &r.iface) {
        (Some(g), _) => a.push(g.clone()),
        (None, Some(i)) if verb != "delete" => {
            a.push("-interface".into());
            a.push(i.clone());
        }
        _ => {}
    }
    a
}
pub fn route_add(r: &RouteRec) -> Cmd {
    Cmd::new("route", route_args("add", r))
}
pub fn route_change(r: &RouteRec) -> Cmd {
    Cmd::new("route", route_args("change", r))
}
/// Deleting an absent route is not an error (`not in table`, exit 1).
pub fn route_delete(r: &RouteRec) -> Cmd {
    Cmd::new("route", route_args("delete", r)).allow_codes(&[1])
}
pub fn route_get_default(v6: bool) -> Cmd {
    if v6 {
        Cmd::new("route", ["-n", "get", "-inet6", "default"])
    } else {
        Cmd::new("route", ["-n", "get", "default"])
    }
}
pub fn netstat(family: &str) -> Cmd {
    Cmd::new("netstat", ["-rn", "-f", family])
}

pub fn list_services() -> Cmd {
    Cmd::new("networksetup", ["-listallnetworkservices"])
}
pub fn get_dns(service: &str) -> Cmd {
    Cmd::new("networksetup", ["-getdnsservers", service])
}
/// Empty `servers` -> `Empty` (back to automatic).
pub fn set_dns(service: &str, servers: &[String]) -> Cmd {
    let mut a = vec!["-setdnsservers".to_string(), service.to_string()];
    if servers.is_empty() {
        a.push("Empty".into());
    } else {
        a.extend(servers.iter().cloned());
    }
    Cmd::new("networksetup", a)
}
pub fn scutil_dns() -> Cmd {
    Cmd::new("scutil", ["--dns"])
}
pub fn flush_dns_cache() -> [Cmd; 2] {
    [
        Cmd::new("dscacheutil", ["-flushcache"]),
        Cmd::new("killall", ["-HUP", "mDNSResponder"]).allow_codes(&[1]),
    ]
}

/// A service name safe to pass as an argument: non-empty, no control characters, not an option.
pub fn safe_service_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.starts_with('-') && !s.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(dest: &str, gw: &str) -> RouteRec {
        RouteRec {
            family: "inet".into(),
            kind: "host".into(),
            dest: dest.into(),
            gateway: Some(gw.into()),
            iface: None,
        }
    }

    #[test]
    fn route_lines() {
        assert_eq!(
            route_add(&host("203.0.113.7", "192.0.2.1")).render(),
            "+ route -n add -host 203.0.113.7 192.0.2.1"
        );
        let half = RouteRec {
            family: "inet6".into(),
            kind: "net".into(),
            dest: "::/1".into(),
            gateway: None,
            iface: Some("utun9".into()),
        };
        assert_eq!(
            route_add(&half).render(),
            "+ route -n add -inet6 -net ::/1 -interface utun9"
        );
        assert_eq!(
            route_delete(&half).render(),
            "+ route -n delete -inet6 -net ::/1"
        );
        assert_eq!(route_delete(&half).ok_codes, vec![1]);
    }

    #[test]
    fn ifconfig_and_dns_lines() {
        assert_eq!(
            ifconfig_set_v4("utun9", "10.250.0.1", "10.250.0.2", 24, 1380).render(),
            "+ ifconfig utun9 inet 10.250.0.1 10.250.0.2 netmask 255.255.255.0 mtu 1380 up"
        );
        assert_eq!(
            ifconfig_set_v6("utun9", "fd00:250::1", 64).render(),
            "+ ifconfig utun9 inet6 fd00:250::1 prefixlen 64 alias"
        );
        assert_eq!(
            set_dns("USB 10/100 LAN", &[]).render(),
            "+ networksetup -setdnsservers 'USB 10/100 LAN' Empty"
        );
        assert_eq!(
            set_dns("Wi-Fi", &["10.250.0.2".into()]).render(),
            "+ networksetup -setdnsservers Wi-Fi 10.250.0.2"
        );
        assert_eq!(prefix_to_mask(0).to_string(), "0.0.0.0");
        assert_eq!(prefix_to_mask(23).to_string(), "255.255.254.0");
        assert!(!safe_service_name("-setdnsservers"));
        assert!(!safe_service_name("a\nb"));
        assert!(safe_service_name("Wi-Fi"));
    }

    #[test]
    fn pf_lines() {
        assert_eq!(
            anchor_check("x\n").render(),
            "+ pfctl -a com.cirquora -n -f -\n| x"
        );
        assert_eq!(
            anchor_load("x\n").render(),
            "+ pfctl -a com.cirquora -f -\n| x"
        );
        assert_eq!(
            pf_anchor_rules(true).render(),
            "+ pfctl -a com.cirquora -sr -vv"
        );
    }
}
