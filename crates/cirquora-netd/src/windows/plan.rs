//! Pure planning layer of the Windows backend: fixed identifiers, the exact WFP filter plan, the route
//! plan and the DNS plan, all as DATA. No FFI here (compiles and is tested on every host); the FFI layer
//! (`ffi/`) only translates these values into API structures, and `render` turns them into the dry-run text.
//!
//! # Filter model (weights inside the Cirquora sublayer; higher weight wins; first match decides)
//!
//! ```text
//! 15 loopback            permit   connect+recv   v4+v6
//! 14 link necessities    permit   DHCPv4 (UDP 68 -> 255.255.255.255:67), DHCPv6 (UDP 546 -> ff02::1:2:547), ICMPv6 ND 133-137 (ipv6 Route only)
//! 13 relay allowlist     permit   connect        TCP ip:port per relay (evaluated BEFORE the own-app permit)
//! 12 own app             permit   connect        app id of plan.identity.app_path (with `engine_egress = relays_only`: one
//!                                                filter per relay, app AND ip:port, instead of the blanket app permit)
//! 11 tun interface       permit   connect+recv   interface LUID (only while posture Armed)
//! 10 dns block           BLOCK    connect        remote port 53 and 853 (any protocol), to everything not permitted above
//!  9 lan                 permit   connect+recv   per lan range (only when lan_exempt)
//!  8 udp block           BLOCK    connect+recv   protocol UDP
//!  0 block all           BLOCK    connect+recv   v4+v6
//! ```
//!
//! The TUN permit is ABOVE the DNS block so that DNS to the in-tunnel resolver works; the LAN permit is BELOW
//! it so that a router at 192.168.x.1:53 never receives a query (V1). Permits in our sublayer do not override
//! blocks of other sublayers (Windows Firewall, other vendors): that is intended (we only ever add restrictions).

use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use crate::proto::{NetPlan, ProtectionPlan, RelayAddr};
use cirquora_core::Ipv6Policy;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::net::IpAddr;

// ---------------------------------------------------------------------------------------------------------
// Fixed identifiers (stateless naming, BACKENDS.md rule 5). Generated once with uuidgen; NEVER change them:
// an installed older version could no longer find and remove the objects (restore works by these GUIDs).
// ---------------------------------------------------------------------------------------------------------

/// WFP provider key: every object we create names this provider; `restore` deletes by it.
pub const PROVIDER_KEY: u128 = 0x3760630e_14dd_41e3_9b86_4490690da083;
/// WFP sublayer key.
pub const SUBLAYER_KEY: u128 = 0x3a723fd7_e9f8_4da0_b53b_104bbd1e17c6;
/// Wintun adapter GUID requested at creation (fixed so the adapter (and its network profile) is adopted).
pub const ADAPTER_GUID: u128 = 0x0accdabe_ed1f_4952_b6c7_57b9de304ae5;
pub const PROVIDER_NAME: &str = "Cirquora kill switch";
pub const SUBLAYER_NAME: &str = "Cirquora kill switch sublayer";
/// Highest sublayer weight (u16): our blocks are evaluated before everything else.
pub const SUBLAYER_WEIGHT: u16 = 0xFFFF;
/// Wintun "pool"/tunnel type string; also the prefix every filter name carries.
pub const TUNNEL_TYPE: &str = "Cirquora";
pub const FILTER_NAME_PREFIX: &str = "cirquora:";
/// Adapter names we are willing to create/remove must start with this (BACKENDS.md rule 5), case-insensitive.
pub const TUN_NAME_PREFIX: &str = "cirquora";

/// SDDL of the state directory `%ProgramData%\Cirquora\netd` (protected DACL, no inheritance from the parent):
/// SYSTEM and Administrators full control, nobody else (the saved DNS originals and the session file live here).
pub const STATE_DIR_SDDL: &str = "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// Default state directory (same value as `config::default_state_dir()` on Windows; a constant here so that
/// `--dry-run --platform windows` prints Windows paths on any host).
pub const WINDOWS_STATE_DIR: &str = r"C:\ProgramData\Cirquora\netd";

/// Name of the session file and the contract's tun marker inside the state directory.
pub const SESSION_FILE: &str = "windows-session.json";
pub const TUN_MARKER_FILE: &str = "tun.name";

/// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` (upper-case hex, as Windows prints GUIDs).
pub fn guid_string(v: u128) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
        (v >> 96) as u32,
        (v >> 80) as u16,
        (v >> 64) as u16,
        (v >> 48) as u16,
        (v & 0xFFFF_FFFF_FFFF) as u64
    )
}

// ---------------------------------------------------------------------------------------------------------
// Filter data model
// ---------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Layer {
    ConnectV4,
    ConnectV6,
    RecvAcceptV4,
    RecvAcceptV6,
}

impl Layer {
    pub const ALL: [Layer; 4] = [
        Layer::ConnectV4,
        Layer::ConnectV6,
        Layer::RecvAcceptV4,
        Layer::RecvAcceptV6,
    ];
    pub fn is_v6(self) -> bool {
        matches!(self, Layer::ConnectV6 | Layer::RecvAcceptV6)
    }
    pub fn is_connect(self) -> bool {
        matches!(self, Layer::ConnectV4 | Layer::ConnectV6)
    }
    /// Short stable token used in filter names and the dry-run text.
    pub fn token(self) -> &'static str {
        match self {
            Layer::ConnectV4 => "connect4",
            Layer::ConnectV6 => "connect6",
            Layer::RecvAcceptV4 => "recv4",
            Layer::RecvAcceptV6 => "recv6",
        }
    }
    pub fn from_token(t: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.token() == t)
    }
    /// The WFP layer name (documentation / render).
    pub fn wfp_name(self) -> &'static str {
        match self {
            Layer::ConnectV4 => "FWPM_LAYER_ALE_AUTH_CONNECT_V4",
            Layer::ConnectV6 => "FWPM_LAYER_ALE_AUTH_CONNECT_V6",
            Layer::RecvAcceptV4 => "FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4",
            Layer::RecvAcceptV6 => "FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6",
        }
    }
}

/// Filter groups. The group is the second token of the filter name, so a group can be replaced atomically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Group {
    Loopback,
    Link,
    Own,
    Relay,
    Tun,
    DnsBlock,
    Lan,
    UdpBlock,
    BlockAll,
}

impl Group {
    pub fn tag(self) -> &'static str {
        match self {
            Group::Loopback => "loopback",
            Group::Link => "link",
            Group::Own => "own",
            Group::Relay => "relay",
            Group::Tun => "tun",
            Group::DnsBlock => "dnsblock",
            Group::Lan => "lan",
            Group::UdpBlock => "udpblock",
            Group::BlockAll => "blockall",
        }
    }
    pub fn from_tag(t: &str) -> Option<Self> {
        [
            Group::Loopback,
            Group::Link,
            Group::Own,
            Group::Relay,
            Group::Tun,
            Group::DnsBlock,
            Group::Lan,
            Group::UdpBlock,
            Group::BlockAll,
        ]
        .into_iter()
        .find(|g| g.tag() == t)
    }
    pub fn weight(self) -> u8 {
        match self {
            Group::Loopback => 15,
            Group::Link => 14,
            Group::Relay => 13,
            Group::Own => 12,
            Group::Tun => 11,
            Group::DnsBlock => 10,
            Group::Lan => 9,
            Group::UdpBlock => 8,
            Group::BlockAll => 0,
        }
    }
    pub fn action(self) -> Action {
        match self {
            Group::DnsBlock | Group::UdpBlock | Group::BlockAll => Action::Block,
            _ => Action::Permit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Action {
    Permit,
    Block,
}

impl Action {
    pub fn word(self) -> &'static str {
        match self {
            Action::Permit => "permit",
            Action::Block => "block",
        }
    }
}

/// How an interface condition refers to the TUN adapter.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IfRef {
    /// Plan time / dry-run: resolved to a LUID by the backend before the FFI layer sees it.
    Name(String),
    Luid(u64),
}

/// One match condition (all conditions of a filter are ANDed).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cond {
    /// `FWPM_CONDITION_FLAGS` all-set `FWP_CONDITION_FLAG_IS_LOOPBACK`.
    Loopback,
    /// `FWPM_CONDITION_IP_REMOTE_ADDRESS` in a prefix.
    RemoteAddr(Cidr),
    RemotePort(u16),
    /// `FWPM_CONDITION_IP_LOCAL_PORT` (for ICMP this field carries the type).
    LocalPort(u16),
    /// `FWPM_CONDITION_IP_PROTOCOL` (6 TCP, 17 UDP, 58 ICMPv6).
    Protocol(u8),
    /// `FWPM_CONDITION_ALE_APP_ID`. In a spec: the file path (resolved with `FwpmGetAppIdFromFileName0`);
    /// in an observed filter: `appid:<hex of the blob>`.
    App(String),
    /// `FWPM_CONDITION_IP_LOCAL_INTERFACE` (LUID).
    Interface(IfRef),
    /// ICMP type range carried in the local-port field (ND: 133..=137).
    IcmpTypeRange(u8, u8),
    /// An observed condition we do not model (never produced by us; a hint for `verify`).
    Other(String),
}

impl Cond {
    pub fn render(&self) -> String {
        match self {
            Cond::Loopback => "loopback".into(),
            Cond::RemoteAddr(c) => format!("remote={c}"),
            Cond::RemotePort(p) => format!("rport={p}"),
            Cond::LocalPort(p) => format!("lport={p}"),
            Cond::Protocol(6) => "proto=tcp".into(),
            Cond::Protocol(17) => "proto=udp".into(),
            Cond::Protocol(58) => "proto=icmpv6".into(),
            Cond::Protocol(n) => format!("proto={n}"),
            Cond::App(p) => format!("app={p}"),
            Cond::Interface(IfRef::Name(n)) => format!("iface={n}"),
            Cond::Interface(IfRef::Luid(l)) => format!("luid={l:#x}"),
            Cond::IcmpTypeRange(a, b) => format!("icmp-type={a}..{b}"),
            Cond::Other(s) => format!("other={s}"),
        }
    }
}

pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;
pub const PROTO_ICMPV6: u8 = 58;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterSpec {
    pub group: Group,
    pub layer: Layer,
    /// Distinguishes filters of the same group+layer (relay `ip:port`, range, `udp68`, ...). Part of the name.
    pub detail: String,
    pub conds: Vec<Cond>,
}

impl FilterSpec {
    fn new(group: Group, layer: Layer, detail: impl Into<String>, conds: Vec<Cond>) -> Self {
        Self {
            group,
            layer,
            detail: detail.into(),
            conds,
        }
    }
    pub fn action(&self) -> Action {
        self.group.action()
    }
    pub fn weight(&self) -> u8 {
        self.group.weight()
    }
    /// `cirquora:<group>:<layer>:<detail>`: unique within a set, parsed back by [`parse_filter_name`].
    pub fn name(&self) -> String {
        format!(
            "{FILTER_NAME_PREFIX}{}:{}:{}",
            self.group.tag(),
            self.layer.token(),
            self.detail
        )
    }
    /// The canonical one-line rendering (also stored in the filter description for human inspection with
    /// `netsh wfp show filters`; `verify` never trusts it, it reads the real conditions).
    pub fn render(&self) -> String {
        let mut s = format!(
            "{} {} w{} {}",
            self.action().word(),
            self.layer.wfp_name(),
            self.weight(),
            self.name()
        );
        for c in &self.conds {
            s.push(' ');
            s.push_str(&c.render());
        }
        s
    }
}

/// `cirquora:<group>:<layer>:<detail>` -> (group, layer). None when the name is not ours / malformed.
pub fn parse_filter_name(n: &str) -> Option<(Group, Layer)> {
    let rest = n.strip_prefix(FILTER_NAME_PREFIX)?;
    let mut it = rest.splitn(3, ':');
    let g = Group::from_tag(it.next()?)?;
    let l = Layer::from_token(it.next()?)?;
    it.next()?;
    Some((g, l))
}

fn v6_route(p: Ipv6Policy) -> bool {
    p == Ipv6Policy::Route
}

fn both_loopback() -> Vec<FilterSpec> {
    let mut v = vec![];
    for l in Layer::ALL {
        v.push(FilterSpec::new(
            Group::Loopback,
            l,
            "flag",
            vec![Cond::Loopback],
        ));
        let lo: Cidr = if l.is_v6() { "::1/128" } else { "127.0.0.0/8" }
            .parse()
            .expect("static");
        v.push(FilterSpec::new(
            Group::Loopback,
            l,
            "addr",
            vec![Cond::RemoteAddr(lo)],
        ));
    }
    v
}

fn link_filters(ipv6: Ipv6Policy) -> Vec<FilterSpec> {
    let mut v = vec![
        // DHCPv4 client: outbound 68 -> 67, inbound to 68.
        FilterSpec::new(
            Group::Link,
            Layer::ConnectV4,
            "dhcp4",
            vec![
                Cond::Protocol(PROTO_UDP),
                Cond::LocalPort(68),
                Cond::RemotePort(67),
                Cond::RemoteAddr("255.255.255.255/32".parse().expect("static")),
            ],
        ),
        FilterSpec::new(
            Group::Link,
            Layer::RecvAcceptV4,
            "dhcp4",
            vec![Cond::Protocol(PROTO_UDP), Cond::LocalPort(68)],
        ),
        // DHCPv6 client: outbound 546 -> 547, inbound to 546.
        FilterSpec::new(
            Group::Link,
            Layer::ConnectV6,
            "dhcp6",
            vec![
                Cond::Protocol(PROTO_UDP),
                Cond::LocalPort(546),
                Cond::RemotePort(547),
                Cond::RemoteAddr("ff02::1:2/128".parse().expect("static")),
            ],
        ),
        FilterSpec::new(
            Group::Link,
            Layer::RecvAcceptV6,
            "dhcp6",
            vec![Cond::Protocol(PROTO_UDP), Cond::LocalPort(546)],
        ),
    ];
    if v6_route(ipv6) {
        for l in [Layer::ConnectV6, Layer::RecvAcceptV6] {
            v.push(FilterSpec::new(
                Group::Link,
                l,
                "nd",
                vec![Cond::Protocol(PROTO_ICMPV6), Cond::IcmpTypeRange(133, 137)],
            ));
        }
    }
    v
}

/// Helper-config knobs of the filter set (never from the controller's plan).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanOpts {
    /// The engine app may reach ONLY the relay allow-list.
    pub engine_relays_only: bool,
}

fn own_filters(app_path: &str, relays: &[RelayAddr], opts: PlanOpts) -> Vec<FilterSpec> {
    if !opts.engine_relays_only {
        return [Layer::ConnectV4, Layer::ConnectV6]
            .into_iter()
            .map(|l| FilterSpec::new(Group::Own, l, "app", vec![Cond::App(app_path.to_string())]))
            .collect();
    }
    let mut sorted: Vec<RelayAddr> = relays.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted
        .iter()
        .map(|r| {
            let (layer, host) = match r.ip {
                IpAddr::V4(_) => (Layer::ConnectV4, 32),
                IpAddr::V6(_) => (Layer::ConnectV6, 128),
            };
            FilterSpec::new(
                Group::Own,
                layer,
                format!("{}#{}", r.ip, r.port),
                vec![
                    Cond::App(app_path.to_string()),
                    Cond::Protocol(PROTO_TCP),
                    Cond::RemoteAddr(Cidr::new(r.ip, host).expect("host prefix")),
                    Cond::RemotePort(r.port),
                ],
            )
        })
        .collect()
}

/// Relay permits: TCP to ip:port at the connect layer of the address family.
pub fn relay_filters(relays: &[RelayAddr]) -> Vec<FilterSpec> {
    let mut sorted: Vec<RelayAddr> = relays.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted
        .iter()
        .map(|r| {
            let (layer, host) = match r.ip {
                IpAddr::V4(_) => (Layer::ConnectV4, 32),
                IpAddr::V6(_) => (Layer::ConnectV6, 128),
            };
            FilterSpec::new(
                Group::Relay,
                layer,
                format!("{}#{}", r.ip, r.port),
                vec![
                    Cond::Protocol(PROTO_TCP),
                    Cond::RemoteAddr(Cidr::new(r.ip, host).expect("host prefix")),
                    Cond::RemotePort(r.port),
                ],
            )
        })
        .collect()
}

fn lan_filters(ranges: &[Cidr], ipv6: Ipv6Policy) -> Vec<FilterSpec> {
    let mut v = vec![];
    for r in ranges {
        let n = r.network();
        if !n.is_v4() && !v6_route(ipv6) {
            continue; // IPv6 is blocked wholesale: no v6 LAN exemption
        }
        let layers = if n.is_v4() {
            [Layer::ConnectV4, Layer::RecvAcceptV4]
        } else {
            [Layer::ConnectV6, Layer::RecvAcceptV6]
        };
        for l in layers {
            v.push(FilterSpec::new(
                Group::Lan,
                l,
                n.to_string().replace('/', "#"),
                vec![Cond::RemoteAddr(n)],
            ));
        }
    }
    v
}

/// The TUN permit (posture Armed): one filter per layer matching the adapter LUID. The v6 layers get it only
/// when IPv6 is routed.
pub fn tun_filters(tun: &IfRef, ipv6: Ipv6Policy) -> Vec<FilterSpec> {
    Layer::ALL
        .into_iter()
        .filter(|l| !l.is_v6() || v6_route(ipv6))
        .map(|l| FilterSpec::new(Group::Tun, l, "if", vec![Cond::Interface(tun.clone())]))
        .collect()
}

fn block_filters() -> Vec<FilterSpec> {
    let mut v = vec![];
    for l in [Layer::ConnectV4, Layer::ConnectV6] {
        for port in [53u16, 853] {
            v.push(FilterSpec::new(
                Group::DnsBlock,
                l,
                format!("port{port}"),
                vec![Cond::RemotePort(port)],
            ));
        }
    }
    for l in Layer::ALL {
        v.push(FilterSpec::new(
            Group::UdpBlock,
            l,
            "udp",
            vec![Cond::Protocol(PROTO_UDP)],
        ));
        v.push(FilterSpec::new(Group::BlockAll, l, "all", vec![]));
    }
    v
}

/// The complete kill-switch filter set for a protection plan (installed in ONE transaction).
/// `tun` is `Some` iff the TUN permit must be present (posture Armed).
pub fn build_filter_set(plan: &ProtectionPlan, tun: Option<&IfRef>) -> Result<Vec<FilterSpec>> {
    build_filter_set_with(plan, tun, PlanOpts::default())
}

pub fn build_filter_set_with(
    plan: &ProtectionPlan,
    tun: Option<&IfRef>,
    opts: PlanOpts,
) -> Result<Vec<FilterSpec>> {
    let app = plan.identity.app_path.as_deref().ok_or_else(|| {
        NetdError::invalid(
            "windows: identity.app_path is required (WFP application id of the engine process)",
        )
    })?;
    if plan.permit_tunnel && tun.is_none() {
        return Err(NetdError::Order(
            "windows: permit_tunnel needs the TUN adapter to exist (the permit matches its LUID)"
                .into(),
        ));
    }
    let mut v = both_loopback();
    v.extend(link_filters(plan.ipv6));
    v.extend(own_filters(app, &plan.relay_allowlist, opts));
    v.extend(relay_filters(&plan.relay_allowlist));
    if let Some(t) = tun {
        v.extend(tun_filters(t, plan.ipv6));
    }
    v.extend(block_filters());
    if plan.lan_exempt {
        v.extend(lan_filters(&plan.lan_ranges, plan.ipv6));
    }
    // Deterministic order: highest weight first, then layer, then name.
    v.sort_by(|a, b| {
        b.weight()
            .cmp(&a.weight())
            .then(a.layer.cmp(&b.layer))
            .then(a.name().cmp(&b.name()))
    });
    let mut names: Vec<String> = v.iter().map(FilterSpec::name).collect();
    names.sort();
    let before = names.len();
    names.dedup();
    if names.len() != before {
        return Err(NetdError::invalid("windows: duplicate filter name in plan"));
    }
    Ok(v)
}

/// Provider metadata stored IN the WFP provider (`providerData`), so `unblock` and `verify` find the TUN name
/// with no state file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WfpMeta {
    pub v: u32,
    pub tun: String,
    pub ipv6_route: bool,
    pub lan_exempt: bool,
}

impl WfpMeta {
    pub fn for_plan(p: &ProtectionPlan) -> Self {
        Self {
            v: 1,
            tun: p.tun_name.clone(),
            ipv6_route: v6_route(p.ipv6),
            lan_exempt: p.lan_exempt,
        }
    }
}

/// Dry-run script of the single WFP transaction that arms the protection.
pub fn render_install(meta: &WfpMeta, specs: &[FilterSpec]) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "provider ensure {} persistent meta={}",
        guid_string(PROVIDER_KEY),
        serde_json::to_string(meta).unwrap_or_default()
    );
    let _ = writeln!(
        s,
        "sublayer ensure {} persistent weight={:#06x}",
        guid_string(SUBLAYER_KEY),
        SUBLAYER_WEIGHT
    );
    let _ = writeln!(
        s,
        "filter delete-all provider={}",
        guid_string(PROVIDER_KEY)
    );
    for f in specs {
        let _ = writeln!(s, "filter add persistent {}", f.render());
    }
    s
}

pub fn render_replace_group(group: Group, specs: &[FilterSpec]) -> String {
    let mut s = format!(
        "filter delete group={} provider={}\n",
        group.tag(),
        guid_string(PROVIDER_KEY)
    );
    for f in specs {
        let _ = writeln!(s, "filter add persistent {}", f.render());
    }
    s
}

// ---------------------------------------------------------------------------------------------------------
// Routes, addresses, DNS
// ---------------------------------------------------------------------------------------------------------

/// The physical default gateway Tor's own egress keeps using.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gateway {
    pub if_luid: u64,
    pub if_index: u32,
    pub next_hop: IpAddr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteVia {
    /// On-link route on the TUN adapter (next hop unspecified).
    Tun,
    /// Via the original gateway.
    Physical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteSpec {
    pub dest: Cidr,
    pub via: RouteVia,
    pub metric: u32,
    pub purpose: RoutePurpose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutePurpose {
    RelayException,
    LanException,
    DefaultHalf,
}

/// Route metric of the default halves (added to the interface metric; the /1 prefix already wins).
pub const TUN_ROUTE_METRIC: u32 = 1;
/// Interface metric given to the TUN adapter.
pub const TUN_IF_METRIC: u32 = 5;
/// Metric of exception routes.
pub const EXC_ROUTE_METRIC: u32 = 1;

/// Ranges that need an exception route via the physical gateway (routed private networks). Link-local and
/// multicast are on-link by definition and are never routed through a gateway.
pub fn lan_needs_route(c: &Cidr, ipv6: Ipv6Policy) -> bool {
    let n = c.network();
    let rfc1918: [Cidr; 3] = [
        "10.0.0.0/8".parse().expect("static"),
        "172.16.0.0/12".parse().expect("static"),
        "192.168.0.0/16".parse().expect("static"),
    ];
    let ula: Cidr = "fc00::/7".parse().expect("static");
    if n.is_v4() {
        rfc1918.iter().any(|r| n.is_subnet_of(r))
    } else {
        v6_route(ipv6) && n.is_subnet_of(&ula)
    }
}

/// Exception routes first (relay /32 and /128, LAN ranges), then the default halves, which is the order the
/// contract prescribes (TUN, addresses, exception routes, default route, DNS).
pub fn build_routes(net: &NetPlan) -> Vec<RouteSpec> {
    let mut v = vec![];
    let mut relays: Vec<RelayAddr> = net.relay_allowlist.clone();
    relays.sort();
    relays.dedup();
    let mut seen = std::collections::BTreeSet::new();
    for r in &relays {
        if r.ip.is_ipv6() && !v6_route(net.ipv6) {
            continue;
        }
        let host = if r.ip.is_ipv4() { 32 } else { 128 };
        if seen.insert(r.ip) {
            v.push(RouteSpec {
                dest: Cidr::new(r.ip, host).expect("host prefix"),
                via: RouteVia::Physical,
                metric: EXC_ROUTE_METRIC,
                purpose: RoutePurpose::RelayException,
            });
        }
    }
    if net.lan_exempt {
        for c in &net.lan_ranges {
            if lan_needs_route(c, net.ipv6) {
                v.push(RouteSpec {
                    dest: c.network(),
                    via: RouteVia::Physical,
                    metric: EXC_ROUTE_METRIC,
                    purpose: RoutePurpose::LanException,
                });
            }
        }
    }
    if net.default_route_via_tun {
        for d in ["0.0.0.0/1", "128.0.0.0/1"] {
            v.push(default_half(d));
        }
        if v6_route(net.ipv6) {
            for d in ["::/1", "8000::/1"] {
                v.push(default_half(d));
            }
        }
    }
    v
}

fn default_half(d: &str) -> RouteSpec {
    RouteSpec {
        dest: d.parse().expect("static"),
        via: RouteVia::Tun,
        metric: TUN_ROUTE_METRIC,
        purpose: RoutePurpose::DefaultHalf,
    }
}

pub fn render_route(r: &RouteSpec, tun: &str, gw: Option<&Gateway>) -> String {
    match (r.via, gw) {
        (RouteVia::Tun, _) => format!("{} on-link if={tun} metric={}", r.dest, r.metric),
        (RouteVia::Physical, Some(g)) => format!(
            "{} via {} if-luid={:#x} metric={}",
            r.dest, g.next_hop, g.if_luid, r.metric
        ),
        (RouteVia::Physical, None) => format!(
            "{} via <original-gateway> if=<original-interface> metric={}",
            r.dest, r.metric
        ),
    }
}

/// The unicast addresses to assign to the TUN adapter.
pub fn tun_addresses(net: &NetPlan) -> Vec<Cidr> {
    let mut v = vec![net.tun_addr_v4];
    if v6_route(net.ipv6) {
        if let Some(a) = net.tun_addr_v6 {
            v.push(a);
        }
    }
    v
}

/// Adapter names we may create/adopt/remove (prefix rule of BACKENDS.md #5).
pub fn tun_name_allowed(n: &str) -> bool {
    n.len() >= TUN_NAME_PREFIX.len()
        && n[..TUN_NAME_PREFIX.len()].eq_ignore_ascii_case(TUN_NAME_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::ProcessIdentity;

    pub fn protection(permit: bool, v6: Ipv6Policy, lan: bool) -> ProtectionPlan {
        ProtectionPlan {
            tun_name: "cirquora0".into(),
            lan_exempt: lan,
            lan_ranges: if lan {
                vec![
                    "192.168.0.0/16".parse().unwrap(),
                    "fe80::/10".parse().unwrap(),
                ]
            } else {
                vec![]
            },
            ipv6: v6,
            relay_allowlist: vec![
                RelayAddr::new("203.0.113.7".parse().unwrap(), 9001),
                RelayAddr::new("2001:db8::7".parse().unwrap(), 443),
            ],
            identity: ProcessIdentity {
                app_path: Some(r"C:\Program Files\Cirquora\cirquora-daemon.exe".into()),
                ..Default::default()
            },
            permit_tunnel: permit,
        }
    }

    #[test]
    fn constants_are_stable_and_distinct() {
        assert_eq!(
            guid_string(PROVIDER_KEY),
            "{3760630E-14DD-41E3-9B86-4490690DA083}"
        );
        assert_eq!(
            guid_string(SUBLAYER_KEY),
            "{3A723FD7-E9F8-4DA0-B53B-104BBD1E17C6}"
        );
        assert_eq!(
            guid_string(ADAPTER_GUID),
            "{0ACCDABE-ED1F-4952-B6C7-57B9DE304AE5}"
        );
        assert_ne!(PROVIDER_KEY, SUBLAYER_KEY);
        assert_ne!(PROVIDER_KEY, ADAPTER_GUID);
        assert_eq!(STATE_DIR_SDDL, "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
        assert!(!STATE_DIR_SDDL.contains(";WD)") && !STATE_DIR_SDDL.contains(";BU)"));
    }

    #[test]
    fn filter_names_roundtrip() {
        for f in build_filter_set(&protection(false, Ipv6Policy::Route, true), None).unwrap() {
            let (g, l) = parse_filter_name(&f.name()).expect("parse");
            assert_eq!((g, l), (f.group, f.layer));
        }
        assert!(parse_filter_name("cirquora:nope:connect4:x").is_none());
        assert!(parse_filter_name("other:own:connect4:x").is_none());
    }

    #[test]
    fn requires_app_path_and_tun_for_permit() {
        let mut p = protection(false, Ipv6Policy::Block, false);
        p.identity.app_path = None;
        assert!(matches!(
            build_filter_set(&p, None),
            Err(NetdError::Invalid(_))
        ));
        let p = protection(true, Ipv6Policy::Block, false);
        assert!(matches!(
            build_filter_set(&p, None),
            Err(NetdError::Order(_))
        ));
    }

    #[test]
    fn blocking_posture_has_no_tun_permit_and_armed_has() {
        let p = protection(false, Ipv6Policy::Block, false);
        let blocking = build_filter_set(&p, None).unwrap();
        assert!(!blocking.iter().any(|f| f.group == Group::Tun));
        let t = IfRef::Luid(0x1234);
        let p2 = protection(true, Ipv6Policy::Block, false);
        let armed = build_filter_set(&p2, Some(&t)).unwrap();
        let tun: Vec<_> = armed.iter().filter(|f| f.group == Group::Tun).collect();
        assert_eq!(tun.len(), 2, "v4 only while IPv6 is blocked");
        assert!(tun.iter().all(|f| !f.layer.is_v6()));
        let armed6 =
            build_filter_set(&protection(true, Ipv6Policy::Route, false), Some(&t)).unwrap();
        assert_eq!(armed6.iter().filter(|f| f.group == Group::Tun).count(), 4);
    }

    #[test]
    fn every_layer_has_block_all_and_blocks_are_lowest() {
        let set = build_filter_set(&protection(false, Ipv6Policy::Block, true), None).unwrap();
        for l in Layer::ALL {
            let ba: Vec<_> = set
                .iter()
                .filter(|f| f.group == Group::BlockAll && f.layer == l)
                .collect();
            assert_eq!(ba.len(), 1);
            assert!(ba[0].conds.is_empty());
        }
        // no permit has a lower weight than the lowest block-all
        assert!(set
            .iter()
            .filter(|f| f.action() == Action::Permit)
            .all(|f| f.weight() > Group::BlockAll.weight()));
        // LAN permit is below the DNS block, TUN permit above it
        assert!(Group::Lan.weight() < Group::DnsBlock.weight());
        assert!(Group::Tun.weight() > Group::DnsBlock.weight());
        assert!(Group::UdpBlock.weight() < Group::Lan.weight());
    }

    #[test]
    fn ipv6_block_has_no_v6_lan_tun_or_nd_permits() {
        let set = build_filter_set(&protection(false, Ipv6Policy::Block, true), None).unwrap();
        assert!(!set.iter().any(|f| f.group == Group::Lan && f.layer.is_v6()));
        assert!(!set
            .iter()
            .any(|f| f.conds.iter().any(|c| matches!(c, Cond::IcmpTypeRange(..)))));
        let r = build_filter_set(&protection(false, Ipv6Policy::Route, true), None).unwrap();
        assert!(r.iter().any(|f| f.group == Group::Lan && f.layer.is_v6()));
        assert!(r.iter().any(|f| f
            .conds
            .iter()
            .any(|c| matches!(c, Cond::IcmpTypeRange(133, 137)))));
    }

    #[test]
    fn golden_blocking_plan_v6_block_no_lan() {
        let set = build_filter_set(&protection(false, Ipv6Policy::Block, false), None).unwrap();
        let got: Vec<String> = set.iter().map(FilterSpec::render).collect();
        let want = r#"permit FWPM_LAYER_ALE_AUTH_CONNECT_V4 w15 cirquora:loopback:connect4:addr remote=127.0.0.0/8
permit FWPM_LAYER_ALE_AUTH_CONNECT_V4 w15 cirquora:loopback:connect4:flag loopback
permit FWPM_LAYER_ALE_AUTH_CONNECT_V6 w15 cirquora:loopback:connect6:addr remote=::1/128
permit FWPM_LAYER_ALE_AUTH_CONNECT_V6 w15 cirquora:loopback:connect6:flag loopback
permit FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4 w15 cirquora:loopback:recv4:addr remote=127.0.0.0/8
permit FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4 w15 cirquora:loopback:recv4:flag loopback
permit FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6 w15 cirquora:loopback:recv6:addr remote=::1/128
permit FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6 w15 cirquora:loopback:recv6:flag loopback
permit FWPM_LAYER_ALE_AUTH_CONNECT_V4 w14 cirquora:link:connect4:dhcp4 proto=udp lport=68 rport=67 remote=255.255.255.255/32
permit FWPM_LAYER_ALE_AUTH_CONNECT_V6 w14 cirquora:link:connect6:dhcp6 proto=udp lport=546 rport=547 remote=ff02::1:2/128
permit FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4 w14 cirquora:link:recv4:dhcp4 proto=udp lport=68
permit FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6 w14 cirquora:link:recv6:dhcp6 proto=udp lport=546
permit FWPM_LAYER_ALE_AUTH_CONNECT_V4 w13 cirquora:relay:connect4:203.0.113.7#9001 proto=tcp remote=203.0.113.7/32 rport=9001
permit FWPM_LAYER_ALE_AUTH_CONNECT_V6 w13 cirquora:relay:connect6:2001:db8::7#443 proto=tcp remote=2001:db8::7/128 rport=443
permit FWPM_LAYER_ALE_AUTH_CONNECT_V4 w12 cirquora:own:connect4:app app=C:\Program Files\Cirquora\cirquora-daemon.exe
permit FWPM_LAYER_ALE_AUTH_CONNECT_V6 w12 cirquora:own:connect6:app app=C:\Program Files\Cirquora\cirquora-daemon.exe
block FWPM_LAYER_ALE_AUTH_CONNECT_V4 w10 cirquora:dnsblock:connect4:port53 rport=53
block FWPM_LAYER_ALE_AUTH_CONNECT_V4 w10 cirquora:dnsblock:connect4:port853 rport=853
block FWPM_LAYER_ALE_AUTH_CONNECT_V6 w10 cirquora:dnsblock:connect6:port53 rport=53
block FWPM_LAYER_ALE_AUTH_CONNECT_V6 w10 cirquora:dnsblock:connect6:port853 rport=853
block FWPM_LAYER_ALE_AUTH_CONNECT_V4 w8 cirquora:udpblock:connect4:udp proto=udp
block FWPM_LAYER_ALE_AUTH_CONNECT_V6 w8 cirquora:udpblock:connect6:udp proto=udp
block FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4 w8 cirquora:udpblock:recv4:udp proto=udp
block FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6 w8 cirquora:udpblock:recv6:udp proto=udp
block FWPM_LAYER_ALE_AUTH_CONNECT_V4 w0 cirquora:blockall:connect4:all
block FWPM_LAYER_ALE_AUTH_CONNECT_V6 w0 cirquora:blockall:connect6:all
block FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4 w0 cirquora:blockall:recv4:all
block FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6 w0 cirquora:blockall:recv6:all"#;
        assert_eq!(got.join("\n"), want);
    }

    #[test]
    fn golden_install_script_header() {
        let p = protection(false, Ipv6Policy::Block, false);
        let set = build_filter_set(&p, None).unwrap();
        let s = render_install(&WfpMeta::for_plan(&p), &set);
        let mut lines = s.lines();
        assert_eq!(
            lines.next().unwrap(),
            r#"provider ensure {3760630E-14DD-41E3-9B86-4490690DA083} persistent meta={"v":1,"tun":"cirquora0","ipv6_route":false,"lan_exempt":false}"#
        );
        assert_eq!(
            lines.next().unwrap(),
            "sublayer ensure {3A723FD7-E9F8-4DA0-B53B-104BBD1E17C6} persistent weight=0xffff"
        );
        assert_eq!(
            lines.next().unwrap(),
            "filter delete-all provider={3760630E-14DD-41E3-9B86-4490690DA083}"
        );
        assert!(lines
            .next()
            .unwrap()
            .starts_with("filter add persistent permit "));
    }

    fn netplan() -> NetPlan {
        NetPlan {
            tun_name: "cirquora0".into(),
            tun_addr_v4: "10.250.0.1/24".parse().unwrap(),
            tun_addr_v6: Some("fd00:250::1/64".parse().unwrap()),
            mtu: 1400,
            default_route_via_tun: true,
            dns_redirect: true,
            dns_server: Some("10.250.0.2".parse().unwrap()),
            ipv6: Ipv6Policy::Block,
            lan_exempt: true,
            lan_ranges: cirquora_default_lan(),
            relay_allowlist: vec![
                RelayAddr::new("203.0.113.7".parse().unwrap(), 9001),
                RelayAddr::new("203.0.113.7".parse().unwrap(), 443),
                RelayAddr::new("2001:db8::7".parse().unwrap(), 443),
            ],
            identity: ProcessIdentity::default(),
            ip_protection: true,
        }
    }
    fn cirquora_default_lan() -> Vec<Cidr> {
        crate::cidr::default_lan_ranges()
    }

    #[test]
    fn routes_golden_order_and_dedup() {
        let r = build_routes(&netplan());
        let got: Vec<String> = r
            .iter()
            .map(|x| render_route(x, "cirquora0", None))
            .collect();
        let want = vec![
            "203.0.113.7/32 via <original-gateway> if=<original-interface> metric=1",
            "10.0.0.0/8 via <original-gateway> if=<original-interface> metric=1",
            "172.16.0.0/12 via <original-gateway> if=<original-interface> metric=1",
            "192.168.0.0/16 via <original-gateway> if=<original-interface> metric=1",
            "0.0.0.0/1 on-link if=cirquora0 metric=1",
            "128.0.0.0/1 on-link if=cirquora0 metric=1",
        ];
        assert_eq!(got, want);
        // v6 relay skipped while blocked, link-local/multicast never routed via a gateway
        let mut n = netplan();
        n.ipv6 = Ipv6Policy::Route;
        let r = build_routes(&n);
        assert!(r.iter().any(|x| x.dest.to_string() == "2001:db8::7/128"));
        assert!(r.iter().any(|x| x.dest.to_string() == "fc00::/7"));
        assert!(r.iter().any(|x| x.dest.to_string() == "::/1"));
        assert!(!r.iter().any(|x| x.dest.to_string() == "fe80::/10"));
        assert!(!r.iter().any(|x| x.dest.to_string() == "224.0.0.0/4"));
    }

    #[test]
    fn tun_name_prefix_rule() {
        assert!(tun_name_allowed("cirquora0"));
        assert!(tun_name_allowed("Cirquora-x"));
        assert!(!tun_name_allowed("Ethernet"));
        assert!(!tun_name_allowed("cir"));
    }

    #[test]
    fn addresses_follow_policy() {
        let mut n = netplan();
        assert_eq!(tun_addresses(&n).len(), 1);
        n.ipv6 = Ipv6Policy::Route;
        assert_eq!(tun_addresses(&n).len(), 2);
    }
}
