//! Parsers for what the OS tells us (`nft -j`, `ip -j`, resolver files). Pure functions over text, tested on
//! captured real outputs. Parsing is tolerant to unknown fields and strict about the facts we depend on:
//! anything we cannot interpret is an error (never "assume fine").

use super::ruleset::*;
use crate::error::{NetdError, Result};
use crate::proto::RelayAddr;
use serde_json::Value;
use std::collections::HashMap;

fn perr(what: &str, e: impl std::fmt::Display) -> NetdError {
    NetdError::backend("linux", format!("cannot parse {what}: {e}"))
}

// ------------------------------------------------------------------------------------------------ nft

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NftRule {
    pub chain: String,
    pub comment: Option<String>,
    pub accept: bool,
    pub drop: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NftChain {
    pub name: String,
    /// `filter`/`route`/... for base chains.
    pub ctype: Option<String>,
    pub hook: Option<String>,
    pub policy: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NftView {
    pub present: bool,
    pub chains: Vec<NftChain>,
    pub rules: Vec<NftRule>,
    pub relays: Vec<RelayAddr>,
    pub tun_names: Vec<String>,
    pub fingerprint: Option<String>,
    pub counters: HashMap<String, u64>,
}

impl NftView {
    pub fn base_chain(&self, hook: &str) -> Option<&NftChain> {
        self.chains
            .iter()
            .find(|c| c.hook.as_deref() == Some(hook) && c.ctype.as_deref() == Some("filter"))
    }
    /// A filter base chain on `hook` exists with policy drop.
    pub fn hooked_drop(&self, hook: &str) -> bool {
        self.base_chain(hook)
            .map(|c| c.policy.as_deref() == Some("drop"))
            .unwrap_or(false)
    }
    pub fn has_tag(&self, chain: &str, tag: &str) -> bool {
        self.rules
            .iter()
            .any(|r| r.chain == chain && r.comment.as_deref() == Some(tag))
    }
    pub fn tag_anywhere(&self, tag: &str) -> bool {
        self.rules.iter().any(|r| r.comment.as_deref() == Some(tag))
    }
    /// `(chain, tag) -> count` of every tagged rule read back from the kernel.
    pub fn tag_counts(&self) -> std::collections::BTreeMap<(String, String), usize> {
        let mut m = std::collections::BTreeMap::new();
        for r in &self.rules {
            if let Some(c) = &r.comment {
                *m.entry((r.chain.clone(), c.clone())).or_insert(0) += 1;
            }
        }
        m
    }
    /// TUN permit rule present in the helper chains.
    pub fn tun_permitted(&self) -> bool {
        self.has_tag(CH_PERMIT_OUT, TAG_TUN_PERMIT)
    }
    /// Filter-chain rules that permit something without carrying a Cirquora tag.
    pub fn foreign_accepts(&self) -> Vec<String> {
        let filter_chains: Vec<&str> = self
            .chains
            .iter()
            .filter(|c| c.ctype.as_deref() == Some("filter") || c.hook.is_none())
            .map(|c| c.name.as_str())
            .collect();
        self.rules
            .iter()
            .filter(|r| filter_chains.contains(&r.chain.as_str()))
            .filter(|r| r.accept && !r.comment.as_deref().unwrap_or("").starts_with("cirq:"))
            .map(|r| format!("untagged accept in chain {}", r.chain))
            .collect()
    }
}

fn elem_to_relay(e: &Value) -> Option<RelayAddr> {
    let c = e.get("concat").and_then(|c| c.as_array())?;
    let ip = c.first()?.as_str()?.parse().ok()?;
    let port = u16::try_from(c.get(1)?.as_u64()?).ok()?;
    Some(RelayAddr::new(ip, port))
}

/// Parse the output of `nft -j list table inet cirquora`.
pub fn parse_nft(json: &str) -> Result<NftView> {
    let v: Value = serde_json::from_str(json).map_err(|e| perr("nft json", e))?;
    let items = v
        .get("nftables")
        .and_then(|x| x.as_array())
        .ok_or_else(|| perr("nft json", "missing nftables array"))?;
    let mut view = NftView::default();
    for it in items {
        if it.get("table").is_some() {
            view.present = true;
        } else if let Some(c) = it.get("chain") {
            view.chains.push(NftChain {
                name: c["name"].as_str().unwrap_or("").to_string(),
                ctype: c.get("type").and_then(|x| x.as_str()).map(String::from),
                hook: c.get("hook").and_then(|x| x.as_str()).map(String::from),
                policy: c.get("policy").and_then(|x| x.as_str()).map(String::from),
            });
        } else if let Some(r) = it.get("rule") {
            let exprs = r.get("expr").and_then(|e| e.as_array());
            let has = |k: &str| {
                exprs
                    .map(|a| a.iter().any(|e| e.get(k).is_some()))
                    .unwrap_or(false)
            };
            view.rules.push(NftRule {
                chain: r["chain"].as_str().unwrap_or("").to_string(),
                comment: r.get("comment").and_then(|x| x.as_str()).map(String::from),
                accept: has("accept"),
                drop: has("drop"),
            });
        } else if let Some(s) = it.get("set") {
            let name = s["name"].as_str().unwrap_or("");
            let elems = s.get("elem").and_then(|e| e.as_array());
            if name == SET_RELAYS4 || name == SET_RELAYS6 {
                for e in elems.into_iter().flatten() {
                    view.relays.push(
                        elem_to_relay(e).ok_or_else(|| perr("relay set element", e.to_string()))?,
                    );
                }
            } else if name == SET_TUN {
                for e in elems.into_iter().flatten() {
                    if let Some(n) = e.as_str() {
                        view.tun_names.push(n.to_string());
                    }
                }
            } else if name.starts_with(FP_PREFIX) {
                view.fingerprint = Some(name.to_string());
            }
        } else if let Some(c) = it.get("counter") {
            if let Some(n) = c.get("name").and_then(|x| x.as_str()) {
                view.counters.insert(
                    n.to_string(),
                    c.get("packets").and_then(|p| p.as_u64()).unwrap_or(0),
                );
            }
        }
    }
    view.relays.sort();
    view.relays.dedup();
    Ok(view)
}

// ------------------------------------------------------------------------------------------------ ip

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkView {
    pub exists: bool,
    pub kind: Option<String>,
    pub up: bool,
    pub mtu: Option<u32>,
    /// `addr/prefix` strings, both families.
    pub addrs: Vec<String>,
}

/// `ip -d -j addr show dev X` (empty array / missing device => `exists: false`).
pub fn parse_addr(json: &str) -> Result<LinkView> {
    let v: Value = serde_json::from_str(json).map_err(|e| perr("ip addr json", e))?;
    let arr = v
        .as_array()
        .ok_or_else(|| perr("ip addr json", "not an array"))?;
    let Some(l) = arr.first() else {
        return Ok(LinkView::default());
    };
    let flags: Vec<&str> = l
        .get("flags")
        .and_then(|f| f.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default();
    let addrs = l
        .get("addr_info")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    Some(format!(
                        "{}/{}",
                        i.get("local")?.as_str()?,
                        i.get("prefixlen")?.as_u64()?
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(LinkView {
        exists: true,
        kind: l
            .get("linkinfo")
            .and_then(|i| i.get("info_kind"))
            .and_then(|k| k.as_str())
            .map(String::from),
        up: flags.contains(&"UP"),
        mtu: l.get("mtu").and_then(|m| m.as_u64()).map(|m| m as u32),
        addrs,
    })
}

/// Names of links whose name starts with `cirquora` (stateless discovery for `restore`).
pub fn parse_link_names(json: &str, prefix: &str) -> Result<Vec<(String, Option<String>)>> {
    let v: Value = serde_json::from_str(json).map_err(|e| perr("ip link json", e))?;
    let arr = v
        .as_array()
        .ok_or_else(|| perr("ip link json", "not an array"))?;
    Ok(arr
        .iter()
        .filter_map(|l| {
            let n = l.get("ifname")?.as_str()?;
            let kind = l
                .get("linkinfo")
                .and_then(|i| i.get("info_kind"))
                .and_then(|k| k.as_str())
                .map(String::from);
            n.starts_with(prefix).then(|| (n.to_string(), kind))
        })
        .collect())
}

/// One policy rule in canonical form (the same string is built for the rule we want).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleView {
    pub prio: u32,
    pub canon: String,
}

pub fn canon_rule(
    prio: u32,
    uidrange: Option<&str>,
    fwmark: Option<&str>,
    to: Option<&str>,
    suppress0: bool,
    action: &str,
) -> String {
    format!(
        "{prio}|uid={}|mark={}|to={}|supp0={}|{action}",
        uidrange.unwrap_or("-"),
        fwmark.unwrap_or("-"),
        to.unwrap_or("-"),
        suppress0
    )
}

fn norm_mark(s: &str) -> String {
    let t = s.trim_start_matches("0x");
    u64::from_str_radix(t, 16)
        .map(|n| format!("{n:#x}"))
        .unwrap_or_else(|_| s.to_string())
}

/// Parse `ip -j [-6] rule show`. `desired_mark` helps normalise fwmark text. All rules are returned;
/// callers filter on `prio` bands.
pub fn parse_rules(json: &str) -> Result<Vec<RuleView>> {
    let v: Value = serde_json::from_str(json).map_err(|e| perr("ip rule json", e))?;
    let arr = v
        .as_array()
        .ok_or_else(|| perr("ip rule json", "not an array"))?;
    let mut out = vec![];
    for r in arr {
        let Some(prio) = r.get("priority").and_then(|p| p.as_u64()) else {
            continue;
        };
        let to = match (
            r.get("dst").and_then(|d| d.as_str()),
            r.get("dstlen").and_then(|d| d.as_u64()),
        ) {
            (Some(d), Some(l)) if d != "all" => Some(format!("{d}/{l}")),
            (Some(d), None) if d != "all" => Some(d.to_string()),
            _ => None,
        };
        let supp0 = r.get("suppress_prefixlen").and_then(|s| s.as_u64()) == Some(0);
        let action = r
            .get("table")
            .and_then(|t| t.as_str())
            .map(|t| format!("lookup {t}"))
            .or_else(|| r.get("action").and_then(|a| a.as_str()).map(String::from))
            .unwrap_or_else(|| "?".into());
        let mark = r.get("fwmark").and_then(|m| m.as_str()).map(norm_mark);
        let uidrange = match (
            r.get("uid_start").and_then(|u| u.as_u64()),
            r.get("uid_end").and_then(|u| u.as_u64()),
        ) {
            (Some(a), Some(b)) => Some(format!("{a}-{b}")),
            _ => None,
        };
        out.push(RuleView {
            prio: prio as u32,
            canon: canon_rule(
                prio as u32,
                uidrange.as_deref(),
                mark.as_deref(),
                to.as_deref(),
                supp0,
                &action,
            ),
        });
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteView {
    pub dst: String,
    pub dev: Option<String>,
    pub kind: Option<String>,
    /// `ip -j` `protocol` (`kernel` for connected routes).
    pub proto: Option<String>,
}

pub fn parse_routes(json: &str) -> Result<Vec<RouteView>> {
    let v: Value = serde_json::from_str(json).map_err(|e| perr("ip route json", e))?;
    let arr = v
        .as_array()
        .ok_or_else(|| perr("ip route json", "not an array"))?;
    Ok(arr
        .iter()
        .map(|r| RouteView {
            dst: r
                .get("dst")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string(),
            dev: r.get("dev").and_then(|d| d.as_str()).map(String::from),
            kind: r.get("type").and_then(|d| d.as_str()).map(String::from),
            proto: r.get("protocol").and_then(|d| d.as_str()).map(String::from),
        })
        .collect())
}

/// the LAN exemption restricted to what the machine is DIRECTLY connected to. `routes` are the main-table
/// routes (both families); a connected prefix (`protocol kernel`, not the default route, not on the TUN) that
/// lies inside one of the configured `ranges` becomes the exempt set. Ranges that are link-scoped by
/// definition (multicast, IPv6 link-local) are kept when configured; `169.254.0.0/16`, `10/8`, ULA etc. are
/// exempt ONLY if the machine really has such a connected subnet. Pure.
pub fn onlink_lan(
    ranges: &[crate::cidr::Cidr],
    routes: &[RouteView],
    tun: &str,
) -> Vec<crate::cidr::Cidr> {
    use crate::cidr::Cidr;
    let mut out: Vec<Cidr> = vec![];
    for r in routes {
        if r.proto.as_deref() != Some("kernel") || r.dev.as_deref() == Some(tun) {
            continue;
        }
        if r.kind.as_deref().is_some_and(|k| k != "unicast")
            || r.dst == "default"
            || r.dst.is_empty()
        {
            continue;
        }
        let dst = if r.dst.contains('/') {
            r.dst.clone()
        } else if r.dst.contains(':') {
            format!("{}/128", r.dst)
        } else {
            format!("{}/32", r.dst)
        };
        let Ok(c) = dst.parse::<Cidr>() else { continue };
        let c = c.network();
        if c.prefix() == 0 || !ranges.iter().any(|g| c.is_subnet_of(g)) {
            continue;
        }
        if !out.contains(&c) {
            out.push(c);
        }
    }
    for g in ranges {
        let by_definition = g.to_string() == "224.0.0.0/4"
            || g.to_string() == "ff00::/8"
            || g.to_string() == "fe80::/10";
        if by_definition && !out.contains(g) {
            out.push(*g);
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ resolver

pub const RESOLV_HEADER: &str = "# Managed by cirquora-netd (whole-system mode). Do not edit: the original is restored on disconnect.";

/// Our generated resolv.conf.
pub fn resolv_conf(dns: std::net::IpAddr) -> String {
    format!("{RESOLV_HEADER}\nnameserver {dns}\noptions timeout:2 attempts:2\n")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvView {
    pub managed: bool,
    pub nameservers: Vec<String>,
}

pub fn parse_resolv(text: &str) -> ResolvView {
    ResolvView {
        managed: text.lines().next().map(|l| l.trim()) == Some(RESOLV_HEADER),
        nameservers: text
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                let rest = l.strip_prefix("nameserver")?;
                rest.starts_with(char::is_whitespace)
                    .then(|| rest.trim().to_string())
            })
            .collect(),
    }
}

/// `resolvectl dns <link>` prints `Link 5 (cirquora0): 10.250.0.2`.
pub fn parse_resolvectl_dns(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once(':').map(|(_, r)| r))
        .flat_map(|r| r.split_whitespace().map(String::from).collect::<Vec<_>>())
        .collect()
}

/// `ip -j route get <dst> [uid N]`: the device the kernel would really use (policy rules included).
pub fn parse_route_get(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.as_array()?
        .first()?
        .get("dev")?
        .as_str()
        .map(String::from)
}

/// The uid of the first `uidrange A-B` policy rule of ours (to measure the engine's own routing).
pub fn engine_uid_of(rules: &[RuleView]) -> Option<u32> {
    rules.iter().find_map(|r| {
        let u = r.canon.split('|').find_map(|f| f.strip_prefix("uid="))?;
        u.split('-').next()?.parse().ok()
    })
}
