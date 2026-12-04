//! Parsers for the OUTPUT of read-only macOS tools. They are pure functions over `&str`, tested on
//! fixtures (`tests` below). Formats of `netstat`, `ifconfig`, `scutil --dns`, `networksetup` and
//! `route -n get` were captured from a real macOS 15 machine (private values replaced); the formats of
//! `pfctl -si/-sr/-E` come from the pfctl(8)/pf.conf(5) man pages and are NOT yet observed on a real
//! enabled pf (see docs/system-mode-macos.md). Parsers never panic on arbitrary input.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

// ---------------------------------------------------------------------------------------------
// pfctl
// ---------------------------------------------------------------------------------------------

/// `pfctl -si`: `Status: Enabled for 0 days 00:01:33  Debug: Urgent` / `Status: Disabled`.
pub fn parse_pf_enabled(si: &str) -> Option<bool> {
    for l in si.lines() {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix("Status:") {
            let r = rest.trim_start();
            if r.starts_with("Enabled") {
                return Some(true);
            }
            if r.starts_with("Disabled") {
                return Some(false);
            }
        }
    }
    None
}

/// Does the MAIN ruleset (`pfctl -sr`) evaluate our anchor? (`anchor "com.cirquora" all`)
pub fn main_references_anchor(sr: &str, anchor: &str) -> bool {
    let needle = format!("anchor \"{anchor}\"");
    sr.lines().any(|l| {
        let t = l.trim_start();
        let t = strip_rule_number(t);
        t.starts_with(&needle)
    })
}

/// `pfctl -E` prints a token (`Token : 12345`); looked up in stdout and stderr.
pub fn parse_pf_token(out: &str) -> Option<u64> {
    for l in out.lines() {
        let t = l.trim();
        let lower = t.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("token") {
            let digits: String = rest
                .trim_start_matches([' ', ':', '\t'])
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(v) = digits.parse() {
                return Some(v);
            }
        }
    }
    None
}

/// One printed rule of `pfctl -a <anchor> -sr -vv` (counters from the `[ Evaluations: ... ]` line).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PfRule {
    pub raw: String,
    /// `pass` / `block` / `anchor` / other.
    pub action: String,
    pub out: bool,
    pub quick: bool,
    pub label: Option<String>,
    pub iface: Option<String>,
    pub proto: Option<String>,
    pub inet6: bool,
    pub inet4: bool,
    pub to_addr: Option<String>,
    pub to_port: Option<u16>,
    pub user: Option<u32>,
    pub group: Option<u32>,
    /// True when the rule has no address/port/proto restriction at all (`... all`).
    pub matches_all: bool,
    pub packets: Option<u64>,
}

fn strip_rule_number(t: &str) -> &str {
    if let Some(rest) = t.strip_prefix('@') {
        if let Some(i) = rest.find(' ') {
            if rest[..i].bytes().all(|b| b.is_ascii_digit()) {
                return rest[i..].trim_start();
            }
        }
    }
    t
}

fn after<'a>(toks: &[&'a str], key: &str, from: usize) -> Option<(usize, &'a str)> {
    let i = toks.iter().skip(from).position(|t| *t == key)? + from;
    let mut j = i + 1;
    if toks.get(j) == Some(&"=") {
        j += 1;
    }
    toks.get(j).map(|v| (j, *v))
}

fn parse_rule_line(line: &str) -> PfRule {
    let t = strip_rule_number(line.trim());
    let toks: Vec<&str> = t.split_whitespace().collect();
    let mut r = PfRule {
        raw: t.to_string(),
        action: toks.first().map(|s| s.to_string()).unwrap_or_default(),
        ..Default::default()
    };
    r.out = toks.contains(&"out");
    r.quick = toks.contains(&"quick");
    r.inet6 = toks.contains(&"inet6");
    r.inet4 = toks.contains(&"inet");
    r.matches_all = toks.last() == Some(&"all")
        || (toks.contains(&"all") && !toks.contains(&"from") && !toks.contains(&"to"));
    if let Some(i) = t.find("label \"") {
        let rest = &t[i + 7..];
        if let Some(e) = rest.find('"') {
            r.label = Some(rest[..e].to_string());
        }
    }
    r.iface = after(&toks, "on", 0).map(|(_, v)| v.to_string());
    r.proto = after(&toks, "proto", 0).map(|(_, v)| v.to_string());
    r.user = after(&toks, "user", 0).and_then(|(_, v)| v.parse().ok());
    r.group = after(&toks, "group", 0).and_then(|(_, v)| v.parse().ok());
    if let Some(ti) = toks.iter().position(|t| *t == "to") {
        r.to_addr = toks.get(ti + 1).map(|s| s.to_string());
        r.to_port = after(&toks, "port", ti).and_then(|(_, v)| v.parse().ok());
    }
    r
}

/// Parse the (verbose) rule dump of an anchor. Statistics lines are attached to the rule above.
pub fn parse_anchor_rules(sr: &str) -> Vec<PfRule> {
    let mut rules: Vec<PfRule> = vec![];
    for line in sr.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let t = line.trim_start();
        if t.starts_with('[') {
            if let (Some(i), Some(last)) = (t.find("Packets:"), rules.last_mut()) {
                let n: String = t[i + 8..]
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if last.packets.is_none() {
                    last.packets = n.parse().ok();
                }
            }
            continue;
        }
        let first = strip_rule_number(t).split_whitespace().next().unwrap_or("");
        if matches!(
            first,
            "pass" | "block" | "match" | "anchor" | "scrub" | "nat" | "rdr"
        ) {
            rules.push(parse_rule_line(line));
        }
    }
    rules
}

// ---------------------------------------------------------------------------------------------
// netstat / route
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRoute {
    pub dest: IpAddr,
    pub prefix: u8,
    pub gateway: String,
    pub flags: String,
    pub netif: String,
}

/// Destination as printed by `netstat -rn`: `default`, `0/1`, `128.0/1`, `10.37.129/24`, `127`,
/// `192.168.0.1`, `2000::/3`, `fe80::%lo0/64`.
pub fn norm_dest(d: &str) -> Option<(IpAddr, u8)> {
    if d == "default" {
        return Some((IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0));
    }
    let (addr, pfx) = match d.split_once('/') {
        Some((a, p)) => (a, Some(p.parse::<u8>().ok()?)),
        None => (d, None),
    };
    if addr.contains(':') {
        let a = addr.split('%').next()?;
        let ip: Ipv6Addr = a.parse().ok()?;
        let p = pfx.unwrap_or(128);
        return (p <= 128).then_some((IpAddr::V6(ip), p));
    }
    let octs: Vec<u8> = addr
        .split('.')
        .map(|o| o.parse::<u8>())
        .collect::<Result<_, _>>()
        .ok()?;
    if octs.is_empty() || octs.len() > 4 {
        return None;
    }
    let implicit = (octs.len() * 8) as u8;
    let mut full = [0u8; 4];
    full[..octs.len()].copy_from_slice(&octs);
    let p = pfx.unwrap_or(implicit);
    (p <= 32).then_some((IpAddr::V4(Ipv4Addr::from(full)), p))
}

pub fn parse_netstat(out: &str) -> Vec<NetRoute> {
    let mut v = vec![];
    for l in out.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        if t.len() < 4 || matches!(t[0], "Destination" | "Routing" | "Internet:" | "Internet6:") {
            continue;
        }
        let Some((dest, prefix)) = norm_dest(t[0]) else {
            continue;
        };
        v.push(NetRoute {
            dest,
            prefix,
            gateway: t[1].to_string(),
            flags: t[2].to_string(),
            netif: t[3].to_string(),
        });
    }
    v
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteGet {
    pub gateway: Option<String>,
    pub interface: Option<String>,
}

/// `route -n get default` (gateway line is absent for on-link routes).
pub fn parse_route_get(out: &str) -> RouteGet {
    let mut r = RouteGet::default();
    for l in out.lines() {
        if let Some((k, v)) = l.split_once(':') {
            let v = v.trim();
            match k.trim() {
                "gateway" if !v.is_empty() => r.gateway = Some(v.to_string()),
                "interface" if !v.is_empty() => r.interface = Some(v.to_string()),
                _ => {}
            }
        }
    }
    r
}

// ---------------------------------------------------------------------------------------------
// ifconfig
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IfInfo {
    pub name: String,
    pub up: bool,
    pub running: bool,
    pub mtu: Option<u32>,
    /// (address, peer, prefix)
    pub inet: Vec<(Ipv4Addr, Option<Ipv4Addr>, u8)>,
    pub inet6: Vec<(Ipv6Addr, u8)>,
}

fn mask_prefix(m: &str) -> Option<u8> {
    let v = u32::from_str_radix(m.strip_prefix("0x")?, 16).ok()?;
    (v.leading_ones() + v.trailing_zeros() == 32).then_some(v.leading_ones() as u8)
}

/// `ifconfig <name>` (first interface block). `None` when the text has no interface header.
pub fn parse_ifconfig(out: &str) -> Option<IfInfo> {
    let mut info: Option<IfInfo> = None;
    for l in out.lines() {
        if !l.starts_with(char::is_whitespace) && l.contains(": flags=") {
            if info.is_some() {
                break;
            }
            let (name, rest) = l.split_once(": flags=")?;
            let mut i = IfInfo {
                name: name.to_string(),
                ..Default::default()
            };
            if let (Some(a), Some(b)) = (rest.find('<'), rest.find('>')) {
                let fl: Vec<&str> = rest[a + 1..b].split(',').collect();
                i.up = fl.contains(&"UP");
                i.running = fl.contains(&"RUNNING");
            }
            if let Some(m) = rest.split(" mtu ").nth(1) {
                i.mtu = m.split_whitespace().next().and_then(|v| v.parse().ok());
            }
            info = Some(i);
            continue;
        }
        let Some(i) = info.as_mut() else { continue };
        let t: Vec<&str> = l.split_whitespace().collect();
        match t.first().copied() {
            Some("inet") if t.len() >= 2 => {
                let Ok(a) = t[1].parse::<Ipv4Addr>() else {
                    continue;
                };
                let mut peer = None;
                let mut prefix = 32;
                let mut k = 2;
                while k < t.len() {
                    match t[k] {
                        "-->" => {
                            peer = t.get(k + 1).and_then(|p| p.parse().ok());
                            k += 1;
                        }
                        "netmask" => {
                            if let Some(p) = t.get(k + 1).and_then(|m| mask_prefix(m)) {
                                prefix = p;
                            }
                            k += 1;
                        }
                        _ => {}
                    }
                    k += 1;
                }
                i.inet.push((a, peer, prefix));
            }
            Some("inet6") if t.len() >= 2 => {
                let a = t[1].split('%').next().unwrap_or("");
                if let Ok(a) = a.parse::<Ipv6Addr>() {
                    let p = t
                        .iter()
                        .position(|x| *x == "prefixlen")
                        .and_then(|k| t.get(k + 1))
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(128);
                    i.inet6.push((a, p));
                }
            }
            _ => {}
        }
    }
    info
}

/// `ifconfig -l`: space separated names.
pub fn parse_ifconfig_list(out: &str) -> Vec<String> {
    out.split_whitespace().map(str::to_string).collect()
}

// ---------------------------------------------------------------------------------------------
// scutil --dns
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolver {
    pub nameservers: Vec<IpAddr>,
    pub if_name: Option<String>,
    pub mdns: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DnsConfig {
    /// First section (system resolution order).
    pub primary: Vec<Resolver>,
    /// "for scoped queries" section (interface-bound lookups).
    pub scoped: Vec<Resolver>,
}

pub fn parse_scutil_dns(out: &str) -> DnsConfig {
    let mut cfg = DnsConfig::default();
    let mut scoped = false;
    let mut cur: Option<Resolver> = None;
    let flush = |cur: &mut Option<Resolver>, cfg: &mut DnsConfig, scoped: bool| {
        if let Some(r) = cur.take() {
            if scoped {
                cfg.scoped.push(r)
            } else {
                cfg.primary.push(r)
            }
        }
    };
    for l in out.lines() {
        let t = l.trim();
        if t.starts_with("DNS configuration") {
            flush(&mut cur, &mut cfg, scoped);
            scoped = t.contains("scoped");
        } else if t.starts_with("resolver #") {
            flush(&mut cur, &mut cfg, scoped);
            cur = Some(Resolver::default());
        } else if let (Some(r), Some((k, v))) = (cur.as_mut(), t.split_once(':')) {
            let (k, v) = (k.trim(), v.trim());
            if k.starts_with("nameserver[") {
                if let Ok(ip) = v.parse::<IpAddr>() {
                    r.nameservers.push(ip);
                }
            } else if k == "if_index" {
                // `14 (en0)`
                if let (Some(a), Some(b)) = (v.find('('), v.find(')')) {
                    r.if_name = Some(v[a + 1..b].to_string());
                }
            } else if k == "options" && v.contains("mdns") {
                r.mdns = true;
            }
        }
    }
    flush(&mut cur, &mut cfg, scoped);
    cfg
}

// ---------------------------------------------------------------------------------------------
// networksetup
// ---------------------------------------------------------------------------------------------

/// `networksetup -listallnetworkservices`: (enabled, disabled). The first line is an explanation; a
/// leading `*` marks a disabled service.
pub fn parse_network_services(out: &str) -> (Vec<String>, Vec<String>) {
    let (mut on, mut off) = (vec![], vec![]);
    for (i, l) in out.lines().enumerate() {
        let l = l.trim_end();
        if l.is_empty() || (i == 0 && l.starts_with("An asterisk")) {
            continue;
        }
        if let Some(d) = l.strip_prefix('*') {
            off.push(d.trim().to_string());
        } else {
            on.push(l.to_string());
        }
    }
    (on, off)
}

/// `networksetup -getdnsservers <svc>`: addresses, or empty for "There aren't any DNS Servers set on X."
pub fn parse_get_dns_servers(out: &str) -> Vec<String> {
    out.lines()
        .map(str::trim)
        .filter(|l| l.parse::<IpAddr>().is_ok())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const NETSTAT: &str = include_str!("fixtures/netstat_rn_inet.txt");
    pub const NETSTAT_TUN: &str = include_str!("fixtures/netstat_rn_inet_tunnel.txt");
    pub const SCUTIL: &str = include_str!("fixtures/scutil_dns.txt");
    pub const SCUTIL_TUN: &str = include_str!("fixtures/scutil_dns_tunnel.txt");
    pub const IFCONFIG_TUN: &str = include_str!("fixtures/ifconfig_utun9.txt");
    pub const SERVICES: &str = include_str!("fixtures/networksetup_services.txt");

    #[test]
    fn dest_normalisation() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(norm_dest("default"), Some((ip("0.0.0.0"), 0)));
        assert_eq!(norm_dest("0/1"), Some((ip("0.0.0.0"), 1)));
        assert_eq!(norm_dest("128.0/1"), Some((ip("128.0.0.0"), 1)));
        assert_eq!(norm_dest("10.37.129/24"), Some((ip("10.37.129.0"), 24)));
        assert_eq!(norm_dest("127"), Some((ip("127.0.0.0"), 8)));
        assert_eq!(norm_dest("169.254"), Some((ip("169.254.0.0"), 16)));
        assert_eq!(norm_dest("192.0.2.7"), Some((ip("192.0.2.7"), 32)));
        assert_eq!(norm_dest("fe80::%lo0/64"), Some((ip("fe80::"), 64)));
        assert_eq!(norm_dest("2000::/3"), Some((ip("2000::"), 3)));
        assert_eq!(norm_dest("1.2.3.4.5"), None);
        assert_eq!(norm_dest("1.2.3/33"), None);
        assert_eq!(norm_dest("zzz"), None);
    }

    #[test]
    fn netstat_fixture_before_and_during_tunnel() {
        let r = parse_netstat(NETSTAT);
        let def = r.iter().find(|x| x.prefix == 0).unwrap();
        assert_eq!(
            (def.gateway.as_str(), def.netif.as_str()),
            ("192.0.2.1", "en0")
        );
        assert!(r
            .iter()
            .any(|x| x.dest == "192.0.2.0".parse::<IpAddr>().unwrap() && x.prefix == 24));
        assert!(r
            .iter()
            .any(|x| x.dest == "127.0.0.0".parse::<IpAddr>().unwrap() && x.prefix == 8));
        let t = parse_netstat(NETSTAT_TUN);
        let halves: Vec<_> = t
            .iter()
            .filter(|x| x.netif == "utun9" && x.prefix == 1)
            .collect();
        assert_eq!(halves.len(), 2);
        assert!(t
            .iter()
            .any(|x| x.dest == "203.0.113.7".parse::<IpAddr>().unwrap()
                && x.prefix == 32
                && x.netif == "en0"
                && x.gateway == "192.0.2.1"));
    }

    #[test]
    fn route_get() {
        let g = parse_route_get(
            "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.0.2.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING,GLOBAL>\n",
        );
        assert_eq!(g.gateway.as_deref(), Some("192.0.2.1"));
        assert_eq!(g.interface.as_deref(), Some("en0"));
        assert_eq!(parse_route_get("garbage"), RouteGet::default());
    }

    #[test]
    fn ifconfig_tunnel_and_physical() {
        let i = parse_ifconfig(IFCONFIG_TUN).unwrap();
        assert_eq!(i.name, "utun9");
        assert!(i.up && i.running);
        assert_eq!(i.mtu, Some(1380));
        assert_eq!(
            i.inet,
            vec![(
                "10.250.0.1".parse().unwrap(),
                Some("10.250.0.2".parse().unwrap()),
                24
            )]
        );
        assert_eq!(i.inet6.len(), 2);
        assert!(parse_ifconfig("ifconfig: interface utun9 does not exist").is_none());
        assert_eq!(mask_prefix("0xffffff00"), Some(24));
        assert_eq!(mask_prefix("0xff00ff00"), None);
    }

    #[test]
    fn scutil_dns_sections() {
        let c = parse_scutil_dns(SCUTIL);
        assert_eq!(c.primary.len(), 4);
        assert_eq!(
            c.primary[0].nameservers,
            vec!["192.0.2.1".parse::<IpAddr>().unwrap()]
        );
        assert_eq!(c.primary[0].if_name.as_deref(), Some("en0"));
        assert!(c.primary[1].mdns && c.primary[1].nameservers.is_empty());
        assert_eq!(c.scoped.len(), 1);
        let t = parse_scutil_dns(SCUTIL_TUN);
        assert_eq!(
            t.primary[0].nameservers,
            vec!["10.250.0.2".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn services_and_dns_servers() {
        let (on, off) = parse_network_services(SERVICES);
        assert_eq!(on, vec!["USB 10/100 LAN", "Wi-Fi", "Thunderbolt Bridge"]);
        assert_eq!(off, vec!["iPhone USB"]);
        assert!(parse_get_dns_servers("There aren't any DNS Servers set on Wi-Fi.\n").is_empty());
        assert_eq!(
            parse_get_dns_servers("9.9.9.9\n2620:fe::fe\n"),
            vec!["9.9.9.9", "2620:fe::fe"]
        );
    }

    #[test]
    fn pf_si_token_and_main() {
        assert_eq!(
            parse_pf_enabled("Status: Enabled for 0 days 00:01:33           Debug: Urgent\n"),
            Some(true)
        );
        assert_eq!(
            parse_pf_enabled("Status: Disabled                              Debug: Urgent\n"),
            Some(false)
        );
        assert_eq!(parse_pf_enabled("pfctl: /dev/pf: Permission denied"), None);
        assert_eq!(
            parse_pf_token("pf enabled\nToken : 8394873014\n"),
            Some(8394873014)
        );
        assert_eq!(parse_pf_token("nothing"), None);
        let sr = "scrub-anchor \"com.apple/*\" all fragment reassemble\nanchor \"com.cirquora\" all\nanchor \"com.apple/*\" all\n";
        assert!(main_references_anchor(sr, "com.cirquora"));
        assert!(!main_references_anchor(
            "anchor \"com.apple/*\" all\n",
            "com.cirquora"
        ));
    }

    #[test]
    fn anchor_rules_with_counters() {
        let dump = "\
@0 pass out quick on lo0 all no state label \"cirquora:loopback\"
  [ Evaluations: 10  Packets: 5  Bytes: 400  States: 0 ]
  [ Inserted: uid 0 pid 123 State Creations: 0 ]
@1 pass out quick inet proto tcp from any to 203.0.113.7 port = 9001 no state label \"cirquora:relay\"
  [ Evaluations: 3  Packets: 2  Bytes: 120  States: 0 ]
@2 pass out quick proto tcp from any to any user = 501 no state label \"cirquora:engine\"
@3 block drop out quick proto udp all label \"cirquora:udp\"
  [ Evaluations: 7  Packets: 4  Bytes: 900  States: 0 ]
@4 block drop out quick all label \"cirquora:deny:v1:abcd\"
";
        let r = parse_anchor_rules(dump);
        assert_eq!(r.len(), 5);
        assert_eq!(r[0].iface.as_deref(), Some("lo0"));
        assert_eq!(r[0].packets, Some(5));
        assert_eq!(r[1].to_addr.as_deref(), Some("203.0.113.7"));
        assert_eq!(r[1].to_port, Some(9001));
        assert_eq!(r[2].user, Some(501));
        assert_eq!(r[3].proto.as_deref(), Some("udp"));
        assert_eq!(r[3].packets, Some(4));
        assert!(r[4].matches_all && r[4].quick && r[4].out && r[4].action == "block");
        assert_eq!(r[4].label.as_deref(), Some("cirquora:deny:v1:abcd"));
        assert!(parse_anchor_rules("").is_empty());
        assert!(parse_anchor_rules("\u{0}\u{1}garbage [ Packets: x").is_empty());
    }
}
