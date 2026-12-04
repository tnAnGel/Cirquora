//! The seam between the backend logic (pure, tested on every host) and the Windows APIs (FFI, `ffi/`,
//! compiled only on Windows). Everything the backend needs from the OS is one method of [`Native`]; the real
//! implementation is `ffi::RealNative`, tests use `fake::FakeNative`, and a non-Windows build gets
//! [`NoNative`] (every call `Unsupported`, never a silent success).
//!
//! The methods are synchronous and short (a WFP transaction or an IP Helper call each); the backend calls
//! them directly from the helper's single-operation-at-a-time path.

use super::plan::{Action, Cond, FilterSpec, Group, Layer, WfpMeta};
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

/// A network adapter as read from the OS (only adapters that matter: no loopback pseudo interface, no
/// automatic tunnels).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    /// Friendly name (`NET_LUID` alias), e.g. `Ethernet`, `cirquora0`.
    pub name: String,
    /// Interface GUID, `{XXXXXXXX-...}`.
    pub guid: String,
    pub luid: u64,
    pub index: u32,
    /// Operational status is Up.
    pub up: bool,
    /// Unicast addresses with their prefix length.
    pub addrs: Vec<Cidr>,
    /// `NameServer` string of the IPv4 / IPv6 DNS settings exactly as stored (comma separated, empty means
    /// automatic/DHCP).
    pub dns_v4: String,
    pub dns_v6: String,
    pub if_metric_v4: u32,
    pub mtu: u32,
}

/// One row of the IP forwarding table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteInfo {
    pub dest: Cidr,
    /// `None`: on-link (unspecified next hop).
    pub next_hop: Option<IpAddr>,
    pub if_luid: u64,
    pub if_index: u32,
    pub metric: u32,
}

/// A route to create/delete (same fields; the identity of a route is dest + next hop + interface).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteOp {
    pub dest: Cidr,
    pub next_hop: Option<IpAddr>,
    pub if_luid: u64,
    pub if_index: u32,
    pub metric: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

/// One filter as enumerated from the engine (decoded conditions, not our description text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedFilter {
    pub name: String,
    pub id: u64,
    /// `None`: a layer we do not model.
    pub layer: Option<Layer>,
    pub action: Option<Action>,
    pub weight: u8,
    pub persistent: bool,
    pub disabled: bool,
    pub conds: Vec<Cond>,
}

/// The state of our provider objects in the filtering engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WfpSnapshot {
    pub provider: bool,
    pub provider_persistent: bool,
    pub sublayer: bool,
    pub sublayer_persistent: bool,
    pub meta: Option<WfpMeta>,
    /// Only filters whose provider key is ours.
    pub filters: Vec<ObservedFilter>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WfpRemoved {
    pub filters: usize,
    pub sublayer: bool,
    pub provider: bool,
}

/// Result of the Wintun DLL check (hash pin + Authenticode), see `docs/system-mode-windows.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WintunStatus {
    pub usable: bool,
    pub detail: String,
}

pub trait Native: Send + Sync {
    /// Running with an elevated administrator / SYSTEM token.
    fn elevated(&self) -> Result<bool>;
    fn wintun_status(&self) -> WintunStatus;
    /// Create the state directory with the protected DACL [`super::plan::STATE_DIR_SDDL`] (idempotent).
    fn ensure_state_dir(&self, dir: &Path) -> Result<()>;
    /// `FwpmGetAppIdFromFileName0` for `path`, as the canonical text `appid:<lower-case hex of the blob>`
    /// (what an enumerated `Cond::App` of a filter we installed looks like).
    fn app_id(&self, path: &str) -> Result<String>;

    // ---- Windows Filtering Platform ------------------------------------------------------------------
    fn wfp_snapshot(&self) -> Result<WfpSnapshot>;
    /// ONE transaction: ensure provider (+meta) and sublayer (persistent), delete every filter of our
    /// provider, add `specs` (all persistent), commit. All-or-nothing.
    fn wfp_install(&self, meta: &WfpMeta, specs: &[FilterSpec]) -> Result<()>;
    /// ONE transaction: delete our filters of `group`, add `specs`. Requires the provider to exist.
    fn wfp_replace_group(&self, group: Group, specs: &[FilterSpec]) -> Result<()>;
    /// ONE transaction: delete every filter of our provider, then the sublayer and the provider. Tolerates
    /// missing objects.
    fn wfp_remove_all(&self) -> Result<WfpRemoved>;

    // ---- adapters, addresses ---------------------------------------------------------------------------
    fn adapters(&self) -> Result<Vec<AdapterInfo>>;
    /// Create the Wintun adapter `name` with the fixed GUID, or adopt it if present. `true` = created.
    fn tun_create(&self, name: &str, mtu: u16) -> Result<(AdapterInfo, bool)>;
    /// Remove the Wintun adapter (found by name or by the fixed GUID). `true` = it existed.
    fn tun_remove(&self, name: &str) -> Result<bool>;
    /// Idempotent: add the missing unicast `addrs`, set MTU and the interface metric. `true` = changed.
    fn tun_configure(&self, luid: u64, addrs: &[Cidr], mtu: u16) -> Result<bool>;

    /// The packet port of the active TUN session (`None` when no adapter/session exists). See `tunio`.
    fn tun_port(&self) -> Option<Arc<dyn super::tunio::TunPort>> {
        None
    }

    // ---- routes ----------------------------------------------------------------------------------------
    fn routes(&self) -> Result<Vec<RouteInfo>>;
    /// `true` = created, `false` = already there.
    fn route_add(&self, r: &RouteOp) -> Result<bool>;
    /// `true` = deleted, `false` = was not there.
    fn route_del(&self, r: &RouteOp) -> Result<bool>;

    // ---- DNS -------------------------------------------------------------------------------------------
    /// `SetInterfaceDnsSettings`: `name_server` is the comma separated list; empty = automatic (DHCP).
    fn dns_set(&self, guid: &str, family: Family, name_server: &str) -> Result<()>;
}

/// Non-Windows builds: the backend can render dry-run plans but never touches anything.
#[derive(Default)]
pub struct NoNative;

impl NoNative {
    fn no<T>(what: &str) -> Result<T> {
        Err(NetdError::Unsupported(format!(
            "windows backend: {what} runs only on Windows"
        )))
    }
}

impl Native for NoNative {
    fn elevated(&self) -> Result<bool> {
        Self::no("elevation check")
    }
    fn wintun_status(&self) -> WintunStatus {
        WintunStatus {
            usable: false,
            detail: "not a Windows host".into(),
        }
    }
    fn ensure_state_dir(&self, _: &Path) -> Result<()> {
        Self::no("state directory")
    }
    fn app_id(&self, _: &str) -> Result<String> {
        Self::no("WFP")
    }
    fn wfp_snapshot(&self) -> Result<WfpSnapshot> {
        Self::no("WFP")
    }
    fn wfp_install(&self, _: &WfpMeta, _: &[FilterSpec]) -> Result<()> {
        Self::no("WFP")
    }
    fn wfp_replace_group(&self, _: Group, _: &[FilterSpec]) -> Result<()> {
        Self::no("WFP")
    }
    fn wfp_remove_all(&self) -> Result<WfpRemoved> {
        Self::no("WFP")
    }
    fn adapters(&self) -> Result<Vec<AdapterInfo>> {
        Self::no("adapters")
    }
    fn tun_create(&self, _: &str, _: u16) -> Result<(AdapterInfo, bool)> {
        Self::no("Wintun")
    }
    fn tun_remove(&self, _: &str) -> Result<bool> {
        Self::no("Wintun")
    }
    fn tun_configure(&self, _: u64, _: &[Cidr], _: u16) -> Result<bool> {
        Self::no("IP Helper")
    }
    fn routes(&self) -> Result<Vec<RouteInfo>> {
        Self::no("IP Helper")
    }
    fn route_add(&self, _: &RouteOp) -> Result<bool> {
        Self::no("IP Helper")
    }
    fn route_del(&self, _: &RouteOp) -> Result<bool> {
        Self::no("IP Helper")
    }
    fn dns_set(&self, _: &str, _: Family, _: &str) -> Result<()> {
        Self::no("IP Helper")
    }
}
