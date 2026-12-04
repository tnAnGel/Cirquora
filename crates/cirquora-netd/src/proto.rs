//! Wire protocol of the privileged helper (`cirquora-netd`) and the plan/report types shared by
//! the client, the server, the engine and every backend.
//!
//! Transport framing: newline-delimited JSON, one frame per line, at most [`MAX_FRAME_BYTES`].
//! Every request is `{"id":N,"request":{"op":"...",...}}`, every response
//! `{"id":N,"outcome":{"status":"ok","result":{...}}}` or `{"id":N,"outcome":{"status":"error","error":{..}}}`.
//! The first request on a connection MUST be `hello`. Unknown fields are rejected.

use crate::cidr::Cidr;
use crate::error::WireError;
use cirquora_core::Ipv6Policy;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};

/// Protocol version spoken by this build. Bumped on any incompatible change.
pub const PROTO_VERSION: u32 = 1;
/// Hard limit of one frame (a plan with the maximum relay list is far below it).
pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const MAX_RELAYS: usize = 2048;
pub const MAX_LAN_RANGES: usize = 32;

/// One permitted Tor relay / bridge endpoint (guard addresses the engine currently uses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayAddr {
    pub ip: IpAddr,
    pub port: u16,
}

impl RelayAddr {
    pub fn new(ip: IpAddr, port: u16) -> Self {
        Self { ip, port }
    }
    pub fn socket(&self) -> SocketAddr {
        SocketAddr::new(self.ip, self.port)
    }
}

/// How the OS recognises Cirquora's own egress (the only non-TUN traffic besides LAN/relays).
/// Which fields a backend uses is documented in `BACKENDS.md`. All are optional on the wire;
/// the backend rejects a plan lacking what it needs (`Invalid`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProcessIdentity {
    /// Linux `meta skuid`, macOS pf `user`.
    pub uid: Option<u32>,
    /// Linux `meta skgid` (alternative to uid when a dedicated group runs the daemon).
    pub gid: Option<u32>,
    /// Absolute path of a file holding the daemon pid (cgroup/pid based matching; root-owned dir).
    pub pid_file: Option<String>,
    /// Windows WFP application path / macOS executable path.
    pub app_path: Option<String>,
    /// Bundle id / package name (informational, audit).
    pub app_id: Option<String>,
}

/// Parts of the plan that the kill switch needs. Installed BEFORE any TUN/route change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtectionPlan {
    /// Name of the TUN interface that will be permitted (it may not exist yet).
    pub tun_name: String,
    pub lan_exempt: bool,
    pub lan_ranges: Vec<Cidr>,
    pub ipv6: Ipv6Policy,
    pub relay_allowlist: Vec<RelayAddr>,
    pub identity: ProcessIdentity,
    /// `false`: arm in the strictest posture (`Blocking`: only loopback, LAN, relays/identity).
    /// `true`: arm directly in `Armed` (TUN traffic also permitted), used when toggling protection on
    /// while Tor is already carrying traffic.
    #[serde(default)]
    pub permit_tunnel: bool,
}

/// Full plan for the tunnel part (`prepare`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetPlan {
    pub tun_name: String,
    pub tun_addr_v4: Cidr,
    pub tun_addr_v6: Option<Cidr>,
    pub mtu: u16,
    /// Send the default route (v4, and v6 when routed) into the TUN.
    pub default_route_via_tun: bool,
    /// Point the system resolver(s) at `dns_server` (an address inside the TUN subnet) and
    /// intercept/block other port-53 traffic.
    pub dns_redirect: bool,
    pub dns_server: Option<IpAddr>,
    pub ipv6: Ipv6Policy,
    pub lan_exempt: bool,
    pub lan_ranges: Vec<Cidr>,
    pub relay_allowlist: Vec<RelayAddr>,
    pub identity: ProcessIdentity,
    /// The session runs with the kill switch: `prepare` is refused unless protection is armed.
    pub ip_protection: bool,
}

impl NetPlan {
    /// The protection plan that goes with this tunnel plan.
    pub fn protection_plan(&self, permit_tunnel: bool) -> ProtectionPlan {
        ProtectionPlan {
            tun_name: self.tun_name.clone(),
            lan_exempt: self.lan_exempt,
            lan_ranges: self.lan_ranges.clone(),
            ipv6: self.ipv6,
            relay_allowlist: self.relay_allowlist.clone(),
            identity: self.identity.clone(),
            permit_tunnel,
        }
    }
}

/// Measured posture of the kill switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Posture {
    /// No Cirquora rules in the kernel.
    Disarmed,
    /// Rules installed; only loopback, LAN (if exempt), relays/own process are permitted; TUN traffic is dropped.
    Blocking,
    /// Rules installed; additionally the TUN interface is permitted (Tor is carrying traffic).
    Armed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeakKind {
    DirectTcp,
    Udp,
    Dns,
    Ipv6,
    RuleMissing,
    RouteBypass,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeakFinding {
    pub kind: LeakKind,
    pub detail: String,
}

/// Result of `verify`: everything here is MEASURED from the OS (rule dumps, interface and route tables,
/// resolver config), never inferred from what we asked for. With `measured == false` (dry-run or
/// an unsupported platform) no field may be trusted and [`ProtectionReport::satisfies`] is false.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectionReport {
    pub measured: bool,
    pub posture: Posture,
    /// Our rule set exists in the kernel.
    pub rules_present: bool,
    /// ... and is in effect (nft table hooked, pf enabled with our anchor, WFP filters active).
    pub rules_active: bool,
    /// The default-deny rule specifically is present.
    pub default_deny: bool,
    pub tun_up: bool,
    pub routes_ok: bool,
    pub dns_ok: bool,
    pub ipv6_blocked: bool,
    pub udp_blocked: bool,
    pub relay_rules: u32,
    pub blocked_udp_packets: Option<u64>,
    pub leaks: Vec<LeakFinding>,
}

impl ProtectionReport {
    /// A report that claims nothing (dry-run, unsupported).
    pub fn unmeasured() -> Self {
        Self {
            measured: false,
            posture: Posture::Disarmed,
            rules_present: false,
            rules_active: false,
            default_deny: false,
            tun_up: false,
            routes_ok: false,
            dns_ok: false,
            ipv6_blocked: false,
            udp_blocked: false,
            relay_rules: 0,
            blocked_udp_packets: None,
            leaks: vec![],
        }
    }

    /// Does this measurement meet the expectation? If not, the connection is not a success.
    pub fn satisfies(&self, e: &Expectation) -> bool {
        self.why_not(e).is_empty()
    }

    /// Human-readable list of unmet expectations (empty = satisfied).
    pub fn why_not(&self, e: &Expectation) -> Vec<String> {
        let mut v = vec![];
        if !self.measured {
            v.push("report is not measured".into());
            return v;
        }
        if !self.leaks.is_empty() {
            v.push(format!("{} leak finding(s)", self.leaks.len()));
        }
        match e.posture {
            Some(p) if p != self.posture => {
                v.push(format!("posture is {:?}, expected {:?}", self.posture, p))
            }
            _ => {}
        }
        if e.protection
            && !(self.rules_present && self.rules_active && self.default_deny && self.udp_blocked)
        {
            v.push("kill-switch rules missing or inactive".into());
        }
        if e.protection && e.ipv6_blocked && !self.ipv6_blocked {
            v.push("ipv6 is not blocked".into());
        }
        if e.tunnel {
            if !self.tun_up {
                v.push("tun is not up".into());
            }
            if e.routes && !self.routes_ok {
                v.push("routes are not as planned".into());
            }
            if e.dns && !self.dns_ok {
                v.push("dns is not redirected".into());
            }
        }
        v
    }
}

/// What a `verify` must show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expectation {
    pub protection: bool,
    pub posture: Option<Posture>,
    pub ipv6_blocked: bool,
    pub tunnel: bool,
    pub routes: bool,
    pub dns: bool,
}

impl Expectation {
    /// Expectation after a successful `prepare(plan)` (+ protection armed in `posture`).
    pub fn for_plan(plan: &NetPlan, posture: Option<Posture>) -> Self {
        Self {
            protection: plan.ip_protection,
            posture,
            ipv6_blocked: plan.ip_protection && plan.ipv6 == Ipv6Policy::Block,
            tunnel: true,
            routes: plan.default_route_via_tun,
            dns: plan.dns_redirect,
        }
    }
}

/// Cheap measured status (no deep verification).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetStatus {
    pub backend: String,
    pub dry_run: bool,
    pub measured: bool,
    pub posture: Posture,
    pub tun_up: bool,
    pub tun_name: Option<String>,
    pub routes_installed: bool,
    pub dns_installed: bool,
    pub relay_rules: u32,
}

impl NetStatus {
    /// Any trace of the tunnel part (TUN, routes or resolver changes).
    pub fn tunnel_present(&self) -> bool {
        self.tun_up || self.routes_installed || self.dns_installed
    }
    pub fn clean(&self) -> bool {
        self.posture == Posture::Disarmed && !self.tunnel_present()
    }
}

/// Result of one mutating operation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpReport {
    pub op: String,
    /// False when the OS was already in the requested state (idempotent no-op).
    pub changed: bool,
    pub dry_run: bool,
    /// Rendered commands (see `exec::Cmd::render`): executed ones, or the ones a dry run would run.
    pub commands: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub dry_run: bool,
    /// Everything removed ("nft table inet cirquora", "route 0.0.0.0/1 via utun9", ...).
    pub removed: Vec<String>,
    pub already_clean: bool,
    pub errors: Vec<String>,
    pub commands: Vec<String>,
}

/// What a backend can do on this machine (preflight, no side effects).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub backend: String,
    pub can_arm: bool,
    pub can_tun: bool,
    pub persistent_rules: bool,
    pub notes: Vec<String>,
}

/// Framing of the packets on a handed-over TUN.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunFraming {
    /// Bare IP packets (Linux `IFF_NO_PI`, Windows data pipe payload).
    Raw,
    /// A 4-byte address-family header precedes every packet (macOS utun).
    Utun,
}

/// How the packets reach the daemon.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "snake_case")]
pub enum TunTransport {
    /// Unix: the TUN file descriptor travels as `SCM_RIGHTS` ancillary data of THIS response line on THIS
    /// (dedicated) connection. The client must read the line with `recvmsg` (see `client::NetdClient::tun_handoff`).
    ScmRights,
    /// Windows: the helper owns the Wintun session; connect to the authenticated data pipe `pipe`, send `token`
    /// as the first frame, then exchange `u16 LE length + raw IP packet` frames (see `datapipe`).
    DataPipe { pipe: String, token: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunHandoffInfo {
    pub name: String,
    pub mtu: u16,
    pub framing: TunFraming,
    pub transport: TunTransport,
}

/// Result of a `reconcile`: what the helper measured and repaired (all repairs go to the SAFE side first).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconcileReport {
    /// The kill switch was gone (flushed by another tool, pf reload, BFE restart) and has been re-armed in
    /// posture `Blocking`.
    pub rearmed: bool,
    /// Routes/DNS/TUN drifted (gateway change, wake from sleep, interface change) and `prepare` was re-run.
    pub reprepared: bool,
    /// The TUN device was missing and had to be re-created: a previously handed-over TUN fd is stale and the
    /// daemon must call `tun_handoff` again.
    pub tun_recreated: bool,
    pub posture: Option<Posture>,
    pub notes: Vec<String>,
    /// Problems that could not be repaired (the posture stays on the safe side).
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello {
        version: u32,
    },
    Prepare {
        plan: NetPlan,
    },
    ArmProtection {
        plan: ProtectionPlan,
    },
    UpdateRelayAllowlist {
        relays: Vec<RelayAddr>,
    },
    Block {},
    Unblock {},
    /// Remove the TUN, routes and DNS changes. The kill switch (if armed) stays.
    Teardown {},
    /// Remove the kill switch. Refused while the tunnel is up unless `allow_tunnel_up`.
    ///
    /// from a NON-root controller the helper (with `require_off_confirmation`, the production default)
    /// refuses this unless `confirm` carries a fresh one-time token issued to root (`cirquora-netd confirm`,
    /// i.e. a polkit/sudo-authenticated human step). The client-side "confirmed" boolean is not a gate.
    Disarm {
        #[serde(default)]
        allow_tunnel_up: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
    },
    /// Remove every Cirquora rule/route/TUN/DNS override. Same gate as `Disarm` for non-root controllers; root
    /// (and the daemonless `cirquora-restore`) is always allowed: this is the emergency exit.
    Restore {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
    },
    /// Root only: mint a one-time confirmation token (60 s, single use) that lets a controller turn protection
    /// off. Run by `cirquora-netd confirm` after the platform's own authentication (polkit/sudo/UAC).
    IssueOffToken {},
    Verify {},
    Status {},
    Heartbeat {},
    /// Additive (v1): hand the prepared TUN to the daemon (unix: fd over `SCM_RIGHTS`; Windows: data pipe).
    /// Must be sent on a dedicated connection by a client that can receive ancillary data.
    TunHandoff {},
    /// Additive (v1): re-measure after wake / gateway or interface change and repair (re-arm the kill switch if
    /// it vanished, re-run `prepare` when routes/DNS drifted). Never opens a window.
    Reconcile {},
}

impl Request {
    pub fn op_name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::Prepare { .. } => "prepare",
            Self::ArmProtection { .. } => "arm_protection",
            Self::UpdateRelayAllowlist { .. } => "update_relay_allowlist",
            Self::Block {} => "block",
            Self::Unblock {} => "unblock",
            Self::Teardown {} => "teardown",
            Self::Disarm { .. } => "disarm",
            Self::Restore { .. } => "restore",
            Self::IssueOffToken {} => "issue_off_token",
            Self::Verify {} => "verify",
            Self::Status {} => "status",
            Self::Heartbeat {} => "heartbeat",
            Self::TunHandoff {} => "tun_handoff",
            Self::Reconcile {} => "reconcile",
        }
    }
    /// The emergency path: never refused by the rate limiters (a flood of mutating requests, even from the
    /// authenticated controller, must not keep the user from blocking or restoring the network).
    pub fn is_emergency(&self) -> bool {
        matches!(self, Self::Restore { .. } | Self::Block {})
    }
    /// Operations that change the machine's network state.
    pub fn is_mutating(&self) -> bool {
        !matches!(
            self,
            Self::Hello { .. }
                | Self::Verify {}
                | Self::Status {}
                | Self::Heartbeat {}
                // root-only and gated; it changes no network state and must work while the buckets are drained
                | Self::IssueOffToken {}
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestFrame {
    pub id: u64,
    pub request: Request,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResponseBody {
    Hello {
        version: u32,
        backend: String,
        dry_run: bool,
    },
    Done(OpReport),
    Restored(RestoreReport),
    Report(ProtectionReport),
    Status(NetStatus),
    Pong,
    TunHandoff(TunHandoffInfo),
    Reconciled(ReconcileReport),
    /// A one-time protection-off confirmation token (see [`Request::IssueOffToken`]).
    OffToken {
        token: String,
        ttl_secs: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    Ok { result: ResponseBody },
    Error { error: WireError },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseFrame {
    pub id: u64,
    pub outcome: Outcome,
}

/// Parse one request line (no trailing newline). Never panics on arbitrary bytes.
pub fn decode_request(line: &[u8]) -> Result<RequestFrame, crate::error::NetdError> {
    if line.len() > MAX_FRAME_BYTES {
        return Err(crate::error::NetdError::Protocol("frame too large".into()));
    }
    serde_json::from_slice(line)
        .map_err(|e| crate::error::NetdError::Protocol(format!("bad request: {e}")))
}

pub fn decode_response(line: &[u8]) -> Result<ResponseFrame, crate::error::NetdError> {
    if line.len() > MAX_FRAME_BYTES {
        return Err(crate::error::NetdError::Protocol("frame too large".into()));
    }
    serde_json::from_slice(line)
        .map_err(|e| crate::error::NetdError::Protocol(format!("bad response: {e}")))
}
