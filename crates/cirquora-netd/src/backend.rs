//! The OS backend contract.
//!
//! # ORDER INVARIANT -- owned by [`crate::engine::Engine`], not by the backends
//!
//! Connect:     `arm_protection` (default-deny, posture `Blocking`)  ->  `prepare` (TUN, addresses,
//!              routes, DNS)  ->  `verify`  ->  (Tor ready) `unblock` (posture `Armed`).
//! Disconnect:  `block`  ->  `teardown`  ->  `disarm`  (exactly the reverse).
//! At no moment between `arm_protection` and the end of `disarm` may direct (non-Tor) traffic be permitted.
//! Failure at any step rolls back to the SAFE side: if protection was armed it stays armed
//! (`Blocking`), a window is never opened. Only `restore` (explicit emergency) and a successful `disarm`
//! remove the kill switch.
//!
//! # Backend rules
//! * Every operation is **idempotent**: calling it twice (or after a crash half-way) converges to the same
//!   OS state and reports `changed = false` when nothing had to be done.
//! * Every operation supports **dry-run**: it must route all effects through [`OpCtx::run`] and, when
//!   `ctx.is_dry_run()`, change nothing and return without parsing command output.
//! * Tools are invoked with argument arrays via `OpCtx` (never a shell). Values interpolated into stdin
//!   scripts come from validated plan fields only.
//! * Atomicity: rule changes are applied as ONE atomic ruleset replacement (nft `-f` transaction, pf anchor
//!   load, WFP transaction) so there is no instant with a half-installed deny/permit set. When atomic
//!   replacement is impossible the backend must install the deny first.
//! * Everything Cirquora creates carries a fixed, recognisable name (table/anchor/provider/interface
//!   prefix `cirquora`) so `restore` can find and remove it **without any state**.
//! * Kill-switch rules are persistent in the kernel/boot configuration until `disarm`/`restore`.
//! * `verify` and `status` MEASURE the OS (dump the rules, read interfaces/routes/resolvers).
//!
//! Details per OS: `BACKENDS.md`.

use crate::error::{NetdError, Result};
use crate::exec::OpCtx;
use crate::proto::*;
pub use crate::tunfd::TunEndpoint;
use async_trait::async_trait;
use std::sync::Arc;

/// Outcome of a backend step (the engine adds the command log and builds the wire [`OpReport`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpOutcome {
    pub changed: bool,
    pub notes: Vec<String>,
}

impl OpOutcome {
    pub fn changed() -> Self {
        Self {
            changed: true,
            notes: vec![],
        }
    }
    pub fn unchanged() -> Self {
        Self::default()
    }
    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.notes.push(n.into());
        self
    }
}

#[async_trait]
pub trait NetBackend: Send + Sync {
    /// Short stable name: `linux`, `macos`, `windows`, `mock`, `unsupported`.
    fn name(&self) -> &'static str;

    /// Preflight without side effects: privileges, tools present, kernel features. Errors are
    /// `Unsupported`/`Permission` with a message the user can act on.
    async fn capabilities(&self, ctx: &OpCtx) -> Result<Capabilities>;

    /// Install the kill switch in posture `Blocking` (or `Armed` when `plan.permit_tunnel`): permit only
    /// loopback, the TUN interface (when permitted), Cirquora's own egress (`plan.identity`) and
    /// `relay_allowlist`, LAN ranges when exempt, link-level necessities (DHCP/ARP/ND); drop everything
    /// else including UDP, DNS to anything but the TUN and (policy `Block`) all IPv6. Replaces an
    /// existing ruleset atomically. Persistent.
    async fn arm_protection(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> Result<OpOutcome>;

    /// Replace the set of permitted relay endpoints without touching anything else. Atomic.
    async fn update_relay_allowlist(&self, relays: &[RelayAddr], ctx: &OpCtx) -> Result<OpOutcome>;

    /// Posture `Armed` -> `Blocking`: stop permitting the TUN interface. Requires armed rules.
    async fn block(&self, ctx: &OpCtx) -> Result<OpOutcome>;
    /// Posture `Blocking` -> `Armed`: permit the TUN interface again. Requires armed rules.
    async fn unblock(&self, ctx: &OpCtx) -> Result<OpOutcome>;

    /// Create the TUN device (or adopt an existing one of the planned name), addresses, MTU, routes
    /// (default via TUN with the relay/LAN/own-process exceptions, so Tor's own traffic does not loop),
    /// DNS redirection, IPv6 policy. Must not touch the kill-switch rules.
    async fn prepare(&self, plan: &NetPlan, ctx: &OpCtx) -> Result<OpOutcome>;

    /// Remove everything `prepare` did (routes, DNS, TUN), leaving the kill switch exactly as it is.
    async fn teardown(&self, ctx: &OpCtx) -> Result<OpOutcome>;

    /// Remove the kill switch (rules and their boot persistence). The engine guarantees the tunnel is down
    /// (unless `allow_tunnel_up`).
    async fn disarm(&self, ctx: &OpCtx) -> Result<OpOutcome>;

    /// EMERGENCY, stateless: remove every Cirquora rule, route, TUN device and DNS override that can be found
    /// by name, whatever the previous state was. Never fails because something is already gone.
    /// Best effort: collects errors in the report instead of stopping at the first one.
    async fn restore(&self, ctx: &OpCtx) -> Result<RestoreReport>;

    /// Measure everything (see [`ProtectionReport`]). In dry-run return `ProtectionReport::unmeasured()`.
    async fn verify(&self, ctx: &OpCtx) -> Result<ProtectionReport>;

    /// Cheap measured status used by the engine for order checks. In dry-run return a `measured:false` status.
    async fn status(&self, ctx: &OpCtx) -> Result<NetStatus>;

    /// FAIL-CLOSED fallback (additive, default provided): install the most minimal default-deny that can still
    /// be trusted -- loopback and the DHCP/ARP/ND link necessities only, posture `Blocking`, no relays, no LAN,
    /// no engine exemption -- without reading any persisted plan. Used when the boot-time re-arm of the
    /// persisted plan fails (corrupt/rejected/newer state, backend error), so a failed re-arm never leaves the
    /// machine open. The default arms a synthetic [`emergency_plan`]; Linux overrides it with a dedicated,
    /// plan-independent script. Idempotent; replaces whatever Cirquora ruleset exists atomically.
    async fn emergency_block(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        self.arm_protection(&emergency_plan(self.name()), ctx).await
    }

    /// Cheapest possible liveness check of the kill switch (additive, default = `status`): used by the helper's
    /// fast reconcile loop (once per second). Linux overrides it with a single `nft list table`.
    async fn quick_posture(&self, ctx: &OpCtx) -> Result<Posture> {
        Ok(self.status(ctx).await?.posture)
    }

    /// Hand the prepared TUN out of the helper (additive, default `Unsupported`). Unix backends return the
    /// descriptor (the receiver gets it via `SCM_RIGHTS`); Windows returns a packet port served over the data
    /// pipe. The tunnel must have been prepared.
    async fn open_tun(&self, _ctx: &OpCtx) -> Result<TunEndpoint> {
        Err(NetdError::Unsupported(format!(
            "{}: this backend cannot hand over the TUN",
            self.name()
        )))
    }
}

/// UID that exists on no machine (`nobody` is 65534/4294967294 only by convention): used so the synthetic
/// emergency plan satisfies the backends' "plan needs an identity" rule while exempting nobody.
pub const EMERGENCY_NO_ONE_UID: u32 = 4_294_967_294;

/// The plan behind the default [`NetBackend::emergency_block`]: strictest possible, no exemptions.
pub fn emergency_plan(backend: &str) -> ProtectionPlan {
    let tun_name = if backend == "macos" {
        "utun0"
    } else {
        "cirquora0"
    };
    let mut identity = ProcessIdentity {
        uid: Some(EMERGENCY_NO_ONE_UID),
        ..Default::default()
    };
    if backend == "windows" {
        // The Windows backend identifies the engine by application path; the helper's own binary does no
        // networking, so exempting it exempts nothing useful.
        identity = ProcessIdentity {
            app_path: Some(
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.to_str().map(str::to_string))
                    .unwrap_or_else(|| r"C:\Windows\System32\svchost.exe".into()),
            ),
            ..Default::default()
        };
    }
    ProtectionPlan {
        tun_name: tun_name.into(),
        lan_exempt: false,
        lan_ranges: vec![],
        ipv6: cirquora_core::Ipv6Policy::Block,
        relay_allowlist: vec![],
        identity,
        permit_tunnel: false,
    }
}

/// Install-time policy of the helper that shapes the generated rules (from `NetdConfig`, never from the
/// controller's plan).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackendPolicy {
    pub engine_egress: crate::config::EngineEgress,
    pub lan_scope: crate::config::LanScope,
}

pub type SharedBackend = Arc<dyn NetBackend>;

/// Platform selector for the real/dry-run backends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::MacOs)
        } else if cfg!(windows) {
            Some(Self::Windows)
        } else {
            None
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "linux" => Some(Self::Linux),
            "macos" => Some(Self::MacOs),
            "windows" => Some(Self::Windows),
            _ => None,
        }
    }
}

/// Backend for the OS this binary runs on (`UnsupportedBackend` elsewhere).
pub fn platform_backend() -> SharedBackend {
    platform_backend_with_state(None)
}

/// Like [`platform_backend`] with an explicit state directory (`netd.json` `state_dir`, `--state-dir`).
pub fn platform_backend_with_state(state_dir: Option<&str>) -> SharedBackend {
    match Platform::current() {
        Some(p) => backend_for_state(p, state_dir),
        None => Arc::new(UnsupportedBackend::new("this operating system")),
    }
}

/// Backend for an explicit platform with the platform's default state directory. All three are compiled on
/// every OS (command generation is pure), which allows `--dry-run --platform linux` and golden tests on any
/// development machine. Executing a foreign platform's backend for real is refused by the binaries.
pub fn backend_for(p: Platform) -> SharedBackend {
    backend_for_state(p, None)
}

/// [`backend_for`] with an explicit state directory, so the backend and the engine's plan store agree
/// (`cirquora-restore --state-dir`, a non-default `state_dir` in `netd.json`). `None` = platform default.
pub fn backend_for_state(p: Platform, state_dir: Option<&str>) -> SharedBackend {
    backend_for_policy(p, state_dir, BackendPolicy::default())
}

/// [`backend_for_state`] with the helper's install-time [`BackendPolicy`].
pub fn backend_for_policy(
    p: Platform,
    state_dir: Option<&str>,
    policy: BackendPolicy,
) -> SharedBackend {
    match p {
        Platform::Linux => Arc::new(
            match state_dir {
                Some(d) => crate::linux::LinuxBackend::with_state_dir(d),
                None => crate::linux::LinuxBackend::new(),
            }
            .with_policy(policy),
        ),
        Platform::MacOs => {
            let b = crate::macos::MacosBackend::new();
            let b = match state_dir {
                Some(d) => b.with_state_dir(d),
                None => b,
            };
            Arc::new(b.with_platform_tun_provider().with_policy(policy))
        }
        Platform::Windows => match state_dir {
            Some(d) => {
                Arc::new(crate::windows::WindowsBackend::with_default_native(d).with_policy(policy))
            }
            None => Arc::new(crate::windows::WindowsBackend::new().with_policy(policy)),
        },
    }
}

/// [`platform_backend_with_state`] with the helper's install-time policy.
pub fn platform_backend_with_policy(
    state_dir: Option<&str>,
    policy: BackendPolicy,
) -> SharedBackend {
    match Platform::current() {
        Some(p) => backend_for_policy(p, state_dir, policy),
        None => Arc::new(UnsupportedBackend::new("this operating system")),
    }
}

/// Every operation fails with `Unsupported` (never a silent success).
pub struct UnsupportedBackend {
    what: String,
}

impl UnsupportedBackend {
    pub fn new(what: &str) -> Self {
        Self { what: what.into() }
    }
    fn err<T>(&self, op: &str) -> Result<T> {
        Err(NetdError::Unsupported(format!(
            "{op}: whole-system mode backend is not implemented for {}",
            self.what
        )))
    }
}

#[async_trait]
impl NetBackend for UnsupportedBackend {
    fn name(&self) -> &'static str {
        "unsupported"
    }
    async fn capabilities(&self, _: &OpCtx) -> Result<Capabilities> {
        self.err("capabilities")
    }
    async fn arm_protection(&self, _: &ProtectionPlan, _: &OpCtx) -> Result<OpOutcome> {
        self.err("arm_protection")
    }
    async fn update_relay_allowlist(&self, _: &[RelayAddr], _: &OpCtx) -> Result<OpOutcome> {
        self.err("update_relay_allowlist")
    }
    async fn block(&self, _: &OpCtx) -> Result<OpOutcome> {
        self.err("block")
    }
    async fn unblock(&self, _: &OpCtx) -> Result<OpOutcome> {
        self.err("unblock")
    }
    async fn prepare(&self, _: &NetPlan, _: &OpCtx) -> Result<OpOutcome> {
        self.err("prepare")
    }
    async fn teardown(&self, _: &OpCtx) -> Result<OpOutcome> {
        self.err("teardown")
    }
    async fn disarm(&self, _: &OpCtx) -> Result<OpOutcome> {
        self.err("disarm")
    }
    async fn restore(&self, _: &OpCtx) -> Result<RestoreReport> {
        self.err("restore")
    }
    async fn verify(&self, _: &OpCtx) -> Result<ProtectionReport> {
        self.err("verify")
    }
    async fn status(&self, _: &OpCtx) -> Result<NetStatus> {
        self.err("status")
    }
}
