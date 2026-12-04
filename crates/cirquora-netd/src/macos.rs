//! macOS backend (pf anchor kill switch, utun, routes, per-service DNS). See `BACKENDS.md` (contract) and
//! `docs/system-mode-macos.md` (design, what is verified, what is not).
//!
//! VERIFICATION STATUS: compiled, unit-tested against fixtures and a stateful fake of the tools, golden
//! dry-run output. NEVER run against a real pf/utun (the machine it was written on is a work
//! computer). Everything in `verify` that reads `pfctl` output is derived from the man pages.
//!
//! Layout: [`parse`] (tool output parsers), [`pfrules`] (anchor + main ruleset generation), [`cmds`]
//! (command builders), [`state`] (root-owned state files), [`tun`] (the utun seam).

pub mod cmds;
pub mod parse;
pub mod pfrules;
pub mod state;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;
pub mod tun;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub mod utun_sys;

use crate::backend::{NetBackend, OpOutcome};
use crate::cidr::{permitted_lan_supersets, Cidr};
use crate::error::{NetdError, Result};
use crate::exec::{CmdOutput, OpCtx};
use crate::proto::*;
use async_trait::async_trait;
use cirquora_core::Ipv6Policy;
use parse::{NetRoute, PfRule};
use pfrules::*;
use state::{DnsRec, NetState, PfState, RouteRec, StateDir};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tun::{utun_unit, NoTunProvider, TunHandle, TunProvider};

pub struct MacosBackend {
    state: StateDir,
    pf_conf: PathBuf,
    provider: Arc<dyn TunProvider>,
    held: Mutex<Option<TunHandle>>,
    plan: Mutex<Option<ProtectionPlan>>,
    policy: crate::backend::BackendPolicy,
}

impl Default for MacosBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// A measured view of pf (None in dry-run).
struct PfSnap {
    enabled: Option<bool>,
    /// Raw `pfctl -sr` of the main ruleset.
    main_text: String,
    main_ref: bool,
    rules: Vec<PfRule>,
}

fn out_text(o: &CmdOutput) -> String {
    format!("{}\n{}", o.stdout, o.stderr)
}

/// A probe that must succeed (permission and missing-pf problems become actionable errors).
fn must_ok(o: CmdOutput, what: &str) -> Result<CmdOutput> {
    if o.status == 0 {
        return Ok(o);
    }
    let e = o.stderr.trim().to_string();
    if e.contains("Permission denied") || e.contains("Operation not permitted") {
        return Err(NetdError::Permission(format!(
            "{what}: {e} (the helper must run as root)"
        )));
    }
    Err(NetdError::backend(
        what,
        format!("exit status {}: {e}", o.status),
    ))
}

fn posture_of(rules: &[PfRule]) -> Posture {
    let ours = |r: &&PfRule| {
        r.label
            .as_deref()
            .is_some_and(|l| l.starts_with("cirquora:"))
    };
    if !rules.iter().any(|r| ours(&r)) {
        Posture::Disarmed
    } else if rules.iter().any(|r| r.label.as_deref() == Some(L_TUN)) {
        Posture::Armed
    } else {
        Posture::Blocking
    }
}

fn deny_hash(rules: &[PfRule]) -> Option<String> {
    rules
        .iter()
        .rev()
        .find_map(|r| r.label.as_deref().and_then(hash_of_deny_label))
        .map(str::to_string)
}

async fn tol(ctx: &OpCtx, cmd: crate::exec::Cmd, errs: &mut Vec<String>) -> Option<CmdOutput> {
    match ctx.run(cmd.clone()).await {
        Ok(o) => Some(o),
        Err(e) => {
            let head = cmd.render();
            errs.push(format!("{}: {e}", head.lines().next().unwrap_or("")));
            None
        }
    }
}

// ---------------------------------------------------------------------------------------------
// OS specific plan validation
// ---------------------------------------------------------------------------------------------

fn validate_tun_name(n: &str) -> Result<()> {
    utun_unit(n).map(|_| ()).ok_or_else(|| {
        NetdError::invalid(format!(
            "macos: tun_name must be utun<N> (the kernel names utun devices), got {n:?}"
        ))
    })
}

fn validate_protection(plan: &ProtectionPlan) -> Result<()> {
    validate_tun_name(&plan.tun_name)?;
    if plan.identity.uid == Some(0) || plan.identity.gid == Some(0) {
        return Err(NetdError::invalid(
            "macos: identity uid/gid 0 would exempt every root process from the kill switch",
        ));
    }
    if plan.identity.uid.is_none() && plan.identity.gid.is_none() && plan.relay_allowlist.is_empty()
    {
        return Err(NetdError::invalid(
            "macos: plan needs identity.uid/gid (pf `user`/`group`) or a relay allowlist; \
             without either the engine could never reach Tor",
        ));
    }
    Ok(())
}

/// (local, peer, prefix): the utun is point-to-point; the peer is the TUN-subnet address that the userspace
/// stack answers for (the DNS server when it is inside the subnet, else the next free address).
fn derive_p2p(plan: &NetPlan) -> Result<(IpAddr, IpAddr, u8)> {
    let local = plan.tun_addr_v4.addr();
    let IpAddr::V4(l4) = local else {
        return Err(NetdError::invalid("tun_addr_v4 must be IPv4"));
    };
    let prefix = plan.tun_addr_v4.prefix();
    let net = u32::from(match plan.tun_addr_v4.network().addr() {
        IpAddr::V4(a) => a,
        _ => unreachable!(),
    });
    let host_bits = 32 - prefix as u32;
    let size = 1u64 << host_bits;
    let mut cand: Vec<u32> = vec![];
    if let Some(IpAddr::V4(d)) = plan.dns_server {
        cand.push(u32::from(d));
    }
    cand.extend([net + 1, net + 2]);
    let peer = cand
        .into_iter()
        .find(|c| {
            *c != u32::from(l4) && (*c as u64) > net as u64 && (*c as u64) < net as u64 + size - 1
        })
        .ok_or_else(|| NetdError::invalid("no free peer address in the tun subnet"))?;
    Ok((local, IpAddr::V4(peer.into()), prefix))
}

// ---------------------------------------------------------------------------------------------

impl MacosBackend {
    pub fn new() -> Self {
        Self {
            state: StateDir::new(crate::config::default_state_dir()),
            pf_conf: PathBuf::from("/etc/pf.conf"),
            provider: Arc::new(NoTunProvider),
            held: Mutex::new(None),
            plan: Mutex::new(None),
            policy: Default::default(),
        }
    }
    /// Install-time helper policy (`engine_egress`; `lan_scope = on_link` is refused: no connected-route
    /// measurement on macOS yet).
    pub fn with_policy(mut self, p: crate::backend::BackendPolicy) -> Self {
        self.policy = p;
        self
    }
    fn pf_opts(&self) -> PfOpts {
        PfOpts {
            engine_relays_only: self.policy.engine_egress
                == crate::config::EngineEgress::RelaysOnly,
        }
    }
    pub fn with_state_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.state = StateDir::new(dir);
        self
    }
    /// Main ruleset source (default `/etc/pf.conf`); tests point it at a fixture.
    pub fn with_pf_conf(mut self, p: impl Into<PathBuf>) -> Self {
        self.pf_conf = p.into();
        self
    }
    /// Registered by the helper binary (the only place allowed to contain the `unsafe` utun creation).
    pub fn with_tun_provider(mut self, p: Arc<dyn TunProvider>) -> Self {
        self.provider = p;
        self
    }
    /// The real utun creator on macOS (a no-op elsewhere): the helper registers it so `prepare` can create the
    /// device. Compile-verified only; never run on the development machine.
    pub fn with_platform_tun_provider(self) -> Self {
        #[cfg(target_os = "macos")]
        {
            self.with_tun_provider(Arc::new(utun_sys::UtunSys))
        }
        #[cfg(not(target_os = "macos"))]
        {
            self
        }
    }
    /// Hand the live utun (owner of the control socket fd) to the helper server for SCM_RIGHTS transfer.
    /// Dropping the handle destroys the interface.
    pub fn take_tun_handle(&self) -> Option<TunHandle> {
        self.held.lock().unwrap().take()
    }

    fn conf_path(&self) -> PathBuf {
        match self.state.pf() {
            Ok(Some(p)) if !p.pf_conf.is_empty() => PathBuf::from(p.pf_conf),
            _ => self.pf_conf.clone(),
        }
    }
    /// The user's main ruleset text (stock macOS when the file is missing), without any line of ours.
    fn user_main_text(&self) -> String {
        let t =
            std::fs::read_to_string(self.conf_path()).unwrap_or_else(|_| STOCK_PF_CONF.to_string());
        let mut s: String = t
            .lines()
            .filter(|l| l.trim() != MAIN_ANCHOR_LINE)
            .collect::<Vec<_>>()
            .join("\n");
        s.push('\n');
        s
    }

    fn known_plan(&self) -> Option<ProtectionPlan> {
        if let Some(p) = self.plan.lock().unwrap().clone() {
            return Some(p);
        }
        self.state.plan().ok().flatten()
    }
    fn remember_plan(&self, p: &ProtectionPlan, dry: bool) -> Result<()> {
        *self.plan.lock().unwrap() = Some(p.clone());
        if !dry {
            self.state.put_plan(p)?;
        }
        Ok(())
    }

    async fn pf_snapshot(&self, ctx: &OpCtx, verbose: bool) -> Result<Option<PfSnap>> {
        let si = ctx.probe(cmds::pf_info()).await?;
        let main = ctx.probe(cmds::pf_main_rules()).await?;
        let anc = ctx.probe(cmds::pf_anchor_rules(verbose)).await?;
        if ctx.is_dry_run() {
            return Ok(None);
        }
        let si = must_ok(si, "pfctl -si")?;
        let main = must_ok(main, "pfctl -sr")?;
        let anc = must_ok(anc, "pfctl -a com.cirquora -sr")?;
        Ok(Some(PfSnap {
            enabled: parse::parse_pf_enabled(&out_text(&si)),
            main_ref: parse::main_references_anchor(&main.stdout, ANCHOR),
            main_text: main.stdout.clone(),
            rules: parse::parse_anchor_rules(&anc.stdout),
        }))
    }

    /// Re-render and atomically load the anchor for `plan` (check first with `-n`).
    async fn load_anchor(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> Result<()> {
        let script = render_anchor_with(plan, self.pf_opts());
        ctx.run(cmds::anchor_check(&script)).await?;
        ctx.run(cmds::anchor_load(&script)).await?;
        Ok(())
    }

    /// `block` / `unblock`: the only difference is the tunnel permit.
    async fn set_tunnel_permit(&self, permit: bool, ctx: &OpCtx) -> Result<OpOutcome> {
        let dry = ctx.is_dry_run();
        let snap = self.pf_snapshot(ctx, true).await?;
        if let Some(s) = &snap {
            if posture_of(&s.rules) == Posture::Disarmed {
                return Err(NetdError::Order("protection is not armed".into()));
            }
        }
        let Some(mut plan) = self.known_plan() else {
            if dry {
                let script = "# rules re-rendered from the persisted plan at run time\n";
                ctx.run(cmds::anchor_check(script)).await?;
                ctx.run(cmds::anchor_load(script)).await?;
                return Ok(OpOutcome::changed());
            }
            return Err(NetdError::Order(
                "no protection plan is known (arm_protection was not run by this helper)".into(),
            ));
        };
        plan.permit_tunnel = permit;
        if let Some(s) = &snap {
            if deny_hash(&s.rules).as_deref()
                == Some(expected_hash_with(&plan, self.pf_opts()).as_str())
            {
                return Ok(OpOutcome::unchanged().note("anchor already in the requested posture"));
            }
        }
        self.remember_plan(&plan, dry)?;
        self.load_anchor(&plan, ctx).await?;
        Ok(OpOutcome::changed())
    }

    // ---- tunnel undo shared by teardown and restore --------------------------------------------

    async fn undo_tunnel(
        &self,
        ctx: &OpCtx,
        removed: &mut Vec<String>,
        errs: &mut Vec<String>,
    ) -> bool {
        let dry = ctx.is_dry_run();
        let st = match self.state.net() {
            Ok(s) => s,
            Err(e) => {
                errs.push(e.to_string());
                None
            }
        };
        let marker = self.state.tun_marker().ok().flatten();
        let Some(tun) = st.as_ref().map(|s| s.tun.clone()).or(marker) else {
            return false;
        };
        let mut keep_state = false;
        let st = st.unwrap_or_else(|| NetState {
            tun: tun.clone(),
            ..Default::default()
        });
        // 1. DNS (reverse of prepare: DNS last)
        if let Some(recs) = &st.dns {
            for r in recs {
                if !cmds::safe_service_name(&r.service) {
                    continue;
                }
                if tol(ctx, cmds::set_dns(&r.service, &r.servers), errs)
                    .await
                    .is_some()
                {
                    removed.push(format!("dns override on network service '{}'", r.service));
                } else {
                    keep_state = true;
                }
            }
            if !recs.is_empty() {
                for c in cmds::flush_dns_cache() {
                    let _ = tol(ctx, c, errs).await;
                }
            }
        }
        // 2. routes, newest first
        for r in st.routes.iter().rev() {
            if tol(ctx, cmds::route_delete(r), errs).await.is_some() {
                removed.push(format!(
                    "route {} {}",
                    r.dest,
                    r.gateway.as_deref().or(r.iface.as_deref()).unwrap_or("")
                ));
            }
        }
        // 3. leftovers on our interface (state lost or partial)
        if !dry {
            for fam in ["inet", "inet6"] {
                if let Some(o) = tol(ctx, cmds::netstat(fam), errs).await {
                    for nr in parse::parse_netstat(&o.stdout) {
                        if nr.netif == tun && nr.flags.contains('S') && nr.flags.contains('G') {
                            let rec = RouteRec {
                                family: fam.into(),
                                kind: if nr.prefix == if fam == "inet" { 32 } else { 128 } {
                                    "host"
                                } else {
                                    "net"
                                }
                                .into(),
                                dest: format!("{}/{}", nr.dest, nr.prefix),
                                gateway: Some(nr.gateway.clone()),
                                iface: None,
                            };
                            if tol(ctx, cmds::route_delete(&rec), errs).await.is_some() {
                                removed.push(format!("route {} (left on {tun})", rec.dest));
                            }
                        }
                    }
                }
            }
        } else {
            let _ = ctx.probe(cmds::netstat("inet")).await;
        }
        // 4. the device
        if !st.local4.is_empty() {
            let _ = tol(ctx, cmds::ifconfig_del_v4(&tun, &st.local4), errs).await;
        }
        if let Some(a) = &st.local6 {
            let _ = tol(ctx, cmds::ifconfig_del_v6(&tun, a), errs).await;
        }
        if tol(ctx, cmds::ifconfig_down(&tun), errs).await.is_some() {
            removed.push(format!("interface {tun} (down, addresses removed)"));
        }
        if !dry {
            if let Some(h) = self.held.lock().unwrap().take() {
                drop(h); // closes the control socket: the kernel destroys utun
                removed.push(format!("utun device {tun} (descriptor closed)"));
            }
        }
        // 5. state
        if !dry {
            if keep_state {
                errs.push("net.json kept for a retry (some steps failed)".into());
            } else if let Err(e) = self.state.clear_net() {
                errs.push(e.to_string());
            }
        }
        true
    }
}

#[async_trait]
impl NetBackend for MacosBackend {
    fn name(&self) -> &'static str {
        "macos"
    }

    async fn capabilities(&self, ctx: &OpCtx) -> Result<Capabilities> {
        let id = ctx.probe(crate::exec::Cmd::new("id", ["-u"])).await?;
        let si = ctx.probe(cmds::pf_info()).await?;
        let ver = ctx
            .probe(crate::exec::Cmd::new("sw_vers", ["-productVersion"]))
            .await?;
        let svc = ctx.probe(cmds::list_services()).await?;
        let mut notes = vec![];
        if ctx.is_dry_run() {
            notes.push("dry-run: nothing was measured".to_string());
            return Ok(Capabilities {
                backend: "macos".into(),
                notes,
                ..Default::default()
            });
        }
        if id.stdout.trim() != "0" {
            return Err(NetdError::Permission(
                "the macOS backend must run as root (launchd daemon)".into(),
            ));
        }
        must_ok(si, "pfctl -si")?;
        must_ok(svc, "networksetup -listallnetworkservices")?;
        notes.push(format!("macOS {}", ver.stdout.trim()));
        let persistent =
            std::path::Path::new("/Library/LaunchDaemons/dev.cirquora.netd.plist").exists();
        if !persistent {
            notes.push("launchd daemon dev.cirquora.netd is not installed: the kill switch will not survive a reboot".into());
        }
        let can_tun = self.provider.available() || self.held.lock().unwrap().is_some();
        if !can_tun {
            notes.push("no utun provider registered: a utun device cannot be created".into());
        }
        Ok(Capabilities {
            backend: "macos".into(),
            can_arm: true,
            can_tun,
            persistent_rules: persistent,
            notes,
        })
    }

    async fn arm_protection(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        validate_protection(plan)?;
        if plan.lan_exempt && self.policy.lan_scope == crate::config::LanScope::OnLink {
            return Err(NetdError::Unsupported(
                "macos: lan_scope = on_link is not implemented (no connected-route measurement); set lan_scope = ranges"
                    .into(),
            ));
        }
        let dry = ctx.is_dry_run();
        let anchor = render_anchor_with(plan, self.pf_opts());
        let want_hash = expected_hash_with(plan, self.pf_opts());
        let main = compose_main(&self.user_main_text());
        // Write-ahead: if we crash after loading, block/update/restore know what was installed.
        self.remember_plan(plan, dry)?;

        let snap = self.pf_snapshot(ctx, true).await?;
        let pfst = if dry { None } else { self.state.pf()? };
        let fresh = snap
            .as_ref()
            .is_none_or(|s| posture_of(&s.rules) == Posture::Disarmed);
        let main_ref = snap.as_ref().is_some_and(|s| s.main_ref);
        let enabled = snap.as_ref().and_then(|s| s.enabled);
        let same = snap
            .as_ref()
            .is_some_and(|s| deny_hash(&s.rules).as_deref() == Some(want_hash.as_str()));
        let have_token = pfst.as_ref().is_some_and(|p| p.token.is_some());
        if same && main_ref && enabled == Some(true) && have_token {
            return Ok(
                OpOutcome::unchanged().note("kill switch already installed, identical, pf enabled")
            );
        }

        let mut notes = vec![];
        // 0. never drop anchors that a system service inserted into the running main ruleset
        if let (Some(s), false) = (&snap, main_ref) {
            let lost = unexplained_anchors(&s.main_text, &main);
            if !lost.is_empty() {
                return Err(NetdError::backend(
                    "pfctl",
                    format!(
                        "the running main pf ruleset references anchors that {} does not ({}); loading it would \
                         drop them (a system service added them at run time). Stop that service or add the anchors \
                         to the file, then retry. Nothing was changed.",
                        self.conf_path().display(),
                        lost.join(", ")
                    ),
                ));
            }
        }
        // 1. parse-only checks: nothing has been touched if the generated rules are rejected
        ctx.run(cmds::anchor_check(&anchor)).await?;
        if !main_ref {
            ctx.run(cmds::main_check(&main)).await?;
        }
        // 2. take (or keep) an enable reference
        let need_enable = !have_token || enabled != Some(true);
        let mut token = pfst.as_ref().and_then(|p| p.token);
        if need_enable {
            if let (Some(old), Some(false)) = (token, enabled) {
                ctx.run(cmds::pf_release(&old.to_string())).await?;
            }
            let o = ctx.run(cmds::pf_enable()).await?;
            token = parse::parse_pf_token(&out_text(&o));
            if token.is_none() && !dry {
                notes.push(
                    "pfctl -E printed no token: pf stays enabled after disarm until `pfctl -d` or reboot".into(),
                );
            }
            if !dry {
                self.state.put_pf(&PfState {
                    token,
                    pf_conf: self.conf_path().to_string_lossy().into_owned(),
                    was_enabled: pfst.as_ref().and_then(|p| p.was_enabled).or(enabled),
                })?;
            }
        }
        // 3. atomic anchor load, then reference it from the main ruleset
        ctx.run(cmds::anchor_load(&anchor)).await?;
        if !main_ref {
            ctx.run(cmds::main_load(&main)).await?;
        }
        // 4. states created before the rules (by the user's own pf rules) would bypass them
        if fresh {
            ctx.run(cmds::pf_flush_states()).await?;
        }
        Ok(OpOutcome {
            changed: true,
            notes,
        })
    }

    async fn update_relay_allowlist(&self, relays: &[RelayAddr], ctx: &OpCtx) -> Result<OpOutcome> {
        let dry = ctx.is_dry_run();
        let snap = self.pf_snapshot(ctx, true).await?;
        if let Some(s) = &snap {
            if posture_of(&s.rules) == Posture::Disarmed {
                return Err(NetdError::Order("protection is not armed".into()));
            }
        }
        let Some(mut plan) = self.known_plan() else {
            return Err(NetdError::Order("no protection plan is known".into()));
        };
        plan.relay_allowlist = relays.to_vec();
        validate_protection(&plan)?;
        let mut changed = false;
        let same = snap.as_ref().is_some_and(|s| {
            deny_hash(&s.rules).as_deref()
                == Some(expected_hash_with(&plan, self.pf_opts()).as_str())
        });
        if !same {
            self.remember_plan(&plan, dry)?;
            self.load_anchor(&plan, ctx).await?;
            changed = true;
        }
        // exception routes for the new relays (so that Tor's own egress stays out of the tun)
        if let Some(mut st) = self.state.net()? {
            if st.default_via_tun {
                changed |= self.sync_relay_routes(&mut st, relays, None, ctx).await?;
                if !dry {
                    self.state.put_net(&st)?;
                }
            }
        }
        Ok(if changed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        })
    }

    async fn block(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        self.set_tunnel_permit(false, ctx).await
    }

    async fn unblock(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        self.set_tunnel_permit(true, ctx).await
    }

    async fn prepare(&self, plan: &NetPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        validate_tun_name(&plan.tun_name)?;
        let dry = ctx.is_dry_run();
        let (local, peer, prefix) = derive_p2p(plan)?;
        let mut notes = vec![];
        let mut changed = false;
        let mut st = self.state.net()?.unwrap_or_default();
        st.tun = plan.tun_name.clone();
        st.local4 = local.to_string();
        st.peer4 = peer.to_string();
        st.prefix4 = prefix;
        st.local6 = plan.tun_addr_v6.map(|c| c.addr().to_string());
        st.prefix6 = plan.tun_addr_v6.map(|c| c.prefix());
        st.mtu = plan.mtu;
        st.default_via_tun = plan.default_route_via_tun;
        st.ipv6_route = plan.ipv6 == Ipv6Policy::Route;
        st.dns_server = plan
            .dns_server
            .filter(|_| plan.dns_redirect)
            .map(|d| d.to_string());
        if !dry {
            self.state.put_net(&st)?; // write-ahead: restore can undo a half-applied prepare
        }

        // 1. TUN
        let cur = ctx.probe(cmds::ifconfig_show(&plan.tun_name)).await?;
        let info = if dry {
            None
        } else {
            parse::parse_ifconfig(&out_text(&cur))
        };
        if info.is_none() {
            let unit = utun_unit(&plan.tun_name).expect("validated");
            if dry {
                notes.push(format!(
                    "would create {} via the utun control socket (PF_SYSTEM, com.apple.net.utun_control, unit {})",
                    plan.tun_name,
                    unit + 1
                ));
            } else {
                let h = self.provider.create(unit)?;
                if h.name != plan.tun_name {
                    return Err(NetdError::backend(
                        "utun",
                        format!("kernel created {} instead of {}", h.name, plan.tun_name),
                    ));
                }
                *self.held.lock().unwrap() = Some(h);
            }
            changed = true;
        }
        // 2. addresses, MTU, up
        let want4 = (
            local.to_string().parse::<std::net::Ipv4Addr>().ok(),
            peer.to_string().parse::<std::net::Ipv4Addr>().ok(),
            prefix,
        );
        let addr_ok = info.as_ref().is_some_and(|i| {
            i.up && i.mtu == Some(plan.mtu as u32)
                && i.inet
                    .iter()
                    .any(|(a, p, pf)| Some(*a) == want4.0 && *p == want4.1 && *pf == want4.2)
        });
        if !addr_ok {
            ctx.run(cmds::ifconfig_set_v4(
                &plan.tun_name,
                &local.to_string(),
                &peer.to_string(),
                prefix,
                plan.mtu,
            ))
            .await?;
            changed = true;
        }
        if let Some(c6) = plan.tun_addr_v6 {
            let have = info.as_ref().is_some_and(|i| {
                i.inet6
                    .iter()
                    .any(|(a, p)| IpAddr::V6(*a) == c6.addr() && *p == c6.prefix())
            });
            if !have {
                ctx.run(cmds::ifconfig_set_v6(
                    &plan.tun_name,
                    &c6.addr().to_string(),
                    c6.prefix(),
                ))
                .await?;
                changed = true;
            }
        }
        // 3. original gateway, exception routes, default route
        if plan.default_route_via_tun {
            changed |= self.install_routes(plan, &mut st, ctx).await?;
        }
        // 4. DNS
        if plan.dns_redirect {
            changed |= self.install_dns(plan, &mut st, ctx).await?;
        }
        if !dry {
            self.state.put_net(&st)?;
        }
        Ok(OpOutcome { changed, notes })
    }

    async fn teardown(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        let (mut removed, mut errs) = (vec![], vec![]);
        let touched = self.undo_tunnel(ctx, &mut removed, &mut errs).await;
        if !errs.is_empty() {
            return Err(NetdError::backend("teardown", errs.join("; ")));
        }
        let mut o = if touched {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        };
        o.notes = removed;
        Ok(o)
    }

    async fn disarm(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        let dry = ctx.is_dry_run();
        let snap = self.pf_snapshot(ctx, false).await?;
        let pfst = if dry { None } else { self.state.pf()? };
        if let Some(s) = &snap {
            if s.rules.is_empty() && !s.main_ref && pfst.is_none() {
                let _ = self.state.clear_plan();
                *self.plan.lock().unwrap() = None;
                return Ok(OpOutcome::unchanged().note("no kill switch installed"));
            }
        }
        let main_ref = snap.as_ref().is_none_or(|s| s.main_ref);
        if main_ref {
            ctx.run(cmds::main_load(&self.user_main_text())).await?;
        }
        ctx.run(cmds::anchor_flush()).await?;
        match (&pfst, dry) {
            (Some(PfState { token: Some(t), .. }), _) => {
                ctx.run(cmds::pf_release(&t.to_string())).await?;
            }
            (None, true) => {
                ctx.run(cmds::pf_release("<pf-enable-token>")).await?;
            }
            _ => {}
        }
        if !dry {
            self.state.clear_pf()?;
            self.state.clear_plan()?;
            *self.plan.lock().unwrap() = None;
        }
        Ok(OpOutcome::changed())
    }

    async fn open_tun(&self, ctx: &OpCtx) -> Result<crate::tunfd::TunEndpoint> {
        if ctx.is_dry_run() {
            return Err(NetdError::Unsupported(
                "dry-run: no TUN to hand over".into(),
            ));
        }
        #[cfg(unix)]
        {
            let g = self.held.lock().unwrap();
            let h = g.as_ref().ok_or_else(|| {
                NetdError::Order(
                    "no utun is held by this helper: run prepare first (or the helper restarted)"
                        .into(),
                )
            })?;
            let fd = h
                .keepalive
                .downcast_ref::<std::os::fd::OwnedFd>()
                .ok_or_else(|| {
                    NetdError::Unsupported(
                        "the registered TunProvider does not keep a descriptor".into(),
                    )
                })?
                .try_clone()?;
            // The helper keeps its own copy so `teardown` can still close it; the interface lives until the
            // last copy (the daemon's) is closed.
            Ok(crate::tunfd::TunEndpoint::Fd {
                fd,
                framing: crate::proto::TunFraming::Utun,
                name: h.name.clone(),
            })
        }
        #[cfg(not(unix))]
        {
            Err(NetdError::Unsupported(
                "macos backend on a non-unix host".into(),
            ))
        }
    }

    async fn restore(&self, ctx: &OpCtx) -> Result<RestoreReport> {
        let dry = ctx.is_dry_run();
        let (mut removed, mut errs) = (vec![], vec![]);
        // tunnel first (nothing can leak while the rules still stand), rules last
        self.undo_tunnel(ctx, &mut removed, &mut errs).await;
        // pf
        let mut had_rules = true;
        let mut main_ref = true;
        let mut pf_errs = 0;
        if !dry {
            match self.pf_snapshot(ctx, false).await {
                Ok(Some(s)) => {
                    had_rules = !s.rules.is_empty();
                    main_ref = s.main_ref;
                }
                Ok(None) => {}
                Err(e) => {
                    errs.push(e.to_string());
                    pf_errs += 1;
                }
            }
        } else {
            let _ = self.pf_snapshot(ctx, false).await;
        }
        if main_ref {
            if tol(ctx, cmds::main_load(&self.user_main_text()), &mut errs)
                .await
                .is_some()
            {
                removed.push("reference to anchor com.cirquora in the main pf ruleset".into());
            } else {
                pf_errs += 1;
            }
        }
        if tol(ctx, cmds::anchor_flush(), &mut errs).await.is_some() {
            if had_rules {
                removed.push("pf anchor com.cirquora (rules)".into());
            }
        } else {
            pf_errs += 1;
        }
        match self.state.pf() {
            Ok(Some(p)) => {
                if let Some(t) = p.token {
                    if tol(ctx, cmds::pf_release(&t.to_string()), &mut errs)
                        .await
                        .is_some()
                    {
                        removed.push(format!("pf enable reference (token {t})"));
                    } else {
                        pf_errs += 1;
                    }
                }
            }
            Ok(None) => {}
            Err(e) => errs.push(e.to_string()),
        }
        if !dry && pf_errs == 0 {
            let _ = self.state.clear_pf();
            let _ = self.state.clear_plan();
            *self.plan.lock().unwrap() = None;
        }
        Ok(RestoreReport {
            dry_run: dry,
            already_clean: removed.is_empty() && errs.is_empty(),
            removed,
            errors: errs,
            commands: vec![],
        })
    }

    async fn verify(&self, ctx: &OpCtx) -> Result<ProtectionReport> {
        let dry = ctx.is_dry_run();
        let snap = self.pf_snapshot(ctx, true).await?;
        let st = self.state.net()?;
        if dry {
            if let Some(st) = &st {
                let _ = ctx.probe(cmds::ifconfig_show(&st.tun)).await;
                let _ = ctx.probe(cmds::netstat("inet")).await;
                if st.dns_server.is_some() {
                    let _ = ctx.probe(cmds::scutil_dns()).await;
                }
            }
            return Ok(ProtectionReport::unmeasured());
        }
        let snap = snap.expect("measured");
        let plan = self.known_plan();
        let mut rep = ProtectionReport::unmeasured();
        rep.measured = true;
        rep.posture = posture_of(&snap.rules);
        rep.rules_present = rep.posture != Posture::Disarmed;
        rep.rules_active = rep.rules_present && snap.enabled == Some(true) && snap.main_ref;
        let mut leaks: Vec<LeakFinding> = vec![];
        let mut leak = |kind, detail: String| leaks.push(LeakFinding { kind, detail });

        let last = snap.rules.last();
        rep.default_deny = last.is_some_and(|r| {
            r.action == "block"
                && r.out
                && r.quick
                && r.matches_all
                && r.label
                    .as_deref()
                    .is_some_and(|l| l.starts_with(DENY_PREFIX))
        });
        let lab = |r: &PfRule| r.label.clone().unwrap_or_default();
        let udp = snap.rules.iter().find(|r| lab(r) == L_UDP);
        rep.udp_blocked = udp.is_some_and(|r| r.action == "block" && r.quick);
        rep.blocked_udp_packets = udp.and_then(|r| r.packets);
        rep.ipv6_blocked = snap
            .rules
            .iter()
            .any(|r| lab(r) == L_V6 && r.action == "block" && r.quick && r.inet6);
        let relays: Vec<&PfRule> = snap.rules.iter().filter(|r| lab(r) == L_RELAY).collect();
        rep.relay_rules = relays.len() as u32;

        if rep.rules_present && !rep.default_deny {
            leak(
                LeakKind::RuleMissing,
                "default-deny rule is missing or is not last".into(),
            );
        }
        if rep.rules_present && snap.enabled != Some(true) {
            leak(
                LeakKind::RuleMissing,
                "pf is disabled: the rules are loaded but not in effect".into(),
            );
        }
        if rep.rules_present && !snap.main_ref {
            leak(
                LeakKind::RuleMissing,
                "the main ruleset does not reference anchor com.cirquora".into(),
            );
        }
        let supers = permitted_lan_supersets();
        for r in snap.rules.iter().filter(|r| r.action == "pass") {
            let l = lab(r);
            if !PERMIT_LABELS.contains(&l.as_str()) {
                leak(
                    LeakKind::DirectTcp,
                    format!("permit rule without a known label: {}", r.raw),
                );
            } else if l == L_LAN {
                let ok = r
                    .to_addr
                    .as_deref()
                    .and_then(|a| a.parse::<Cidr>().ok())
                    .is_some_and(|c| supers.iter().any(|s| c.is_subnet_of(s)));
                if !ok {
                    leak(
                        LeakKind::DirectTcp,
                        format!("LAN permit outside the private ranges: {}", r.raw),
                    );
                }
            } else if l == L_TUN || l == L_TUN_DNS {
                if let Some(p) = &plan {
                    if r.iface.as_deref() != Some(p.tun_name.as_str()) {
                        leak(
                            LeakKind::Other,
                            format!("tunnel permit on an unplanned interface: {}", r.raw),
                        );
                    }
                }
            }
        }
        if let Some(p) = &plan {
            let want: Vec<(String, u16)> = {
                let mut v: Vec<_> = p
                    .relay_allowlist
                    .iter()
                    .map(|r| (r.ip.to_string(), r.port))
                    .collect();
                v.sort();
                v.dedup();
                v
            };
            for r in &relays {
                let got = (
                    r.to_addr.clone().unwrap_or_default(),
                    r.to_port.unwrap_or(0),
                );
                if !want.contains(&got) {
                    leak(
                        LeakKind::DirectTcp,
                        format!("relay permit not in the plan: {}", r.raw),
                    );
                }
            }
            if rep.relay_rules as usize != want.len() {
                leak(
                    LeakKind::RuleMissing,
                    format!(
                        "{} relay rules installed, {} planned",
                        rep.relay_rules,
                        want.len()
                    ),
                );
            }
            if let Some(r) = snap.rules.iter().find(|r| lab(r) == L_ENGINE) {
                if r.user.is_some() && r.user != p.identity.uid
                    || r.group.is_some() && r.group != p.identity.gid
                {
                    leak(
                        LeakKind::DirectTcp,
                        format!(
                            "engine permit does not match the planned identity: {}",
                            r.raw
                        ),
                    );
                }
            }
            if rep.rules_present {
                let have: Vec<String> = snap.rules.iter().map(lab).collect();
                if have != label_sequence(&render_anchor_with(p, self.pf_opts())) {
                    leak(
                        LeakKind::RuleMissing,
                        "installed rule sequence differs from the planned ruleset (rule added, removed or reordered)"
                            .into(),
                    );
                }
            }
            if p.ipv6 == Ipv6Policy::Block && rep.rules_present && !rep.ipv6_blocked {
                leak(
                    LeakKind::Ipv6,
                    "IPv6 policy is block but the v6 drop rule is missing".into(),
                );
            }
        }

        // tunnel part
        if let Some(st) = &st {
            let ifc = ctx.probe(cmds::ifconfig_show(&st.tun)).await?;
            if let Some(i) = parse::parse_ifconfig(&out_text(&ifc)) {
                let a4 = st.local4.parse().ok();
                let v4 = i
                    .inet
                    .iter()
                    .any(|(a, _, p)| Some(IpAddr::V4(*a)) == a4 && *p == st.prefix4);
                let v6 = match (&st.local6, st.prefix6) {
                    (Some(a), Some(p)) => i
                        .inet6
                        .iter()
                        .any(|(x, pp)| IpAddr::V6(*x).to_string() == *a && *pp == p),
                    _ => true,
                };
                rep.tun_up = i.up && i.running && v4 && v6;
            }
            let ns = must_ok(
                ctx.probe(cmds::netstat("inet")).await?,
                "netstat -rn -f inet",
            )?;
            let routes = parse::parse_netstat(&ns.stdout);
            let (ok, extra) = check_routes(st, &routes);
            rep.routes_ok = st.default_via_tun && ok;
            for d in extra {
                leak(LeakKind::RouteBypass, d);
            }
            if let Some(dns) = &st.dns_server {
                let sc = must_ok(ctx.probe(cmds::scutil_dns()).await?, "scutil --dns")?;
                let cfg = parse::parse_scutil_dns(&sc.stdout);
                let want: Option<IpAddr> = dns.parse().ok();
                let ns: Vec<IpAddr> = cfg
                    .primary
                    .iter()
                    .flat_map(|r| r.nameservers.clone())
                    .collect();
                rep.dns_ok = !ns.is_empty() && ns.iter().all(|n| Some(*n) == want);
                for n in ns.iter().filter(|n| Some(**n) != want) {
                    leak(
                        LeakKind::Dns,
                        format!("system resolver {n} is not the Cirquora resolver"),
                    );
                }
            }
        }
        rep.leaks = leaks;
        Ok(rep)
    }

    async fn status(&self, ctx: &OpCtx) -> Result<NetStatus> {
        let dry = ctx.is_dry_run();
        let snap = self.pf_snapshot(ctx, false).await?;
        let st = self.state.net()?;
        let tun_name = st
            .as_ref()
            .map(|s| s.tun.clone())
            .or(self.state.tun_marker()?);
        let mut s = NetStatus {
            backend: "macos".into(),
            dry_run: dry,
            measured: !dry,
            posture: Posture::Disarmed,
            tun_up: false,
            tun_name: tun_name.clone(),
            routes_installed: false,
            dns_installed: false,
            relay_rules: 0,
        };
        if dry {
            return Ok(s);
        }
        let snap = snap.expect("measured");
        s.posture = posture_of(&snap.rules);
        s.relay_rules = snap
            .rules
            .iter()
            .filter(|r| r.label.as_deref() == Some(L_RELAY))
            .count() as u32;
        if let Some(t) = &tun_name {
            let ifc = ctx.probe(cmds::ifconfig_show(t)).await?;
            s.tun_up = parse::parse_ifconfig(&out_text(&ifc)).is_some_and(|i| i.up);
        }
        if let Some(st) = &st {
            let ns = must_ok(
                ctx.probe(cmds::netstat("inet")).await?,
                "netstat -rn -f inet",
            )?;
            let routes = parse::parse_netstat(&ns.stdout);
            s.routes_installed = routes
                .iter()
                .any(|r| r.netif == st.tun && r.flags.contains('S') && r.flags.contains('G'));
            if st.dns_server.is_some() {
                let sc = must_ok(ctx.probe(cmds::scutil_dns()).await?, "scutil --dns")?;
                let cfg = parse::parse_scutil_dns(&sc.stdout);
                let want: Option<IpAddr> = st.dns_server.as_deref().and_then(|d| d.parse().ok());
                s.dns_installed = cfg
                    .primary
                    .iter()
                    .flat_map(|r| &r.nameservers)
                    .any(|n| Some(*n) == want);
            }
        }
        Ok(s)
    }
}

/// Are the planned routes present (halves via the tun, exceptions via a physical interface)? Also returns
/// descriptions of bypass routes (static gateway routes to public destinations that are not ours).
fn check_routes(st: &NetState, routes: &[NetRoute]) -> (bool, Vec<String>) {
    let mut ok = true;
    for rec in &st.routes {
        let present = routes.iter().any(|r| {
            let want = parse::norm_dest(&rec.dest).or_else(|| {
                let d = if rec.family == "inet6" {
                    format!("{}/128", rec.dest)
                } else {
                    format!("{}/32", rec.dest)
                };
                parse::norm_dest(&d)
            });
            want == Some((r.dest, r.prefix))
                && match (&rec.gateway, &rec.iface) {
                    (Some(g), _) => r.gateway == *g,
                    (None, Some(i)) => r.netif == *i,
                    _ => true,
                }
        });
        if !present {
            ok = false;
        }
    }
    let mut extra = vec![];
    let ours: Vec<(IpAddr, u8)> = st
        .routes
        .iter()
        .filter_map(|r| {
            parse::norm_dest(&r.dest).or_else(|| parse::norm_dest(&format!("{}/32", r.dest)))
        })
        .collect();
    let supers = permitted_lan_supersets();
    for r in routes {
        if r.prefix == 0 || r.netif == st.tun || r.netif.starts_with("lo") {
            continue;
        }
        if !(r.flags.contains('S') && r.flags.contains('G')) || r.gateway.starts_with("link#") {
            continue;
        }
        if ours.contains(&(r.dest, r.prefix)) {
            continue;
        }
        let private = Cidr::new(r.dest, r.prefix)
            .map(|c| {
                supers.iter().any(|s| c.is_subnet_of(s))
                    || c.is_subnet_of(&"127.0.0.0/8".parse().unwrap())
            })
            .unwrap_or(true);
        if !private {
            extra.push(format!(
                "route {}/{} via {} on {} bypasses the tunnel",
                r.dest, r.prefix, r.gateway, r.netif
            ));
        }
    }
    (ok, extra)
}

impl MacosBackend {
    /// Make the relay exception routes match `relays` (host routes via the ORIGINAL gateway, so Tor's own
    /// egress stays out of the tunnel). The record in `st` is written BEFORE any route is added; presence is
    /// judged from the measured table `existing` (empty in dry-run), so a crash between the two converges.
    async fn sync_relay_routes(
        &self,
        st: &mut NetState,
        relays: &[RelayAddr],
        existing: Option<&[NetRoute]>,
        ctx: &OpCtx,
    ) -> Result<bool> {
        let dry = ctx.is_dry_run();
        let existing_probe;
        let existing = match existing {
            Some(e) => e,
            None => {
                let o = ctx.probe(cmds::netstat("inet")).await?;
                existing_probe = if dry {
                    vec![]
                } else {
                    parse::parse_netstat(&must_ok(o, "netstat -rn -f inet")?.stdout)
                };
                &existing_probe
            }
        };
        let want: Vec<String> = {
            let mut v: Vec<String> = relays
                .iter()
                .filter(|r| r.ip.is_ipv4() || st.ipv6_route)
                .map(|r| r.ip.to_string())
                .collect();
            v.sort();
            v.dedup();
            v
        };
        let mut changed = false;
        for old in st.relay_routes.clone() {
            if !want.contains(&old) {
                if let Some(pos) = st
                    .routes
                    .iter()
                    .position(|r| r.kind == "host" && r.dest == old)
                {
                    let rec = st.routes.remove(pos);
                    st.relay_routes.retain(|x| *x != old);
                    if !dry {
                        self.state.put_net(st)?;
                    }
                    ctx.run(cmds::route_delete(&rec)).await?;
                    changed = true;
                }
            }
        }
        let mut add: Vec<(RouteRec, bool)> = vec![];
        for ip in &want {
            let v6 = ip.contains(':');
            let (gw, ifc) = if v6 {
                (&st.orig_gw6, &st.orig_if6)
            } else {
                (&st.orig_gw4, &st.orig_if4)
            };
            let rec = RouteRec {
                family: if v6 { "inet6" } else { "inet" }.into(),
                kind: "host".into(),
                dest: ip.clone(),
                gateway: gw.clone(),
                iface: if gw.is_some() { None } else { ifc.clone() },
            };
            let parsed = parse::norm_dest(&format!("{ip}/{}", if v6 { 128 } else { 32 }));
            let found = existing.iter().find(|r| Some((r.dest, r.prefix)) == parsed);
            match found {
                Some(r) if rec.gateway.as_deref().is_none_or(|g| r.gateway == g) => {}
                Some(_) => add.push((rec, true)),
                None => add.push((rec, false)),
            }
        }
        for (rec, _) in &add {
            if !st
                .routes
                .iter()
                .any(|r| r.kind == "host" && r.dest == rec.dest)
            {
                st.routes.push(rec.clone());
            }
            if !st.relay_routes.contains(&rec.dest) {
                st.relay_routes.push(rec.dest.clone());
            }
        }
        if !dry && !add.is_empty() {
            self.state.put_net(st)?;
        }
        for (rec, exists) in &add {
            ctx.run(if *exists {
                cmds::route_change(rec)
            } else {
                cmds::route_add(rec)
            })
            .await?;
            changed = true;
        }
        Ok(changed)
    }

    async fn install_routes(&self, plan: &NetPlan, st: &mut NetState, ctx: &OpCtx) -> Result<bool> {
        let dry = ctx.is_dry_run();
        let mut changed = false;
        // original gateways (kept across re-prepares: after the halves exist `route get default` would
        // answer with the tunnel's gateway only if they cover `default`, but be explicit)
        if st.orig_gw4.is_none() && st.orig_if4.is_none() {
            let o = ctx.probe(cmds::route_get_default(false)).await?;
            if dry {
                st.orig_gw4 = Some("<original-gateway>".into());
            } else {
                let g = parse::parse_route_get(&o.stdout);
                if g.interface.as_deref() == Some(plan.tun_name.as_str())
                    || (g.gateway.is_none() && g.interface.is_none())
                {
                    return Err(NetdError::backend(
                        "route",
                        "cannot determine the original default gateway (no default route, or it already points at the tunnel)",
                    ));
                }
                st.orig_gw4 = g.gateway;
                st.orig_if4 = g.interface;
            }
        }
        if plan.ipv6 == Ipv6Policy::Route && st.orig_gw6.is_none() && st.orig_if6.is_none() {
            let o = ctx.probe(cmds::route_get_default(true)).await?;
            if dry {
                st.orig_gw6 = Some("<original-gateway-v6>".into());
            } else {
                let g = parse::parse_route_get(&o.stdout);
                st.orig_gw6 = g.gateway;
                st.orig_if6 = g.interface;
            }
        }
        // exception routes: relays (Tor's own egress), then private LAN ranges reachable via the gateway
        let mut desired: Vec<RouteRec> = vec![];
        let gw4 = st.orig_gw4.clone();
        let if4 = st.orig_if4.clone();
        if plan.lan_exempt {
            let rfc1918: Vec<Cidr> = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]
                .iter()
                .map(|s| s.parse().unwrap())
                .collect();
            for c in plan
                .lan_ranges
                .iter()
                .filter(|c| c.is_v4() && rfc1918.iter().any(|s| c.is_subnet_of(s)))
            {
                desired.push(RouteRec {
                    family: "inet".into(),
                    kind: "net".into(),
                    dest: c.network().to_string(),
                    gateway: gw4.clone(),
                    iface: if gw4.is_some() { None } else { if4.clone() },
                });
            }
        }
        let tun = plan.tun_name.clone();
        let peer = st.peer4.clone();
        for (dest, fam) in [("0.0.0.0/1", "inet"), ("128.0.0.0/1", "inet")] {
            desired.push(RouteRec {
                family: fam.into(),
                kind: "net".into(),
                dest: dest.into(),
                gateway: Some(peer.clone()),
                iface: None,
            });
        }
        if plan.ipv6 == Ipv6Policy::Route {
            for dest in ["::/1", "8000::/1"] {
                desired.push(RouteRec {
                    family: "inet6".into(),
                    kind: "net".into(),
                    dest: dest.into(),
                    gateway: None,
                    iface: Some(tun.clone()),
                });
            }
        }
        // measured table to skip what is already installed
        let existing: Vec<NetRoute> = if dry {
            let _ = ctx.probe(cmds::netstat("inet")).await?;
            vec![]
        } else {
            let o = must_ok(
                ctx.probe(cmds::netstat("inet")).await?,
                "netstat -rn -f inet",
            )?;
            parse::parse_netstat(&o.stdout)
        };
        // relays first in the command order (before the default route), LAN next, halves last
        changed |= self
            .sync_relay_routes(st, &plan.relay_allowlist, Some(&existing), ctx)
            .await?;
        for rec in &desired {
            let have = parse::norm_dest(&rec.dest).is_some_and(|(d, p)| {
                existing.iter().any(|r| {
                    r.dest == d
                        && r.prefix == p
                        && match (&rec.gateway, &rec.iface) {
                            (Some(g), _) => r.gateway == *g,
                            (None, Some(i)) => r.netif == *i,
                            _ => true,
                        }
                })
            });
            if !st
                .routes
                .iter()
                .any(|r| r.dest == rec.dest && r.family == rec.family)
            {
                st.routes.push(rec.clone());
                if !dry {
                    self.state.put_net(st)?;
                }
            }
            if !have {
                ctx.run(cmds::route_add(rec)).await?;
                changed = true;
            }
        }
        Ok(changed)
    }

    async fn install_dns(&self, plan: &NetPlan, st: &mut NetState, ctx: &OpCtx) -> Result<bool> {
        let dry = ctx.is_dry_run();
        let dns = plan
            .dns_server
            .ok_or_else(|| NetdError::invalid("dns_redirect requires dns_server"))?
            .to_string();
        let o = ctx.probe(cmds::list_services()).await?;
        if dry {
            ctx.run(cmds::set_dns("<each-enabled-network-service>", &[dns]))
                .await?;
            for c in cmds::flush_dns_cache() {
                ctx.run(c).await?;
            }
            return Ok(true);
        }
        let (enabled, _disabled) =
            parse::parse_network_services(&must_ok(o, "networksetup")?.stdout);
        let mut recs = st.dns.clone().unwrap_or_default();
        let mut todo: Vec<String> = vec![];
        for svc in enabled.into_iter().filter(|s| cmds::safe_service_name(s)) {
            let cur = parse::parse_get_dns_servers(
                &must_ok(
                    ctx.probe(cmds::get_dns(&svc)).await?,
                    "networksetup -getdnsservers",
                )?
                .stdout,
            );
            if !recs.iter().any(|r| r.service == svc) {
                recs.push(DnsRec {
                    service: svc.clone(),
                    servers: cur.clone(),
                });
            }
            if cur != [dns.clone()] {
                todo.push(svc);
            }
        }
        // write-ahead: originals are on disk before the first change
        st.dns = Some(recs);
        self.state.put_net(st)?;
        let mut changed = false;
        for svc in todo {
            ctx.run(cmds::set_dns(&svc, std::slice::from_ref(&dns)))
                .await?;
            changed = true;
        }
        if changed {
            for c in cmds::flush_dns_cache() {
                ctx.run(c).await?;
            }
        }
        Ok(changed)
    }
}
