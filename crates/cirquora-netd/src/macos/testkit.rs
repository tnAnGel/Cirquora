//! Stateful fake of the macOS tools used by the backend tests. It models just enough of pf, ifconfig, route,
//! netstat, networksetup and scutil to run whole operation sequences (arm -> prepare -> verify -> block ->
//! teardown -> disarm, crash/convergence, restore) and to produce realistic tool OUTPUT for `verify`.
//!
//! The output formats of ifconfig/netstat/route/scutil/networksetup mirror the captured fixtures. The pf
//! output formats (`-si`, `-sr`, `-sr -vv`, `-E` token) mirror the man pages and are an ASSUMPTION about
//! the real tool (see docs/system-mode-macos.md): this fake cannot prove them.

use super::tun::{TunHandle, TunProvider};
use crate::error::Result;
use crate::exec::{Cmd, CmdOutput, CommandRunner, OpCtx};
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Iface {
    pub up: bool,
    pub mtu: u32,
    pub inet: Option<(String, String, u8)>,
    pub inet6: Vec<(String, u8)>,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub dest: String,
    pub gw: String,
    pub flags: String,
    pub netif: String,
}

pub struct Inner {
    pub pf_enabled: bool,
    pub tokens: Vec<u64>,
    pub next_token: u64,
    pub main_text: String,
    pub anchor_text: String,
    pub states_flushed: u32,
    pub ifaces: BTreeMap<String, Iface>,
    pub rows: Vec<Row>,
    pub services: Vec<(String, bool, Vec<String>)>,
    pub udp_packets: u64,
    pub log: Vec<String>,
    /// Fail (exit 1) a command whose rendered text contains this string, once armed.
    pub fail_on: Vec<String>,
    pub unhandled: Vec<String>,
}

pub struct FakeMac {
    pub inner: Mutex<Inner>,
}

pub const GW: &str = "192.0.2.1";

impl FakeMac {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                pf_enabled: false,
                tokens: vec![],
                next_token: 1000,
                main_text: super::pfrules::STOCK_PF_CONF.to_string(),
                anchor_text: String::new(),
                states_flushed: 0,
                ifaces: BTreeMap::new(),
                rows: vec![
                    Row {
                        dest: "default".into(),
                        gw: GW.into(),
                        flags: "UGScg".into(),
                        netif: "en0".into(),
                    },
                    Row {
                        dest: "127".into(),
                        gw: "127.0.0.1".into(),
                        flags: "UCS".into(),
                        netif: "lo0".into(),
                    },
                    Row {
                        dest: "192.0.2.0/24".into(),
                        gw: "link#14".into(),
                        flags: "UCS".into(),
                        netif: "en0".into(),
                    },
                ],
                services: vec![
                    ("Wi-Fi".into(), true, vec![]),
                    ("USB 10/100 LAN".into(), true, vec!["9.9.9.9".into()]),
                    ("iPhone USB".into(), false, vec![]),
                ],
                udp_packets: 0,
                log: vec![],
                fail_on: vec![],
                unhandled: vec![],
            }),
        })
    }
    pub fn ctx(self: &Arc<Self>) -> OpCtx {
        OpCtx::new(false, self.clone())
    }
    pub fn provider(self: &Arc<Self>) -> Arc<dyn TunProvider> {
        Arc::new(FakeProvider(self.clone()))
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        f(&mut self.inner.lock().unwrap())
    }
    pub fn mutations(&self) -> Vec<String> {
        self.with(|i| i.log.clone())
    }
    pub fn clear_log(&self) {
        self.with(|i| i.log.clear());
    }
    pub fn dns_of(&self, svc: &str) -> Vec<String> {
        self.with(|i| {
            i.services
                .iter()
                .find(|s| s.0 == svc)
                .map(|s| s.2.clone())
                .unwrap_or_default()
        })
    }
    pub fn has_row(&self, dest: &str) -> bool {
        self.with(|i| i.rows.iter().any(|r| r.dest == dest))
    }
}

pub struct FakeProvider(Arc<FakeMac>);

impl TunProvider for FakeProvider {
    fn available(&self) -> bool {
        true
    }
    fn create(&self, unit: u32) -> Result<TunHandle> {
        let name = format!("utun{unit}");
        self.0.with(|i| {
            i.ifaces.insert(name.clone(), Iface::default());
            i.log.push(format!("CREATE {name}"));
        });
        Ok(TunHandle {
            name,
            keepalive: Box::new(()),
        })
    }
}

fn out(s: impl Into<String>) -> CmdOutput {
    CmdOutput::ok(s)
}
fn fail(code: i32, e: &str) -> CmdOutput {
    CmdOutput {
        status: code,
        stderr: e.into(),
        ..Default::default()
    }
}

fn fmt_dest(d: &str, prefix: u8, host: bool) -> String {
    if host {
        return d.to_string();
    }
    let mut o: Vec<&str> = d.split('.').collect();
    while o.len() > 1 && o.last() == Some(&"0") {
        o.pop();
    }
    format!("{}/{}", o.join("."), prefix)
}

/// pf prints `port = 443`, `user = 299`; mimic that.
fn pf_print(line: &str) -> String {
    let t: Vec<&str> = line.split_whitespace().collect();
    let mut o: Vec<String> = vec![];
    for (i, w) in t.iter().enumerate() {
        o.push(w.to_string());
        if matches!(*w, "port" | "user" | "group")
            && t.get(i + 1)
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        {
            o.push("=".into());
        }
    }
    o.join(" ")
}

#[async_trait]
impl CommandRunner for FakeMac {
    async fn run(&self, cmd: &Cmd) -> Result<CmdOutput> {
        let mut i = self.inner.lock().unwrap();
        let text = cmd.render();
        let a: Vec<&str> = cmd.args.iter().map(String::as_str).collect();
        let prog = cmd.program.as_str();
        let is_mut = !matches!(
            (prog, a.as_slice()),
            ("pfctl", ["-si"])
                | ("pfctl", ["-sr"])
                | ("pfctl", ["-a", _, "-sr", ..])
                | ("pfctl", ["-n", ..])
                | ("pfctl", ["-a", _, "-n", ..])
                | ("ifconfig", [_])
                | ("netstat", _)
                | ("scutil", _)
                | ("id", _)
                | ("sw_vers", _)
                | ("route", ["-n", "get", ..])
                | ("networksetup", ["-listallnetworkservices"])
                | ("networksetup", ["-getdnsservers", _])
        );
        if i.fail_on.iter().any(|f| text.contains(f.as_str())) {
            return Ok(fail(1, "injected failure"));
        }
        if is_mut {
            i.log.push(text.clone());
        }
        let script = cmd.stdin.clone().unwrap_or_default();
        Ok(match (prog, a.as_slice()) {
            ("id", ["-u"]) => out("0\n"),
            ("sw_vers", _) => out("15.7.7\n"),
            ("pfctl", ["-si"]) => out(if i.pf_enabled {
                "Status: Enabled for 0 days 00:01:33           Debug: Urgent\n"
            } else {
                "Status: Disabled                              Debug: Urgent\n"
            }),
            ("pfctl", ["-sr"]) => {
                let mut s = String::new();
                for l in i.main_text.lines() {
                    if l.starts_with("anchor \"com.cirquora\"") {
                        s.push_str("anchor \"com.cirquora\" all\n");
                    } else if l.starts_with("scrub-anchor") || l.starts_with("anchor \"com.apple") {
                        s.push_str(&format!("{l} all\n"));
                    }
                }
                out(s)
            }
            ("pfctl", ["-a", _, "-sr", rest @ ..]) => {
                let verbose = rest.contains(&"-vv");
                let mut s = String::new();
                let rules: Vec<&str> = i
                    .anchor_text
                    .lines()
                    .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
                    .collect();
                for (n, l) in rules.iter().enumerate() {
                    s.push_str(&format!("@{n} {}\n", pf_print(l)));
                    if verbose {
                        let pk = if l.contains("cirquora:udp") { i.udp_packets } else { 0 };
                        s.push_str(&format!(
                            "  [ Evaluations: 9  Packets: {pk}  Bytes: 0  States: 0     ]\n  [ Inserted: uid 0 pid 1 State Creations: 0   ]\n"
                        ));
                    }
                }
                out(s)
            }
            ("pfctl", ["-a", _, "-n", "-f", "-"]) | ("pfctl", ["-n", "-f", "-"]) => {
                if script.contains("BADRULE") {
                    fail(1, "pfctl: syntax error")
                } else {
                    out("")
                }
            }
            ("pfctl", ["-E"]) => {
                i.pf_enabled = true;
                let t = i.next_token;
                i.next_token += 1;
                i.tokens.push(t);
                CmdOutput { stderr: format!("pf enabled\nToken : {t}\n"), ..Default::default() }
            }
            ("pfctl", ["-X", t]) => {
                if let Ok(t) = t.parse::<u64>() {
                    if i.tokens.contains(&t) {
                        i.tokens.retain(|x| *x != t);
                        if i.tokens.is_empty() {
                            i.pf_enabled = false;
                        }
                        return Ok(out(""));
                    }
                }
                fail(1, "pfctl: Invalid token")
            }
            ("pfctl", ["-a", _, "-f", "-"]) => {
                i.anchor_text = script;
                out("")
            }
            ("pfctl", ["-f", "-"]) => {
                i.main_text = script;
                out("")
            }
            ("pfctl", ["-a", _, "-F", "rules"]) => {
                i.anchor_text.clear();
                out("")
            }
            ("pfctl", ["-F", "states"]) => {
                i.states_flushed += 1;
                out("")
            }
            ("ifconfig", [n]) => match i.ifaces.get(*n) {
                None => fail(1, &format!("ifconfig: interface {n} does not exist")),
                Some(f) => {
                    let mut s = format!(
                        "{n}: flags={}<{}POINTOPOINT,RUNNING,MULTICAST> mtu {}\n",
                        if f.up { 8051 } else { 8010 },
                        if f.up { "UP," } else { "" },
                        if f.mtu == 0 { 1500 } else { f.mtu }
                    );
                    s.push_str("\tinet6 fe80::1c2b:3d4e:5f60:7182%utun9 prefixlen 64 scopeid 0x28 \n");
                    if let Some((a, p, pf)) = &f.inet {
                        let mask = super::cmds::prefix_to_mask(*pf).octets();
                        let m = u32::from_be_bytes(mask);
                        s.push_str(&format!("\tinet {a} --> {p} netmask 0x{m:08x} \n"));
                    }
                    for (a, p) in &f.inet6 {
                        s.push_str(&format!("\tinet6 {a} prefixlen {p} \n"));
                    }
                    out(s)
                }
            },
            ("ifconfig", [n, "inet", la, peer, "netmask", mask, "mtu", mtu, "up"]) => {
                let m: std::net::Ipv4Addr = mask.parse().unwrap();
                let pf = u32::from(m).leading_ones() as u8;
                match i.ifaces.get_mut(*n) {
                    None => fail(1, "ifconfig: interface does not exist"),
                    Some(f) => {
                        f.inet = Some((la.to_string(), peer.to_string(), pf));
                        f.mtu = mtu.parse().unwrap();
                        f.up = true;
                        out("")
                    }
                }
            }
            ("ifconfig", [n, "inet6", addr, "prefixlen", p, "alias"]) => match i.ifaces.get_mut(*n) {
                None => fail(1, "no such interface"),
                Some(f) => {
                    f.inet6.push((addr.to_string(), p.parse().unwrap()));
                    out("")
                }
            },
            ("ifconfig", [n, "inet", _a, "delete"]) => {
                if let Some(f) = i.ifaces.get_mut(*n) {
                    f.inet = None;
                }
                out("")
            }
            ("ifconfig", [n, "inet6", a, "delete"]) => {
                if let Some(f) = i.ifaces.get_mut(*n) {
                    f.inet6.retain(|x| x.0 != *a);
                }
                out("")
            }
            ("ifconfig", [n, "down"]) => {
                if let Some(f) = i.ifaces.get_mut(*n) {
                    f.up = false;
                    // routes through a down interface disappear in this model
                    i.rows.retain(|r| r.netif != *n);
                    return Ok(out(""));
                }
                fail(1, "no such interface")
            }
            ("route", ["-n", "get", ..]) => {
                out(format!("   route to: default\ndestination: default\n       mask: default\n    gateway: {GW}\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING,GLOBAL>\n"))
            }
            ("route", ["-n", verb @ ("add" | "change" | "delete"), rest @ ..]) => {
                let rest: Vec<&str> = rest.iter().copied().filter(|x| *x != "-inet6").collect();
                let host = rest.first() == Some(&"-host");
                let dest = rest.get(1).copied().unwrap_or("");
                let (d, p) = dest.split_once('/').map_or((dest, 32), |(d, p)| (d, p.parse().unwrap_or(32)));
                let key = if d.contains(':') { dest.to_string() } else { fmt_dest(d, p, host) };
                let (gw, netif, flags) = match rest.get(2) {
                    Some(&"-interface") => ("link#40".to_string(), rest.get(3).unwrap().to_string(), "UCS".to_string()),
                    Some(g) => {
                        let netif = if g.starts_with("10.250.") {
                            i.ifaces.keys().find(|k| k.starts_with("utun")).cloned().unwrap_or("utun9".into())
                        } else {
                            "en0".into()
                        };
                        (g.to_string(), netif, if host { "UGHS" } else { "UGSc" }.to_string())
                    }
                    None => (String::new(), String::new(), String::new()),
                };
                let pos = i.rows.iter().position(|r| r.dest == key);
                match (*verb, pos) {
                    ("add", Some(_)) => fail(1, "route: writing to routing socket: File exists"),
                    ("add", None) => {
                        i.rows.push(Row { dest: key, gw, flags, netif });
                        out("add net\n")
                    }
                    ("change", Some(k)) => {
                        i.rows[k] = Row { dest: key, gw, flags, netif };
                        out("change net\n")
                    }
                    ("delete", Some(k)) => {
                        i.rows.remove(k);
                        out("delete net\n")
                    }
                    _ => fail(1, "route: writing to routing socket: not in table"),
                }
            }
            ("netstat", ["-rn", "-f", "inet"]) => {
                let mut s = String::from("Routing tables\n\nInternet:\nDestination        Gateway            Flags               Netif Expire\n");
                for r in &i.rows {
                    s.push_str(&format!("{:<18} {:<18} {:<19} {:>6}\n", r.dest, r.gw, r.flags, r.netif));
                }
                out(s)
            }
            ("netstat", ["-rn", "-f", "inet6"]) => out("Routing tables\n\nInternet6:\nDestination Gateway Flags Netif Expire\n"),
            ("networksetup", ["-listallnetworkservices"]) => {
                let mut s = String::from("An asterisk (*) denotes that a network service is disabled.\n");
                for (n, on, _) in &i.services {
                    s.push_str(&format!("{}{n}\n", if *on { "" } else { "*" }));
                }
                out(s)
            }
            ("networksetup", ["-getdnsservers", svc]) => match i.services.iter().find(|s| s.0 == *svc) {
                Some((_, _, v)) if v.is_empty() => out(format!("There aren't any DNS Servers set on {svc}.\n")),
                Some((_, _, v)) => out(format!("{}\n", v.join("\n"))),
                None => fail(1, "not a service"),
            },
            ("networksetup", ["-setdnsservers", svc, rest @ ..]) => match i.services.iter_mut().find(|s| s.0 == *svc) {
                Some(s) => {
                    s.2 = if rest == ["Empty"] { vec![] } else { rest.iter().map(|x| x.to_string()).collect() };
                    out("")
                }
                None => fail(1, "not a service"),
            },
            ("scutil", ["--dns"]) => {
                let mut ns: Vec<String> = i.services.iter().filter(|s| s.1).flat_map(|s| s.2.clone()).collect();
                ns.dedup();
                if ns.is_empty() {
                    ns.push(GW.into());
                }
                let mut s = String::from("DNS configuration\n\nresolver #1\n");
                for (k, n) in ns.iter().enumerate() {
                    s.push_str(&format!("  nameserver[{k}] : {n}\n"));
                }
                s.push_str("  if_index : 14 (en0)\n  flags    : Request A records\n\nresolver #2\n  domain   : local\n  options  : mdns\n  timeout  : 5\n\n");
                s.push_str(&format!("DNS configuration (for scoped queries)\n\nresolver #1\n  nameserver[0] : {GW}\n  if_index : 14 (en0)\n"));
                out(s)
            }
            ("dscacheutil", _) | ("killall", _) => out(""),
            _ => {
                i.unhandled.push(text);
                fail(127, "fake: unhandled command")
            }
        })
    }
}

// ---- plan builders shared by the tests ------------------------------------------------------------

use crate::cidr::default_lan_ranges;
use crate::proto::{NetPlan, ProcessIdentity, ProtectionPlan, RelayAddr};
use cirquora_core::Ipv6Policy;

pub fn protection_plan() -> ProtectionPlan {
    ProtectionPlan {
        tun_name: "utun9".into(),
        lan_exempt: true,
        lan_ranges: default_lan_ranges(),
        ipv6: Ipv6Policy::Block,
        relay_allowlist: vec![
            RelayAddr::new("203.0.113.7".parse().unwrap(), 9001),
            RelayAddr::new("198.51.100.9".parse().unwrap(), 443),
            RelayAddr::new("2001:db8::7".parse().unwrap(), 9001),
        ],
        identity: ProcessIdentity {
            uid: Some(299),
            ..Default::default()
        },
        permit_tunnel: false,
    }
}

pub fn net_plan() -> NetPlan {
    let p = protection_plan();
    NetPlan {
        tun_name: "utun9".into(),
        tun_addr_v4: "10.250.0.1/24".parse().unwrap(),
        tun_addr_v6: None,
        mtu: 1380,
        default_route_via_tun: true,
        dns_redirect: true,
        dns_server: Some("10.250.0.2".parse().unwrap()),
        ipv6: p.ipv6,
        lan_exempt: true,
        lan_ranges: p.lan_ranges.clone(),
        relay_allowlist: p.relay_allowlist.clone(),
        identity: p.identity.clone(),
        ip_protection: true,
    }
}
