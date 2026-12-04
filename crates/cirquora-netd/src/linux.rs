//! Linux backend: nftables kill switch (`table inet cirquora`), policy routing into a persistent TUN device,
//! resolver override. See `BACKENDS.md` for the contract and `docs/system-mode-linux.md` for the design,
//! the leak-lab results and what is only reasoned.
//!
//! * No shell, no `unsafe`: every effect is an argument-array command through [`OpCtx`] (`nft -f -` gets its
//!   script on stdin). The TUN is created with `ip tuntap add ... user <engine uid>`; the unprivileged daemon
//!   attaches to it with `TUNSETIFF`.
//! * Everything we create has a fixed name, so `restore` finds it with no state: nft table `inet cirquora`,
//!   policy rules with priorities 47400..=47499, route table 47471, interfaces `cirquora*` of kind `tun`,
//!   resolver header line in `/etc/resolv.conf`.
//! * `verify`/`status` MEASURE: `nft -j list table`, `ip -j ...`, resolver files.
//!
//! Layout: [`ruleset`] (nft scripts), [`netcfg`] (TUN/routes/DNS planning), [`measure`] (parsers).

pub mod measure;
pub mod netcfg;
pub mod ruleset;

use crate::backend::{NetBackend, OpOutcome};
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use crate::exec::{Cmd, CmdOutput, OpCtx};
use crate::proto::*;
use crate::validate::{validate_ifname, validate_relays};
use async_trait::async_trait;
use measure::*;
use netcfg::*;
use ruleset::*;

/// Environment variable that overrides the state directory (tests, non-default `state_dir` in `netd.json`).
pub const STATE_DIR_ENV: &str = "CIRQUORA_NETD_STATE_DIR";

pub struct LinuxBackend {
    state_dir: String,
    policy: crate::backend::BackendPolicy,
}

impl Default for LinuxBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxBackend {
    pub fn new() -> Self {
        // The override exists for development builds only: a root helper must not take its state directory from the
        // environment of whoever started it.
        let dir = std::env::var(STATE_DIR_ENV)
            .ok()
            .filter(|_| cfg!(debug_assertions))
            .filter(|d| crate::validate::validate_abs_path(d, "state dir").is_ok())
            .unwrap_or_else(|| crate::config::default_state_dir().to_string());
        Self {
            state_dir: dir,
            policy: Default::default(),
        }
    }
    pub fn with_state_dir(dir: impl Into<String>) -> Self {
        Self {
            state_dir: dir.into(),
            policy: Default::default(),
        }
    }
    pub fn with_policy(mut self, p: crate::backend::BackendPolicy) -> Self {
        self.policy = p;
        self
    }
    fn rules_opts(&self) -> RulesOpts {
        RulesOpts {
            engine_relays_only: self.policy.engine_egress
                == crate::config::EngineEgress::RelaysOnly,
        }
    }
    fn onlink(&self) -> bool {
        self.policy.lan_scope == crate::config::LanScope::OnLink
    }

    /// with `lan_scope = on_link` the LAN exemption is narrowed to the subnets the machine is directly
    /// connected to (measured from the main table now). Returns `(lan_exempt, lan_ranges)` to use.
    async fn effective_lan(
        &self,
        exempt: bool,
        ranges: &[Cidr],
        tun: &str,
        ctx: &OpCtx,
    ) -> Result<(bool, Vec<Cidr>)> {
        if !exempt || !self.onlink() || ctx.is_dry_run() {
            return Ok((exempt, ranges.to_vec()));
        }
        let mut routes = vec![];
        for six in [false, true] {
            let o = ctx
                .probe(ip_f(six, &["-j", "route", "show", "table", "main"]))
                .await?;
            if let Some(t) = ok_stdout(&o) {
                routes.extend(parse_routes(t)?);
            }
        }
        let eff = onlink_lan(ranges, &routes, tun);
        Ok((!eff.is_empty(), eff))
    }
    pub fn state_dir(&self) -> &str {
        &self.state_dir
    }
}

fn nft_view_cmd() -> Cmd {
    Cmd::new("nft", ["-j", "list", "table", FAMILY, TABLE])
}
fn nft_apply(script: String) -> Cmd {
    Cmd::new("nft", ["-f", "-"]).with_stdin(script)
}

fn ok_stdout(o: &CmdOutput) -> Option<&str> {
    (o.status == 0 && !o.dry_run).then_some(o.stdout.as_str())
}

/// Everything measured from the OS in one go (shared by `status`, `verify`, `teardown`, `restore`).
#[derive(Clone, Debug, Default)]
struct Snapshot {
    nft: Option<NftView>,
    tun_names: Vec<String>,
    link: LinkView,
    rules4: Vec<RuleView>,
    rules6: Vec<RuleView>,
    routes4: Vec<RouteView>,
    routes6: Vec<RouteView>,
    v6_available: bool,
    resolv: ResolvView,
    resolv_symlink: Option<String>,
    dns_mode: Option<DnsMode>,
    resolved_dns: Vec<String>,
    orig_exists: bool,
    link_target: Option<String>,
    resolv_fallback: Option<(String, bool)>,
    /// Device the kernel picks for an ordinary process / the engine uid towards a public address
    /// (`ip route get`, policy rules included). `None` = no route or unreachable.
    route_dev: Option<String>,
    route_dev_engine: Option<String>,
    engine_probed: bool,
    route6_dev: Option<String>,
}

/// Probe addresses for the effective routing measurement (documentation ranges: never LAN-exempt).
const PROBE_V4: &str = "192.0.2.1";
const PROBE_V6: &str = "2001:db8:ffff::1";

impl LinuxBackend {
    fn sf(&self, n: &str) -> String {
        state_file(&self.state_dir, n)
    }

    async fn cat_state(&self, ctx: &OpCtx, name: &str) -> Result<Option<String>> {
        let o = ctx.probe(Cmd::new("cat", [self.sf(name).as_str()])).await?;
        Ok(ok_stdout(&o).map(|s| s.to_string()))
    }

    async fn snapshot(&self, ctx: &OpCtx) -> Result<Snapshot> {
        let mut s = Snapshot::default();
        let o = ctx.probe(nft_view_cmd()).await?;
        if let Some(t) = ok_stdout(&o) {
            s.nft = Some(parse_nft(t)?);
        }
        // tun name(s): marker file and the nft set (validated; a tampered marker is ignored)
        let mut names: Vec<String> = vec![];
        if let Some(m) = self.cat_state(ctx, "tun.name").await? {
            names.push(m.trim().to_string());
        }
        if let Some(v) = &s.nft {
            names.extend(v.tun_names.iter().cloned());
        }
        names.retain(|n| validate_ifname(n).is_ok());
        names.dedup();
        s.tun_names = names;
        if let Some(n) = s.tun_names.first() {
            let o = ctx
                .probe(ip(&["-d", "-j", "addr", "show", "dev", n]))
                .await?;
            if let Some(t) = ok_stdout(&o) {
                s.link = parse_addr(t)?;
            }
        }
        let in_band = |v: Vec<RuleView>| -> Vec<RuleView> {
            v.into_iter()
                .filter(|r| PRIO_BAND.contains(&r.prio))
                .collect()
        };
        let o = ctx.probe(ip(&["-j", "rule", "show"])).await?;
        if let Some(t) = ok_stdout(&o) {
            s.rules4 = in_band(parse_rules(t)?);
        }
        let t = ROUTE_TABLE.to_string();
        let o = ctx.probe(ip(&["-j", "route", "show", "table", &t])).await?;
        if let Some(x) = ok_stdout(&o) {
            s.routes4 = parse_routes(x)?;
        }
        let o = ctx.probe(ip(&["-6", "-j", "rule", "show"])).await?;
        if let Some(x) = ok_stdout(&o) {
            s.v6_available = true;
            s.rules6 = in_band(parse_rules(x)?);
            let o = ctx
                .probe(ip(&["-6", "-j", "route", "show", "table", &t]))
                .await?;
            if let Some(x) = ok_stdout(&o) {
                s.routes6 = parse_routes(x)?;
            }
        }
        // effective routing, measured with the kernel's own route lookup (not inferred from table contents)
        if !s.rules4.is_empty() || s.link.exists {
            let o = ctx.probe(ip(&["-j", "route", "get", PROBE_V4])).await?;
            s.route_dev = ok_stdout(&o).and_then(parse_route_get);
            if let Some(u) = engine_uid_of(&s.rules4) {
                s.engine_probed = true;
                let o = ctx
                    .probe(ip(&["-j", "route", "get", PROBE_V4, "uid", &u.to_string()]))
                    .await?;
                s.route_dev_engine = ok_stdout(&o).and_then(parse_route_get);
            }
            if s.v6_available {
                let o = ctx
                    .probe(ip(&["-6", "-j", "route", "get", PROBE_V6]))
                    .await?;
                s.route6_dev = ok_stdout(&o).and_then(parse_route_get);
            }
        }
        // resolver
        let o = ctx.probe(Cmd::new("cat", [RESOLV_CONF])).await?;
        if let Some(x) = ok_stdout(&o) {
            s.resolv = parse_resolv(x);
        }
        let o = ctx.probe(Cmd::new("readlink", [RESOLV_CONF])).await?;
        if let Some(x) = ok_stdout(&o) {
            let t = x.trim();
            if !t.is_empty() {
                s.resolv_symlink = Some(t.to_string());
            }
        }
        s.dns_mode = self
            .cat_state(ctx, "dns.mode")
            .await?
            .and_then(|m| match m.trim() {
                "file" => Some(DnsMode::File),
                "resolved" => Some(DnsMode::Resolved),
                _ => None,
            });
        if s.dns_mode == Some(DnsMode::Resolved) {
            if let Some(n) = s.tun_names.first() {
                let o = ctx.probe(Cmd::new("resolvectl", ["dns", n])).await;
                if let Ok(o) = o {
                    if let Some(x) = ok_stdout(&o) {
                        s.resolved_dns = parse_resolvectl_dns(x);
                    }
                }
            }
        }
        let o = ctx
            .probe(Cmd::new(
                "test",
                ["-e", self.sf("resolv.conf.orig").as_str()],
            ))
            .await?;
        s.orig_exists = o.status == 0 && !o.dry_run;
        if s.resolv.managed && !s.orig_exists {
            for (path, symlink) in RESOLV_FALLBACKS {
                let o = ctx.probe(Cmd::new("test", ["-e", path])).await?;
                if o.status == 0 {
                    s.resolv_fallback = Some((path.to_string(), *symlink));
                    break;
                }
            }
        }
        s.link_target = self
            .cat_state(ctx, "resolv.link")
            .await?
            .map(|t| t.trim().to_string())
            .filter(|t| crate::validate::validate_abs_path(t, "resolv link").is_ok());
        Ok(s)
    }

    /// DNS mode used when planning `prepare`: systemd-resolved only when resolv.conf is its stub/symlink
    /// AND `resolvectl` exists.
    async fn detect_dns_mode(&self, ctx: &OpCtx, symlink_target: &Option<String>) -> DnsMode {
        let via_resolved = symlink_target
            .as_deref()
            .map(|t| t.contains("/systemd/resolve/"))
            .unwrap_or(false);
        if !via_resolved {
            return DnsMode::File;
        }
        match ctx.probe(Cmd::new("resolvectl", ["--version"])).await {
            Ok(o) if o.status == 0 => DnsMode::Resolved,
            _ => DnsMode::File,
        }
    }

    fn posture_of(s: &Snapshot) -> Posture {
        match &s.nft {
            None => Posture::Disarmed,
            Some(v) if !v.present => Posture::Disarmed,
            Some(v) if v.tun_permitted() => Posture::Armed,
            Some(_) => Posture::Blocking,
        }
    }

    fn tun_has_dns(s: &Snapshot, ns: &str) -> bool {
        let Ok(ip) = ns.parse() else { return false };
        s.link
            .addrs
            .iter()
            .filter_map(|a| a.parse::<Cidr>().ok())
            .any(|c| c.network().contains(ip))
    }

    fn report(s: &Snapshot) -> ProtectionReport {
        let mut r = ProtectionReport::unmeasured();
        r.measured = true;
        r.posture = Self::posture_of(s);
        let mut leaks: Vec<LeakFinding> = vec![];
        if let Some(v) = s.nft.as_ref().filter(|v| v.present) {
            r.rules_present = true;
            r.rules_active =
                v.hooked_drop("output") && v.hooked_drop("input") && v.hooked_drop("forward");
            r.default_deny = v.has_tag(CH_OUT, TAG_DENY) && v.has_tag(CH_IN, TAG_DENY);
            r.udp_blocked = v.has_tag(CH_OUT, TAG_UDP_DROP);
            r.ipv6_blocked = v.has_tag(CH_OUT, TAG_V6_DROP);
            r.relay_rules = v.relays.len() as u32;
            r.blocked_udp_packets = v.counters.get(CTR_UDP).copied();
            if !r.rules_active {
                leaks.push(LeakFinding {
                    kind: LeakKind::RuleMissing,
                    detail: "output/input/forward chains are not all hooked with policy drop"
                        .into(),
                });
            }
            if !r.default_deny {
                leaks.push(LeakFinding {
                    kind: LeakKind::RuleMissing,
                    detail: "default-deny rule missing".into(),
                });
            }
            for d in v.foreign_accepts() {
                leaks.push(LeakFinding {
                    kind: LeakKind::Other,
                    detail: d,
                });
            }
        }
        // tunnel part (only meaningful when a TUN of ours exists)
        let tun = s.tun_names.first().map(String::as_str);
        if s.link.exists && s.link.kind.as_deref() == Some("tun") {
            r.tun_up = s.link.up && !s.link.addrs.is_empty();
        }
        if let Some(tun) = tun.filter(|_| s.link.exists) {
            let def4 = s.rules4.iter().any(|x| x.prio == PRIO_DEFAULT);
            let eng = s
                .rules4
                .iter()
                .any(|x| x.prio == PRIO_ENGINE || x.prio == PRIO_ENGINE_MARK);
            let tun_default4 = s
                .routes4
                .iter()
                .any(|x| x.dst == "default" && x.dev.as_deref() == Some(tun));
            let v6_ok = !s.v6_available
                || (s.rules6.iter().any(|x| x.prio == PRIO_DEFAULT)
                    && s.routes6.iter().any(|x| {
                        x.dst == "default"
                            && (x.dev.as_deref() == Some(tun)
                                || x.kind.as_deref() == Some("unreachable"))
                    }));
            let eff_default = s.route_dev.as_deref() == Some(tun);
            let eff_engine = !s.engine_probed
                || s.route_dev_engine
                    .as_deref()
                    .map(|d| d != tun)
                    .unwrap_or(false);
            // IPv6: unreachable (no route) or the TUN, never a physical interface
            let eff_v6 = s.route6_dev.as_deref().map(|d| d == tun).unwrap_or(true);
            r.routes_ok =
                def4 && eng && tun_default4 && v6_ok && eff_default && eff_engine && eff_v6;
            if def4 && !eff_default {
                leaks.push(LeakFinding {
                    kind: LeakKind::RouteBypass,
                    detail: format!(
                        "an ordinary process is routed via {} instead of {tun}",
                        s.route_dev.as_deref().unwrap_or("no route")
                    ),
                });
            }
            if !eff_v6 {
                leaks.push(LeakFinding {
                    kind: LeakKind::Ipv6,
                    detail: format!(
                        "IPv6 is routed via {} (expected the TUN or no route)",
                        s.route6_dev.as_deref().unwrap_or("?")
                    ),
                });
            }
            if s.routes4.iter().any(|x| x.dst != "default")
                || s.routes6.iter().any(|x| x.dst != "default")
            {
                leaks.push(LeakFinding {
                    kind: LeakKind::RouteBypass,
                    detail: format!("unexpected route in table {ROUTE_TABLE}"),
                });
            }
            if def4 && !tun_default4 {
                leaks.push(LeakFinding {
                    kind: LeakKind::RouteBypass,
                    detail: format!("table {ROUTE_TABLE} has no default route via {tun}"),
                });
            }
            if r.ipv6_blocked
                && s.routes6
                    .iter()
                    .any(|x| x.dst == "default" && x.kind.as_deref() != Some("unreachable"))
            {
                leaks.push(LeakFinding {
                    kind: LeakKind::Ipv6,
                    detail: "IPv6 default route present while IPv6 is blocked".into(),
                });
            }
            // resolver
            match s.dns_mode {
                Some(DnsMode::File) => {
                    r.dns_ok = s.resolv.managed
                        && s.resolv.nameservers.len() == 1
                        && Self::tun_has_dns(s, &s.resolv.nameservers[0]);
                    if !s.resolv.managed {
                        leaks.push(LeakFinding {
                            kind: LeakKind::Dns,
                            detail: "/etc/resolv.conf is not the managed file".into(),
                        });
                    } else if let Some(bad) = s
                        .resolv
                        .nameservers
                        .iter()
                        .find(|n| !Self::tun_has_dns(s, n))
                    {
                        leaks.push(LeakFinding {
                            kind: LeakKind::Dns,
                            detail: format!("resolver {bad} is outside the TUN subnet"),
                        });
                    }
                }
                Some(DnsMode::Resolved) => {
                    r.dns_ok = !s.resolved_dns.is_empty()
                        && s.resolved_dns.iter().all(|n| Self::tun_has_dns(s, n));
                    if !r.dns_ok {
                        leaks.push(LeakFinding {
                            kind: LeakKind::Dns,
                            detail: "systemd-resolved link DNS is not the TUN resolver".into(),
                        });
                    }
                }
                None => {}
            }
        }
        r.leaks = leaks;
        r
    }

    /// Facts for `status`: the TUN name comes from the marker/nft set, never guessed.
    fn status_of(s: &Snapshot) -> NetStatus {
        let posture = Self::posture_of(s);
        NetStatus {
            backend: "linux".into(),
            dry_run: false,
            measured: true,
            posture,
            tun_up: s.link.exists && s.link.up,
            tun_name: s.tun_names.first().cloned().filter(|_| s.link.exists),
            routes_installed: s.rules4.iter().any(|x| x.prio == PRIO_DEFAULT)
                || !s.routes4.is_empty(),
            dns_installed: s.resolv.managed || s.dns_mode == Some(DnsMode::Resolved),
            relay_rules: s.nft.as_ref().map(|v| v.relays.len() as u32).unwrap_or(0),
        }
    }

    async fn require_armed(&self, op: &str, ctx: &OpCtx) -> Result<Option<NftView>> {
        if ctx.is_dry_run() {
            return Ok(None);
        }
        let o = ctx.probe(nft_view_cmd()).await?;
        match ok_stdout(&o) {
            Some(t) => Ok(Some(parse_nft(t)?)),
            None => Err(NetdError::backend(
                op,
                "kill switch is not armed (table inet cirquora is absent)",
            )),
        }
    }

    async fn gather_observed(&self, plan: &NetPlan, ctx: &OpCtx) -> Result<Observed> {
        let mut obs = Observed {
            v6_available: true,
            ..Default::default()
        };
        if ctx.is_dry_run() {
            return Ok(obs);
        }
        let s = self.snapshot(ctx).await?;
        // the snapshot looked at the marker's TUN; the plan's TUN may differ (adopt only a tun of that name)
        if s.tun_names.first().map(String::as_str) == Some(plan.tun_name.as_str()) {
            obs.link = s.link.clone();
        } else {
            let o = ctx
                .probe(ip(&["-d", "-j", "addr", "show", "dev", &plan.tun_name]))
                .await?;
            if let Some(t) = ok_stdout(&o) {
                obs.link = parse_addr(t)?;
            }
        }
        if obs.link.exists && obs.link.kind.as_deref() != Some("tun") {
            return Err(NetdError::backend(
                "prepare",
                format!(
                    "interface {} exists and is not a tun device; refusing to adopt it",
                    plan.tun_name
                ),
            ));
        }
        obs.rules4 = s.rules4;
        obs.rules6 = s.rules6;
        obs.routes4 = s.routes4;
        obs.routes6 = s.routes6;
        obs.v6_available = s.v6_available;
        obs.resolv = s.resolv;
        obs.resolv_symlink = s.resolv_symlink.clone();
        obs.dns_mode = self.detect_dns_mode(ctx, &s.resolv_symlink).await;
        Ok(obs)
    }

    fn teardown_obs(&self, s: &Snapshot, extra_names: Vec<String>) -> TeardownObs {
        let mut names = s.tun_names.clone();
        names.extend(extra_names);
        names.sort();
        names.dedup();
        TeardownObs {
            tun_names: names,
            rules4: s.rules4.clone(),
            rules6: if s.v6_available {
                s.rules6.clone()
            } else {
                vec![]
            },
            v6_available: s.v6_available,
            dns_mode: s.dns_mode,
            resolv_managed: s.resolv.managed,
            resolv_link_target: s.link_target.clone(),
            resolv_fallback: s.resolv_fallback.clone(),
            orig_exists: s.orig_exists,
        }
    }
}

#[async_trait]
impl NetBackend for LinuxBackend {
    fn name(&self) -> &'static str {
        "linux"
    }

    async fn capabilities(&self, ctx: &OpCtx) -> Result<Capabilities> {
        let mut caps = Capabilities {
            backend: "linux".into(),
            can_arm: false,
            can_tun: false,
            persistent_rules: false,
            notes: vec![],
        };
        let uid = ctx.probe(Cmd::new("id", ["-u"])).await?;
        let nft = ctx.probe(Cmd::new("nft", ["--version"])).await?;
        let iproute = ctx.probe(Cmd::new("ip", ["-V"])).await?;
        let tun = ctx.probe(Cmd::new("test", ["-c", "/dev/net/tun"])).await?;
        if ctx.is_dry_run() {
            caps.notes
                .push("dry-run: capabilities were not probed".into());
            return Ok(caps);
        }
        if uid.stdout.trim() != "0" {
            return Err(NetdError::Permission(
                "cirquora-netd must run as root (it changes firewall, routes and DNS)".into(),
            ));
        }
        if nft.status != 0 {
            return Err(NetdError::Unsupported(
                "nft failed to run: install nftables".into(),
            ));
        }
        let ver = nft
            .stdout
            .split_whitespace()
            .find_map(|w| w.strip_prefix('v'))
            .map(|v| {
                v.split('.')
                    .filter_map(|p| p.parse::<u32>().ok())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if ver.len() >= 2 && (ver[0], ver[1]) < (0, 9) {
            return Err(NetdError::Unsupported(format!(
                "nftables {} is too old (need 0.9 or newer)",
                nft.stdout.trim()
            )));
        }
        if iproute.status != 0 {
            return Err(NetdError::Unsupported("ip (iproute2) failed to run".into()));
        }
        caps.can_arm = true;
        caps.persistent_rules = true;
        caps.can_tun = tun.status == 0;
        if !caps.can_tun {
            caps.notes.push(
                "/dev/net/tun is missing (load the tun module / pass --device /dev/net/tun)".into(),
            );
        }
        caps.notes.push(
            "boot persistence needs the cirquora-netd-reapply systemd unit (deploy/netd); the plan itself is persisted by the helper"
                .into(),
        );
        Ok(caps)
    }

    async fn arm_protection(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        let mut eff = plan.clone();
        let (ex, ranges) = self
            .effective_lan(plan.lan_exempt, &plan.lan_ranges, &plan.tun_name, ctx)
            .await?;
        eff.lan_exempt = ex;
        eff.lan_ranges = ranges;
        let opts = self.rules_opts();
        let script = arm_script_with(&eff, opts)?;
        if !ctx.is_dry_run() {
            let o = ctx.probe(nft_view_cmd()).await?;
            if let Some(t) = ok_stdout(&o) {
                let v = parse_nft(t)?;
                let mut want_relays = eff.relay_allowlist.clone();
                want_relays.sort();
                want_relays.dedup();
                // intact = same plan fingerprint, same relay set, hooked with policy drop, and exactly the
                // rules the script would create (a deleted or added rule changes the per-chain tag counts)
                if v.fingerprint.as_deref() == Some(fingerprint_with(&eff, opts).as_str())
                    && v.relays == want_relays
                    && v.hooked_drop("output")
                    && v.tag_counts() == expected_tag_counts(&script)
                {
                    return Ok(OpOutcome::unchanged().note("ruleset already in place"));
                }
            }
        }
        ctx.run(nft_apply(script)).await?;
        Ok(OpOutcome::changed().note("one atomic nft transaction (table inet cirquora)"))
    }

    async fn quick_posture(&self, ctx: &OpCtx) -> Result<Posture> {
        if ctx.is_dry_run() {
            return Ok(Posture::Disarmed);
        }
        let o = ctx.probe(nft_view_cmd()).await?;
        Ok(match ok_stdout(&o) {
            Some(t) => {
                let v = parse_nft(t)?;
                if !v.present {
                    Posture::Disarmed
                } else if v.tun_permitted() {
                    Posture::Armed
                } else {
                    Posture::Blocking
                }
            }
            None => Posture::Disarmed,
        })
    }

    async fn emergency_block(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        // Plan-independent: works with a corrupt/unknown/newer state file and without any identity.
        ctx.run(nft_apply(emergency_script())).await?;
        Ok(OpOutcome::changed().note(
            "EMERGENCY default-deny installed (loopback + DHCP/ND only); the persisted plan was NOT applied",
        ))
    }

    async fn open_tun(&self, ctx: &OpCtx) -> Result<crate::tunfd::TunEndpoint> {
        if ctx.is_dry_run() {
            ctx.record(
                "open",
                "/dev/net/tun + ioctl TUNSETIFF (IFF_TUN|IFF_NO_PI) on the prepared device",
            );
            return Err(NetdError::Unsupported(
                "dry-run: no TUN to hand over".into(),
            ));
        }
        let name = self
            .cat_state(ctx, "tun.name")
            .await?
            .map(|s| s.trim().to_string())
            .filter(|n| validate_ifname(n).is_ok())
            .ok_or_else(|| {
                NetdError::Order(
                    "no TUN is prepared (tun.name marker missing): run prepare first".into(),
                )
            })?;
        ctx.record(
            "open",
            format!("/dev/net/tun + ioctl TUNSETIFF {name} (IFF_TUN|IFF_NO_PI)"),
        );
        #[cfg(target_os = "linux")]
        {
            let fd = crate::tunfd::attach_linux_tun(&name).map_err(|e| {
                NetdError::backend(
                    "open_tun",
                    format!("attaching to {name}: {e} (is another process already attached to the device?)"),
                )
            })?;
            Ok(crate::tunfd::TunEndpoint::Fd {
                fd,
                framing: TunFraming::Raw,
                name,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = name;
            Err(NetdError::Unsupported(
                "the Linux TUN can only be opened on Linux".into(),
            ))
        }
    }

    async fn update_relay_allowlist(&self, relays: &[RelayAddr], ctx: &OpCtx) -> Result<OpOutcome> {
        validate_relays(relays)?;
        let view = self.require_armed("update_relay_allowlist", ctx).await?;
        if let Some(v) = &view {
            let mut want = relays.to_vec();
            want.sort();
            want.dedup();
            if v.relays == want {
                return Ok(OpOutcome::unchanged());
            }
        }
        ctx.run(nft_apply(relays_script(relays))).await?;
        Ok(OpOutcome::changed())
    }

    async fn block(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        let v = self.require_armed("block", ctx).await?;
        if let Some(v) = &v {
            if !v.tun_permitted() {
                return Ok(OpOutcome::unchanged());
            }
        }
        ctx.run(nft_apply(block_script())).await?;
        Ok(OpOutcome::changed())
    }

    async fn unblock(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        let v = self.require_armed("unblock", ctx).await?;
        if let Some(v) = &v {
            if v.tun_permitted() {
                return Ok(OpOutcome::unchanged());
            }
        }
        ctx.run(nft_apply(unblock_script())).await?;
        Ok(OpOutcome::changed())
    }

    async fn prepare(&self, plan: &NetPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        plan.validate()?;
        if plan.identity.uid.is_none() && plan.identity.gid.is_none() {
            return Err(NetdError::Invalid(
                "linux prepare needs identity.uid or identity.gid so the engine's own egress can bypass the TUN".into(),
            ));
        }
        let obs = self.gather_observed(plan, ctx).await?;
        let mut eff_plan = plan.clone();
        let (ex, ranges) = self
            .effective_lan(plan.lan_exempt, &plan.lan_ranges, &plan.tun_name, ctx)
            .await?;
        eff_plan.lan_exempt = ex;
        eff_plan.lan_ranges = ranges;
        let planned = plan_prepare(&eff_plan, &obs, &self.state_dir);
        let mut changed = false;
        for c in planned.cmds {
            // marker writes and `install -d` are cheap and always issued; only count real network changes
            let counts = c.program == "ip" || c.program == "resolvectl" || c.program == "cp";
            ctx.run(c).await?;
            changed |= counts;
        }
        let mut out = if changed || ctx.is_dry_run() {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        };
        for n in planned.notes {
            out = out.note(n);
        }
        Ok(out)
    }

    async fn teardown(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        let (tobs, existed) = if ctx.is_dry_run() {
            (TeardownObs::assumed(), true)
        } else {
            let s = self.snapshot(ctx).await?;
            let mut t = self.teardown_obs(&s, vec![]);
            // only a TUN that really exists counts as something to remove (the nft set / marker may name a
            // device that is already gone)
            if !s.link.exists {
                t.tun_names.clear();
            }
            let existed = s.link.exists
                || !t.rules4.is_empty()
                || !t.rules6.is_empty()
                || !s.routes4.is_empty()
                || !s.routes6.is_empty()
                || t.resolv_managed
                || t.dns_mode.is_some();
            (t, existed)
        };
        let mut notes = vec![];
        let cmds = plan_teardown(&tobs, &self.state_dir, &mut notes);
        // The kill switch is never touched here. Errors on individual steps are tolerated only for the
        // "already gone" exit codes declared in the commands themselves.
        for c in cmds {
            ctx.run(c).await?;
        }
        let mut out = if existed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        };
        for n in notes {
            out = out.note(n);
        }
        Ok(out)
    }

    async fn disarm(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if !ctx.is_dry_run() {
            let o = ctx.probe(nft_view_cmd()).await?;
            if o.status != 0 {
                return Ok(OpOutcome::unchanged());
            }
        }
        ctx.run(Cmd::new("nft", ["delete", "table", FAMILY, TABLE]))
            .await?;
        Ok(OpOutcome::changed()
            .note("boot persistence is the helper's persisted plan, cleared by the engine"))
    }

    async fn restore(&self, ctx: &OpCtx) -> Result<RestoreReport> {
        let mut rep = RestoreReport {
            dry_run: ctx.is_dry_run(),
            ..Default::default()
        };
        let (tobs, nft_present) = if ctx.is_dry_run() {
            (TeardownObs::assumed(), true)
        } else {
            let s = match self.snapshot(ctx).await {
                Ok(s) => s,
                Err(e) => {
                    rep.errors.push(format!("measuring current state: {e}"));
                    Snapshot::default()
                }
            };
            // only interfaces RECORDED by us are removed: the `tun.name` marker in the (validated, root-owned)
            // state dir and the `tun_ifname` set of our own nft table. An interface that merely looks like ours
            // (`cirquora*`, kind tun) is left alone: a root tool must not delete what an unprivileged user can
            // create under that name.
            let extra: Vec<String> = vec![];
            let present = s.nft.as_ref().map(|v| v.present).unwrap_or(false);
            let mut t = self.teardown_obs(&s, extra);
            // only delete names that really are interfaces (a stale marker must not produce errors)
            if !t.tun_names.is_empty() {
                let mut real = vec![];
                for n in &t.tun_names {
                    if let Ok(o) = ctx.probe(ip(&["-d", "-j", "addr", "show", "dev", n])).await {
                        if o.status == 0 {
                            real.push(n.clone());
                        }
                    }
                }
                t.tun_names = real;
            }
            // report what exists (what we are about to remove)
            if present {
                rep.removed.push(format!("nft table {FAMILY} {TABLE}"));
            }
            for r in &t.rules4 {
                rep.removed
                    .push(format!("ip rule priority {} (ipv4)", r.prio));
            }
            for r in &t.rules6 {
                rep.removed
                    .push(format!("ip rule priority {} (ipv6)", r.prio));
            }
            if !s.routes4.is_empty() || !s.routes6.is_empty() {
                rep.removed.push(format!("routes in table {ROUTE_TABLE}"));
            }
            for n in &t.tun_names {
                rep.removed.push(format!("interface {n}"));
            }
            if t.resolv_managed || t.dns_mode.is_some() {
                rep.removed.push("resolver override".into());
            }
            (t, present)
        };
        let mut notes = vec![];
        let mut cmds = plan_teardown(&tobs, &self.state_dir, &mut notes);
        cmds.push(Cmd::new("nft", ["delete", "table", FAMILY, TABLE]).allow_codes(&[1]));
        // The persisted plan must go too, or the boot unit would re-arm the kill switch the user just removed
        // (the engine clears it as well when it drives restore; the daemonless binary may not know the dir).
        let plan = self.sf("protection.json");
        let tmp = self.sf("protection.json.tmp");
        cmds.push(Cmd::new("rm", ["-f", plan.as_str(), tmp.as_str()]));
        let _ = nft_present;
        for c in cmds {
            if let Err(e) = ctx.run(c).await {
                rep.errors.push(e.to_string());
            }
        }
        rep.errors.extend(
            notes
                .into_iter()
                .filter(|n| n.contains("run your network manager")),
        );
        rep.commands = vec![]; // filled by the engine from the OpCtx log
        rep.already_clean = !ctx.is_dry_run() && rep.removed.is_empty() && rep.errors.is_empty();
        Ok(rep)
    }

    async fn verify(&self, ctx: &OpCtx) -> Result<ProtectionReport> {
        if ctx.is_dry_run() {
            return Ok(ProtectionReport::unmeasured());
        }
        let s = self.snapshot(ctx).await?;
        Ok(Self::report(&s))
    }

    async fn status(&self, ctx: &OpCtx) -> Result<NetStatus> {
        if ctx.is_dry_run() {
            return Ok(NetStatus {
                backend: "linux".into(),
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
        let s = self.snapshot(ctx).await?;
        Ok(Self::status_of(&s))
    }
}

#[cfg(test)]
mod tests;
