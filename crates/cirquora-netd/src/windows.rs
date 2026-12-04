//! Windows backend of `cirquora-netd` (WFP kill switch + Wintun TUN + IP Helper routes/DNS).
//!
//! Layout (see `docs/system-mode-windows.md`):
//! * [`plan`]: fixed GUIDs, the exact filter/route/DNS plan as data, dry-run rendering (pure, all hosts).
//! * [`native`]: the `Native` trait, the only seam to the OS; [`state`]: the session file; [`verify`]:
//!   measurement over snapshots (pure, tested on fixtures).
//! * `ffi/` (Windows only): the narrowly scoped `unsafe` modules behind `Native` (WFP, IP Helper, Wintun
//!   loader with hash pin + Authenticode check).
//!
//! Effects are NOT shell commands: they are API calls through `Native`. In dry-run the backend still calls
//! `ctx.run` once per effect it WOULD perform (pseudo tools `wfp`, `wintun`, `iphlp`, `state`), so the recorded log is
//! the plan (BACKENDS.md). In a real run the effects go through `Native` and are summarised in the
//! `OpOutcome` notes (the command log of a real run is empty because nothing is executed as a command).

pub mod native;
pub mod pin;
pub mod plan;
pub mod state;
pub mod tunio;
pub mod verify;

#[cfg(test)]
mod fake;
#[cfg(windows)]
mod ffi;

use self::native::*;
use self::plan::*;
use self::state::{DnsSaved, ExcRoute, StateDir};
use self::verify::{measure, net_status, Observed};
use crate::backend::{NetBackend, OpOutcome};
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use crate::exec::{Cmd, OpCtx};
use crate::proto::*;
use async_trait::async_trait;
use cirquora_core::Ipv6Policy;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;

pub struct WindowsBackend {
    native: Arc<dyn Native>,
    state: StateDir,
    policy: crate::backend::BackendPolicy,
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsBackend {
    /// The real backend on Windows; on any other host the same type renders dry-run plans only.
    pub fn new() -> Self {
        #[cfg(windows)]
        let native: Arc<dyn Native> = Arc::new(ffi::RealNative::new());
        #[cfg(not(windows))]
        let native: Arc<dyn Native> = Arc::new(NoNative);
        Self::with_native(native, WINDOWS_STATE_DIR)
    }

    /// The real (Windows) or dry-run-only (other hosts) native layer with an explicit state directory.
    pub fn with_default_native(state_dir: impl Into<PathBuf>) -> Self {
        #[cfg(windows)]
        let native: Arc<dyn Native> = Arc::new(ffi::RealNative::new());
        #[cfg(not(windows))]
        let native: Arc<dyn Native> = Arc::new(NoNative);
        Self::with_native(native, state_dir)
    }

    pub fn with_native(native: Arc<dyn Native>, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            native,
            state: StateDir::new(state_dir),
            policy: Default::default(),
        }
    }

    /// Install-time helper policy (`engine_egress`; `lan_scope = on_link` is refused: no connected-route
    /// measurement on Windows yet).
    pub fn with_policy(mut self, p: crate::backend::BackendPolicy) -> Self {
        self.policy = p;
        self
    }
    fn plan_opts(&self) -> PlanOpts {
        PlanOpts {
            engine_relays_only: self.policy.engine_egress
                == crate::config::EngineEgress::RelaysOnly,
        }
    }
    fn check_policy(&self, p: &ProtectionPlan) -> Result<()> {
        if p.lan_exempt && self.policy.lan_scope == crate::config::LanScope::OnLink {
            return Err(NetdError::Unsupported(
                "windows: lan_scope = on_link is not implemented (no connected-route measurement); set lan_scope = ranges"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Packet port of the active TUN session, for the server's data channel (see `tunio`).
    pub fn tun_port(&self) -> Option<Arc<dyn tunio::TunPort>> {
        self.native.tun_port()
    }

    fn tun_ref(&self, name: &str) -> Result<Option<IfRef>> {
        Ok(self
            .native
            .adapters()?
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| IfRef::Luid(a.luid)))
    }

    fn observe(&self) -> Result<Observed> {
        Ok(Observed {
            wfp: self.native.wfp_snapshot()?,
            adapters: self.native.adapters()?,
            routes: self.native.routes()?,
        })
    }

    fn armed_snapshot(&self, op: &str) -> Result<WfpSnapshot> {
        let s = self.native.wfp_snapshot()?;
        if !(s.provider && s.sublayer && !s.filters.is_empty()) {
            return Err(NetdError::Order(format!(
                "{op}: kill switch is not armed (no Cirquora WFP filters)"
            )));
        }
        Ok(s)
    }

    /// The set the engine currently has installed, in the shape of `want` for equality checks.
    fn expected_observed(&self, specs: &[FilterSpec]) -> Result<Vec<ObservedFilter>> {
        specs
            .iter()
            .map(|s| {
                let conds = s
                    .conds
                    .iter()
                    .map(|c| match c {
                        Cond::App(p) => self.native.app_id(p).map(Cond::App),
                        other => Ok(other.clone()),
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(ObservedFilter {
                    name: s.name(),
                    id: 0,
                    layer: Some(s.layer),
                    action: Some(s.action()),
                    weight: s.weight(),
                    persistent: true,
                    disabled: false,
                    conds,
                })
            })
            .collect()
    }

    fn same_filters(observed: &[ObservedFilter], expected: &[ObservedFilter]) -> bool {
        let norm = |v: &[ObservedFilter]| {
            let mut x: Vec<_> = v
                .iter()
                .map(|f| {
                    (
                        f.name.clone(),
                        f.layer,
                        f.action,
                        f.weight,
                        f.persistent,
                        f.disabled,
                        f.conds.clone(),
                    )
                })
                .collect();
            x.sort_by(|a, b| a.0.cmp(&b.0));
            x
        };
        norm(observed) == norm(expected)
    }

    fn group_of(snap: &WfpSnapshot, g: Group) -> Vec<ObservedFilter> {
        snap.filters
            .iter()
            .filter(|f| parse_filter_name(&f.name).map(|(fg, _)| fg) == Some(g))
            .cloned()
            .collect()
    }

    /// Replace the filters of one group atomically; `changed` is false when the observed group is identical.
    fn replace_group_checked(
        &self,
        g: Group,
        specs: &[FilterSpec],
        snap: &WfpSnapshot,
    ) -> Result<bool> {
        let want = self.expected_observed(specs)?;
        if Self::same_filters(&Self::group_of(snap, g), &want) {
            return Ok(false);
        }
        self.native.wfp_replace_group(g, specs)?;
        Ok(true)
    }

    fn current_gateway(&self, v6: bool, tun_luid: Option<u64>) -> Result<Option<Gateway>> {
        let routes = self.native.routes()?;
        let adapters = self.native.adapters()?;
        Ok(pick_gateway(&routes, &adapters, tun_luid, v6))
    }

    fn exception_ops(
        &self,
        net_relays: &[RelayAddr],
        lan: &[Cidr],
        ipv6: Ipv6Policy,
        tun_luid: Option<u64>,
    ) -> Result<Vec<(RouteOp, String)>> {
        // Reuse build_routes() for the destination list (single source of truth with the dry-run plan).
        let probe = NetPlan {
            tun_name: String::new(),
            tun_addr_v4: "10.0.0.1/24".parse().expect("static"),
            tun_addr_v6: None,
            mtu: 1400,
            default_route_via_tun: false,
            dns_redirect: false,
            dns_server: None,
            ipv6,
            lan_exempt: !lan.is_empty(),
            lan_ranges: lan.to_vec(),
            relay_allowlist: net_relays.to_vec(),
            identity: ProcessIdentity::default(),
            ip_protection: true,
        };
        let gw4 = self.current_gateway(false, tun_luid)?;
        let gw6 = if ipv6 == Ipv6Policy::Route {
            self.current_gateway(true, tun_luid)?
        } else {
            None
        };
        let mut ops = vec![];
        for r in build_routes(&probe) {
            if r.via != RouteVia::Physical {
                continue;
            }
            let gw = if r.dest.is_v4() { &gw4 } else { &gw6 };
            let Some(g) = gw else {
                return Err(NetdError::backend(
                    "prepare",
                    format!(
                        "no physical default gateway for {}: cannot keep Tor's egress out of the tunnel",
                        r.dest
                    ),
                ));
            };
            let kind = match r.purpose {
                RoutePurpose::RelayException => "relay",
                _ => "lan",
            };
            ops.push((
                RouteOp {
                    dest: r.dest,
                    next_hop: Some(g.next_hop),
                    if_luid: g.if_luid,
                    if_index: g.if_index,
                    metric: r.metric,
                },
                kind.to_string(),
            ));
        }
        Ok(ops)
    }
}

/// The physical default gateway: lowest (route metric + interface metric) among up adapters, never the TUN.
pub fn pick_gateway(
    routes: &[RouteInfo],
    adapters: &[AdapterInfo],
    tun_luid: Option<u64>,
    v6: bool,
) -> Option<Gateway> {
    let mut best: Option<(u64, u32, Gateway)> = None;
    for r in routes {
        if r.dest.prefix() != 0 || r.dest.is_v4() == v6 || Some(r.if_luid) == tun_luid {
            continue;
        }
        let Some(nh) = r.next_hop else { continue };
        if nh.is_unspecified() {
            continue;
        }
        let Some(a) = adapters.iter().find(|a| a.luid == r.if_luid && a.up) else {
            continue;
        };
        let cost = r.metric as u64 + a.if_metric_v4 as u64;
        let key = (cost, a.index);
        if best.as_ref().map(|b| (b.0, b.1) > key).unwrap_or(true) {
            best = Some((
                key.0,
                key.1,
                Gateway {
                    if_luid: a.luid,
                    if_index: a.index,
                    next_hop: nh,
                },
            ));
        }
    }
    best.map(|b| b.2)
}

async fn log(ctx: &OpCtx, prog: &str, args: Vec<String>, script: Option<String>) -> Result<()> {
    let mut c = Cmd::new(prog, args);
    if let Some(s) = script {
        c = c.with_stdin(s);
    }
    ctx.run(c).await.map(|_| ())
}

fn tokens(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

fn check_tun_name(n: &str) -> Result<()> {
    if tun_name_allowed(n) {
        Ok(())
    } else {
        Err(NetdError::invalid(format!(
            "windows: tun_name {n:?} must start with \"{TUN_NAME_PREFIX}\" (only our own adapters are ever created or removed)"
        )))
    }
}

fn route_cmd_tokens(verb: &str, r: &RouteSpec, tun: &str) -> Vec<String> {
    let mut t = vec!["route".to_string(), verb.to_string()];
    t.extend(tokens(&render_route(r, tun, None)));
    t
}

#[async_trait]
impl NetBackend for WindowsBackend {
    fn name(&self) -> &'static str {
        "windows"
    }

    async fn capabilities(&self, ctx: &OpCtx) -> Result<Capabilities> {
        if ctx.is_dry_run() {
            return Ok(Capabilities {
                backend: "windows".into(),
                can_arm: false,
                can_tun: false,
                persistent_rules: true,
                notes: vec!["dry-run: nothing was probed".into()],
            });
        }
        if !self.native.elevated()? {
            return Err(NetdError::Permission(
                "windows backend needs an elevated Administrator/SYSTEM token (run the cirquora-netd service)".into(),
            ));
        }
        // Opening the engine and enumerating proves the Base Filtering Engine service is running.
        self.native.wfp_snapshot().map_err(|e| match e {
            NetdError::Permission(m) => NetdError::Permission(m),
            other => NetdError::Unsupported(format!(
                "Windows Filtering Platform (Base Filtering Engine) is not usable: {other}"
            )),
        })?;
        let w = self.native.wintun_status();
        let mut notes =
            vec!["WFP filters are persistent (survive reboot and service stop)".to_string()];
        notes.push(format!("wintun: {}", w.detail));
        Ok(Capabilities {
            backend: "windows".into(),
            can_arm: true,
            can_tun: w.usable,
            persistent_rules: true,
            notes,
        })
    }

    async fn arm_protection(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        check_tun_name(&plan.tun_name)?;
        self.check_policy(plan)?;
        let meta = WfpMeta::for_plan(plan);
        if ctx.is_dry_run() {
            let tun = plan
                .permit_tunnel
                .then(|| IfRef::Name(plan.tun_name.clone()));
            let specs = build_filter_set_with(plan, tun.as_ref(), self.plan_opts())?;
            log(
                ctx,
                "wfp",
                tokens("transaction"),
                Some(render_install(&meta, &specs)),
            )
            .await?;
            return Ok(OpOutcome::unchanged());
        }
        let tun = if plan.permit_tunnel {
            self.tun_ref(&plan.tun_name)?
        } else {
            None
        };
        let specs = build_filter_set_with(plan, tun.as_ref(), self.plan_opts())?;
        self.native.ensure_state_dir(self.state.path())?;
        let snap = self.native.wfp_snapshot()?;
        let want = self.expected_observed(&specs)?;
        let same = snap.provider
            && snap.provider_persistent
            && snap.sublayer
            && snap.sublayer_persistent
            && snap.meta.as_ref() == Some(&meta)
            && Self::same_filters(&snap.filters, &want);
        if same {
            return Ok(OpOutcome::unchanged().note("kill switch already installed as planned"));
        }
        ctx.record(
            "wfp",
            format!(
                "FwpmTransaction: install provider, sublayer and {} filters",
                specs.len()
            ),
        );
        self.native.wfp_install(&meta, &specs)?;
        Ok(OpOutcome::changed().note(format!(
            "installed {} persistent WFP filters in one transaction (posture {})",
            specs.len(),
            if plan.permit_tunnel {
                "Armed"
            } else {
                "Blocking"
            }
        )))
    }

    async fn update_relay_allowlist(&self, relays: &[RelayAddr], ctx: &OpCtx) -> Result<OpOutcome> {
        let specs = relay_filters(relays);
        if ctx.is_dry_run() {
            log(
                ctx,
                "wfp",
                tokens("transaction"),
                Some(render_replace_group(Group::Relay, &specs)),
            )
            .await?;
            log(ctx, "iphlp", tokens("route sync-relay-exceptions"), None).await?;
            return Ok(OpOutcome::unchanged());
        }
        let snap = self.armed_snapshot("update_relay_allowlist")?;
        let session = self.state.load()?;
        let mut changed = false;
        let mut notes = vec![];
        // 1. New exception routes FIRST (a relay without its permit just fails to connect: safe side).
        let mut sess = session.clone();
        let mut to_delete: Vec<ExcRoute> = vec![];
        if let Some(s) = sess.as_mut().filter(|s| s.default_routes) {
            let tun_luid = self
                .native
                .adapters()?
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(&s.tun_name))
                .map(|a| a.luid);
            let all = self.exception_ops(
                relays,
                &[],
                if s.ipv6_route {
                    Ipv6Policy::Route
                } else {
                    Ipv6Policy::Block
                },
                tun_luid,
            )?;
            let desired: Vec<(RouteOp, String)> =
                all.into_iter().filter(|(_, k)| k == "relay").collect();
            for (op, _) in &desired {
                let d = op.dest.to_string();
                if !s
                    .exceptions
                    .iter()
                    .any(|e| e.dest == d && e.if_luid == op.if_luid)
                {
                    s.exceptions.push(ExcRoute {
                        dest: d,
                        next_hop: op.next_hop.map(|h| h.to_string()).unwrap_or_default(),
                        if_luid: op.if_luid,
                        if_index: op.if_index,
                        metric: op.metric,
                        kind: "relay".into(),
                    });
                }
            }
            self.state.save(s)?; // record before acting
            for (op, _) in &desired {
                if self.native.route_add(op)? {
                    changed = true;
                    notes.push(format!("exception route {} added", op.dest));
                }
            }
            let keep: Vec<String> = desired.iter().map(|(o, _)| o.dest.to_string()).collect();
            let (stale, kept): (Vec<_>, Vec<_>) = s
                .exceptions
                .clone()
                .into_iter()
                .partition(|e| e.kind == "relay" && !keep.contains(&e.dest));
            to_delete = stale;
            s.exceptions = kept;
        }
        // 2. One WFP transaction for the relay permits.
        if self.replace_group_checked(Group::Relay, &specs, &snap)? {
            changed = true;
            notes.push(format!("{} relay permits replaced atomically", specs.len()));
        }
        // 3. Obsolete exception routes last.
        for e in &to_delete {
            if let (Ok(dest), Ok(nh)) = (e.dest.parse::<Cidr>(), e.next_hop.parse::<IpAddr>()) {
                let _ = self.native.route_del(&RouteOp {
                    dest,
                    next_hop: Some(nh),
                    if_luid: e.if_luid,
                    if_index: e.if_index,
                    metric: e.metric,
                })?;
                changed = true;
            }
        }
        if let Some(s) = &sess {
            self.state.save(s)?;
        }
        let mut o = if changed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        };
        o.notes = notes;
        Ok(o)
    }

    async fn block(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if ctx.is_dry_run() {
            log(
                ctx,
                "wfp",
                tokens("transaction"),
                Some(render_replace_group(Group::Tun, &[])),
            )
            .await?;
            return Ok(OpOutcome::unchanged());
        }
        let snap = self.armed_snapshot("block")?;
        let changed = self.replace_group_checked(Group::Tun, &[], &snap)?;
        Ok(if changed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        })
    }

    async fn unblock(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if ctx.is_dry_run() {
            let specs = tun_filters(&IfRef::Name("<tun adapter>".into()), Ipv6Policy::Block);
            let mut script = render_replace_group(Group::Tun, &specs);
            script.push_str("# v6 layers get the same permit when IPv6 is routed\n");
            log(ctx, "wfp", tokens("transaction"), Some(script)).await?;
            return Ok(OpOutcome::unchanged());
        }
        let snap = self.armed_snapshot("unblock")?;
        let meta = snap.meta.clone().ok_or_else(|| {
            NetdError::Order("unblock: provider metadata missing (re-arm first)".into())
        })?;
        let luid = self.tun_ref(&meta.tun)?.ok_or_else(|| {
            NetdError::Order(format!("unblock: TUN adapter {} does not exist", meta.tun))
        })?;
        let specs = tun_filters(
            &luid,
            if meta.ipv6_route {
                Ipv6Policy::Route
            } else {
                Ipv6Policy::Block
            },
        );
        let changed = self.replace_group_checked(Group::Tun, &specs, &snap)?;
        Ok(if changed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        })
    }

    async fn prepare(&self, plan: &NetPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        check_tun_name(&plan.tun_name)?;
        let routes = build_routes(plan);
        if ctx.is_dry_run() {
            let n = &plan.tun_name;
            log(
                ctx,
                "wintun",
                vec![
                    "create".into(),
                    n.clone(),
                    format!("guid={}", guid_string(ADAPTER_GUID)),
                    format!("tunnel-type={TUNNEL_TYPE}"),
                    format!("mtu={}", plan.mtu),
                ],
                None,
            )
            .await?;
            log(
                ctx,
                "iphlp",
                vec![
                    "interface-metric".into(),
                    n.clone(),
                    TUN_IF_METRIC.to_string(),
                ],
                None,
            )
            .await?;
            for a in tun_addresses(plan) {
                log(
                    ctx,
                    "iphlp",
                    vec![
                        "address".into(),
                        "add".into(),
                        a.to_string(),
                        format!("if={n}"),
                    ],
                    None,
                )
                .await?;
            }
            for r in routes.iter().filter(|r| r.via == RouteVia::Physical) {
                log(ctx, "iphlp", route_cmd_tokens("add", r, n), None).await?;
            }
            for r in routes.iter().filter(|r| r.via == RouteVia::Tun) {
                log(ctx, "iphlp", route_cmd_tokens("add", r, n), None).await?;
            }
            if plan.dns_redirect {
                if let Some(s) = plan.dns_server {
                    log(
                        ctx,
                        "state",
                        vec![
                            "save-dns-originals".into(),
                            self.state.path().display().to_string(),
                        ],
                        None,
                    )
                    .await?;
                    log(
                        ctx,
                        "iphlp",
                        vec![
                            "dns".into(),
                            "set-servers".into(),
                            s.to_string(),
                            format!("adapters=all-physical,{n}"),
                        ],
                        None,
                    )
                    .await?;
                }
            }
            return Ok(OpOutcome::unchanged());
        }

        // ---- real run ----
        let mut changed = false;
        let mut notes = vec![];
        self.native.ensure_state_dir(self.state.path())?;
        let mut sess = self.state.load()?.unwrap_or_default();
        sess.v = 1;
        sess.tun_name = plan.tun_name.clone();
        sess.ipv6_route = plan.ipv6 == Ipv6Policy::Route;

        // 1. TUN adapter
        ctx.record(
            "wintun",
            format!("WintunCreateAdapter {} (mtu {})", plan.tun_name, plan.mtu),
        );
        let (info, created) = self.native.tun_create(&plan.tun_name, plan.mtu)?;
        sess.tun_created |= created;
        self.state.save(&sess)?;
        if created {
            changed = true;
            notes.push(format!("created Wintun adapter {}", info.name));
        } else {
            notes.push(format!("adopted Wintun adapter {}", info.name));
        }
        // 2. addresses, MTU, interface metric
        let addrs = tun_addresses(plan);
        sess.addresses = addrs.iter().map(|a| a.to_string()).collect();
        self.state.save(&sess)?;
        ctx.record(
            "iphlp",
            format!(
                "configure {} addresses and mtu {} on the adapter",
                addrs.len(),
                plan.mtu
            ),
        );
        if self.native.tun_configure(info.luid, &addrs, plan.mtu)? {
            changed = true;
            notes.push("addresses/mtu/metric configured".into());
        }
        // 3. exception routes (BEFORE the default route), recorded before they are created
        let ops = self.exception_ops(
            &plan.relay_allowlist,
            if plan.lan_exempt {
                &plan.lan_ranges
            } else {
                &[]
            },
            plan.ipv6,
            Some(info.luid),
        )?;
        for (op, kind) in &ops {
            if !sess
                .exceptions
                .iter()
                .any(|e| e.dest == op.dest.to_string() && e.if_luid == op.if_luid)
            {
                sess.exceptions.push(ExcRoute {
                    dest: op.dest.to_string(),
                    next_hop: op.next_hop.map(|h| h.to_string()).unwrap_or_default(),
                    if_luid: op.if_luid,
                    if_index: op.if_index,
                    metric: op.metric,
                    kind: kind.clone(),
                });
            }
        }
        self.state.save(&sess)?;
        for (op, _) in &ops {
            ctx.record("iphlp", format!("CreateIpForwardEntry2 {}", op.dest));
            if self.native.route_add(op)? {
                changed = true;
            }
        }
        notes.push(format!("{} exception routes in place", ops.len()));
        // 4. default route halves via the TUN
        sess.default_routes = plan.default_route_via_tun;
        self.state.save(&sess)?;
        for r in routes.iter().filter(|r| r.via == RouteVia::Tun) {
            let op = RouteOp {
                dest: r.dest,
                next_hop: None,
                if_luid: info.luid,
                if_index: info.index,
                metric: r.metric,
            };
            ctx.record(
                "iphlp",
                format!("CreateIpForwardEntry2 {} on the TUN", op.dest),
            );
            if self.native.route_add(&op)? {
                changed = true;
            }
        }
        // 5. DNS: originals saved to disk BEFORE the first change; never overwrite an original already saved
        if plan.dns_redirect {
            let server = plan
                .dns_server
                .ok_or_else(|| NetdError::invalid("dns_redirect without dns_server"))?;
            let fam = if server.is_ipv4() {
                Family::V4
            } else {
                Family::V6
            };
            let adapters = self.native.adapters()?;
            let physical: Vec<&AdapterInfo> = adapters
                .iter()
                .filter(|a| a.luid != info.luid && a.up && a.addrs.iter().any(|c| c.is_v4()))
                .collect();
            for a in &physical {
                let v6 = fam == Family::V6;
                if !sess
                    .dns_saved
                    .iter()
                    .any(|d| d.guid == a.guid && d.v6 == v6)
                {
                    sess.dns_saved.push(DnsSaved {
                        guid: a.guid.clone(),
                        alias: a.name.clone(),
                        v6,
                        name_server: if v6 {
                            a.dns_v6.clone()
                        } else {
                            a.dns_v4.clone()
                        },
                    });
                }
            }
            sess.dns_server = Some(server);
            self.state.save(&sess)?;
            let mut n_set = 0;
            for a in adapters
                .iter()
                .filter(|a| a.luid == info.luid || physical.iter().any(|p| p.guid == a.guid))
            {
                let cur = if fam == Family::V4 {
                    &a.dns_v4
                } else {
                    &a.dns_v6
                };
                if cur.trim() == server.to_string() {
                    continue;
                }
                ctx.record(
                    "iphlp",
                    format!("SetInterfaceDnsSettings {} -> {server}", a.name),
                );
                self.native.dns_set(&a.guid, fam, &server.to_string())?;
                n_set += 1;
                changed = true;
            }
            notes.push(format!("dns set to {server} on {n_set} adapters"));
        }
        self.state.save(&sess)?;
        let mut o = if changed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        };
        o.notes = notes;
        Ok(o)
    }

    async fn teardown(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if ctx.is_dry_run() {
            log(ctx, "iphlp", tokens("dns restore-saved-originals"), None).await?;
            log(
                ctx,
                "iphlp",
                tokens("route delete-session-exceptions-and-adapter-routes"),
                None,
            )
            .await?;
            log(ctx, "wintun", tokens("remove <tun-adapter>"), None).await?;
            log(
                ctx,
                "state",
                vec!["clear".into(), self.state.path().display().to_string()],
                None,
            )
            .await?;
            return Ok(OpOutcome::unchanged());
        }
        let sess = self.state.load()?;
        let mut o = OpOutcome::unchanged();
        let mut errors = vec![];
        let mut ch = false;
        let tun_name = sess
            .as_ref()
            .map(|s| s.tun_name.clone())
            .unwrap_or_default();
        // DNS first (reverse of prepare), exact originals
        let mut remaining_dns = vec![];
        if let Some(s) = &sess {
            for d in &s.dns_saved {
                match self.native.dns_set(&d.guid, d.family(), &d.name_server) {
                    Ok(()) => ch = true,
                    Err(e) => {
                        errors.push(format!("dns restore {}: {e}", d.alias));
                        remaining_dns.push(d.clone());
                    }
                }
            }
        }
        // routes
        let tun_luid = self
            .native
            .adapters()?
            .iter()
            .find(|a| !tun_name.is_empty() && a.name.eq_ignore_ascii_case(&tun_name))
            .map(|a| a.luid);
        if let Some(s) = &sess {
            for e in &s.exceptions {
                if let (Ok(dest), Ok(nh)) = (e.dest.parse::<Cidr>(), e.next_hop.parse::<IpAddr>()) {
                    match self.native.route_del(&RouteOp {
                        dest,
                        next_hop: Some(nh),
                        if_luid: e.if_luid,
                        if_index: e.if_index,
                        metric: e.metric,
                    }) {
                        Ok(true) => ch = true,
                        Ok(false) => {}
                        Err(err) => errors.push(format!("route {}: {err}", e.dest)),
                    }
                }
            }
        }
        if let Some(l) = tun_luid {
            for r in self.native.routes()?.into_iter().filter(|r| r.if_luid == l) {
                match self.native.route_del(&RouteOp {
                    dest: r.dest,
                    next_hop: r.next_hop,
                    if_luid: r.if_luid,
                    if_index: r.if_index,
                    metric: r.metric,
                }) {
                    Ok(true) => ch = true,
                    Ok(false) => {}
                    Err(err) => errors.push(format!("route {}: {err}", r.dest)),
                }
            }
        }
        // adapter
        if !tun_name.is_empty() {
            ctx.record("wintun", format!("WintunCloseAdapter {tun_name}"));
            match self.native.tun_remove(&tun_name) {
                Ok(true) => {
                    ch = true;
                    o = o.note(format!("removed adapter {tun_name}"));
                }
                Ok(false) => {}
                Err(e) => errors.push(format!("adapter {tun_name}: {e}")),
            }
        }
        if !errors.is_empty() {
            if let Some(mut s) = sess {
                s.dns_saved = remaining_dns;
                let _ = self.state.save(&s);
            }
            return Err(NetdError::backend("teardown", errors.join("; ")));
        }
        if self.state.clear()? {
            ch = true;
        }
        if ch {
            o.changed = true;
        }
        Ok(o)
    }

    async fn disarm(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if ctx.is_dry_run() {
            log(
                ctx,
                "wfp",
                tokens("transaction"),
                Some(format!(
                    "filter delete-all provider={p}\nsublayer delete {s}\nprovider delete {p}\n",
                    p = guid_string(PROVIDER_KEY),
                    s = guid_string(SUBLAYER_KEY)
                )),
            )
            .await?;
            return Ok(OpOutcome::unchanged());
        }
        ctx.record(
            "wfp",
            "FwpmTransaction: delete all Cirquora filters, sublayer and provider",
        );
        let r = self.native.wfp_remove_all()?;
        let changed = r.filters > 0 || r.sublayer || r.provider;
        Ok(if changed {
            OpOutcome::changed().note(format!("removed {} filters, sublayer, provider", r.filters))
        } else {
            OpOutcome::unchanged()
        })
    }

    async fn open_tun(&self, ctx: &OpCtx) -> Result<crate::tunfd::TunEndpoint> {
        if ctx.is_dry_run() {
            ctx.record("wintun", "hand the session's packet port to the data pipe");
            return Err(NetdError::Unsupported(
                "dry-run: no TUN to hand over".into(),
            ));
        }
        let sess = self.state.load()?;
        let name = sess
            .map(|s| s.tun_name)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| NetdError::Order("no TUN session: run prepare first".into()))?;
        let port = self
            .native
            .tun_port()
            .ok_or_else(|| NetdError::Order("the Wintun session is not running".into()))?;
        ctx.record(
            "wintun",
            format!("packet port of adapter {name} served over the data pipe"),
        );
        Ok(crate::tunfd::TunEndpoint::Port {
            port: Arc::new(crate::datapipe::SyncPortAdapter(port)),
            name,
        })
    }

    async fn restore(&self, ctx: &OpCtx) -> Result<RestoreReport> {
        if ctx.is_dry_run() {
            log(ctx, "iphlp", tokens("dns restore-saved-originals"), None).await?;
            log(
                ctx,
                "iphlp",
                tokens("route delete-session-exceptions-and-adapter-routes"),
                None,
            )
            .await?;
            log(
                ctx,
                "wintun",
                vec![
                    "remove".into(),
                    format!("guid={}", guid_string(ADAPTER_GUID)),
                ],
                None,
            )
            .await?;
            log(
                ctx,
                "wfp",
                tokens("transaction"),
                Some(format!(
                    "filter delete-all provider={p}\nsublayer delete {s}\nprovider delete {p}\n",
                    p = guid_string(PROVIDER_KEY),
                    s = guid_string(SUBLAYER_KEY)
                )),
            )
            .await?;
            log(
                ctx,
                "state",
                vec!["clear".into(), self.state.path().display().to_string()],
                None,
            )
            .await?;
            return Ok(RestoreReport {
                dry_run: true,
                ..Default::default()
            });
        }
        let mut removed = vec![];
        let mut errors = vec![];
        let mut err = |what: &str, e: NetdError| errors.push(format!("{what}: {e}"));

        // What we need to know before anything disappears.
        let snap = self.native.wfp_snapshot();
        let meta_tun = snap
            .as_ref()
            .ok()
            .and_then(|s| s.meta.as_ref().map(|m| m.tun.clone()));
        let sess = match self.state.load() {
            Ok(s) => s,
            Err(e) => {
                err("session file", e);
                None
            }
        };
        let adapters = self.native.adapters().unwrap_or_default();
        let our_guid = guid_string(ADAPTER_GUID);
        let tun = adapters
            .iter()
            .find(|a| a.guid.eq_ignore_ascii_case(&our_guid))
            .or_else(|| {
                adapters.iter().find(|a| {
                    [
                        meta_tun.as_deref(),
                        sess.as_ref().map(|s| s.tun_name.as_str()),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|n| tun_name_allowed(n) && a.name.eq_ignore_ascii_case(n))
                })
            })
            .cloned();

        // DNS originals
        if let Some(s) = &sess {
            for d in &s.dns_saved {
                match self.native.dns_set(&d.guid, d.family(), &d.name_server) {
                    Ok(()) => removed.push(format!("dns override on {} restored", d.alias)),
                    Err(e) => err(&format!("dns {}", d.alias), e),
                }
            }
            for e in &s.exceptions {
                if let (Ok(dest), Ok(nh)) = (e.dest.parse::<Cidr>(), e.next_hop.parse::<IpAddr>()) {
                    match self.native.route_del(&RouteOp {
                        dest,
                        next_hop: Some(nh),
                        if_luid: e.if_luid,
                        if_index: e.if_index,
                        metric: e.metric,
                    }) {
                        Ok(true) => removed.push(format!("route {} via {}", e.dest, e.next_hop)),
                        Ok(false) => {}
                        Err(x) => err(&format!("route {}", e.dest), x),
                    }
                }
            }
        }
        // routes on the adapter, the adapter itself
        if let Some(t) = &tun {
            match self.native.routes() {
                Ok(rs) => {
                    for r in rs.into_iter().filter(|r| r.if_luid == t.luid) {
                        match self.native.route_del(&RouteOp {
                            dest: r.dest,
                            next_hop: r.next_hop,
                            if_luid: r.if_luid,
                            if_index: r.if_index,
                            metric: r.metric,
                        }) {
                            Ok(true) => removed.push(format!("route {} on {}", r.dest, t.name)),
                            Ok(false) => {}
                            Err(x) => err(&format!("route {}", r.dest), x),
                        }
                    }
                }
                Err(x) => err("routes", x),
            }
            match self.native.tun_remove(&t.name) {
                Ok(true) => removed.push(format!("wintun adapter {}", t.name)),
                Ok(false) => {}
                Err(x) => err("wintun adapter", x),
            }
        }
        // the kill switch last
        match self.native.wfp_remove_all() {
            Ok(r) if r.filters > 0 || r.sublayer || r.provider => {
                removed.push(format!(
                    "wfp provider {} ({} filters, sublayer {})",
                    guid_string(PROVIDER_KEY),
                    r.filters,
                    guid_string(SUBLAYER_KEY)
                ));
            }
            Ok(_) => {}
            Err(x) => err("wfp", x),
        }
        match self.state.clear() {
            Ok(true) => removed.push("session state files".into()),
            Ok(false) => {}
            Err(x) => err("state", x),
        }
        let already_clean = removed.is_empty() && errors.is_empty();
        Ok(RestoreReport {
            dry_run: false,
            removed,
            already_clean,
            errors,
            commands: vec![],
        })
    }

    async fn verify(&self, ctx: &OpCtx) -> Result<ProtectionReport> {
        if ctx.is_dry_run() {
            return Ok(ProtectionReport::unmeasured());
        }
        let o = self.observe()?;
        let (sess, extra) = match self.state.load() {
            Ok(s) => (s, None),
            Err(e) => (
                None,
                Some(LeakFinding {
                    kind: LeakKind::Other,
                    detail: format!("session file unreadable: {e}"),
                }),
            ),
        };
        let mut r = measure(&o, sess.as_ref());
        r.leaks.extend(extra);
        Ok(r)
    }

    async fn status(&self, ctx: &OpCtx) -> Result<NetStatus> {
        if ctx.is_dry_run() {
            return Ok(NetStatus {
                backend: "windows".into(),
                dry_run: true,
                measured: false,
                posture: Posture::Disarmed,
                tun_up: false,
                tun_name: None,
                routes_installed: false,
                dns_installed: false,
                relay_rules: 0,
            });
        }
        let o = self.observe()?;
        let sess = self.state.load().ok().flatten();
        Ok(net_status(&o, sess.as_ref(), "windows"))
    }
}
