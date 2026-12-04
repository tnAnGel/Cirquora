//! Prints the macOS pf kill-switch anchor exactly as the helper renders it (`macos::pfrules::render_anchor`),
//! for `scripts/macos/live-test.sh`. Pure text generation: touches nothing.
//!
//! Usage: pf_anchor [--engine-uid N] [--engine-gid N] [--lan CIDR]... [--tun NAME] [--ipv6 block|route]
//!                  [--relay IP:PORT]... [--permit-tunnel]
//! `--lan` may be repeated; with no `--lan` the project defaults (RFC1918, link-local, multicast) are used.
//! Extra `--lan` values are added to the defaults (for example the machine's own subnets and the gateway).
use cirquora_core::Ipv6Policy;
use cirquora_netd::cidr::{default_lan_ranges, Cidr};
use cirquora_netd::macos::pfrules::render_anchor;
use cirquora_netd::proto::{ProcessIdentity, ProtectionPlan, RelayAddr};
use std::net::SocketAddr;

fn die(m: &str) -> ! {
    eprintln!("pf_anchor: {m}");
    std::process::exit(2)
}

fn main() {
    let mut identity = ProcessIdentity::default();
    let mut lan = default_lan_ranges();
    let mut tun = "utun9".to_string();
    let mut ipv6 = Ipv6Policy::Block;
    let mut relays: Vec<RelayAddr> = vec![];
    let mut permit_tunnel = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = |n: &str| {
            it.next()
                .unwrap_or_else(|| die(&format!("{n} needs a value")))
        };
        match a.as_str() {
            "--engine-uid" => {
                identity.uid = Some(val(&a).parse().unwrap_or_else(|_| die("bad uid")));
            }
            "--engine-gid" => {
                identity.gid = Some(val(&a).parse().unwrap_or_else(|_| die("bad gid")));
            }
            "--lan" => {
                let c: Cidr = val(&a)
                    .parse()
                    .unwrap_or_else(|e| die(&format!("bad --lan: {e}")));
                if !lan.contains(&c) {
                    lan.push(c);
                }
            }
            "--tun" => tun = val(&a),
            "--ipv6" => {
                ipv6 = match val(&a).as_str() {
                    "block" => Ipv6Policy::Block,
                    "route" => Ipv6Policy::Route,
                    _ => die("--ipv6 block|route"),
                }
            }
            "--relay" => {
                let s: SocketAddr = val(&a)
                    .parse()
                    .unwrap_or_else(|_| die("bad --relay IP:PORT"));
                relays.push(RelayAddr::new(s.ip(), s.port()));
            }
            "--permit-tunnel" => permit_tunnel = true,
            _ => die(&format!("unknown argument {a}")),
        }
    }
    if identity.uid.is_none() && identity.gid.is_none() && relays.is_empty() {
        die("need --engine-uid/--engine-gid or --relay (otherwise nothing could reach Tor)");
    }
    let plan = ProtectionPlan {
        tun_name: tun,
        lan_exempt: true,
        lan_ranges: lan,
        ipv6,
        relay_allowlist: relays,
        identity,
        permit_tunnel,
    };
    print!("{}", render_anchor(&plan));
}
