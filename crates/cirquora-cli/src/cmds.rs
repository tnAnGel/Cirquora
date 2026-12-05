use crate::args::*;
use crate::error::CliError;
use crate::fmt;
use cirquora_core::{
    ActivityEvent, AppSettings, EngineState, GroupConfig, GroupId, LogLevel, Overridable, ProxyId,
};
use cirquora_ipc::{
    ActivityQueryParams, ClientConfig, Command, Endpoint, Event, ExportResult, ImportResult,
    IpcClient, OverviewDto, ProfileFormat, ProxyView, RotateResultDto, StatsExitIpsPage,
    StatsExportFormat, StatsExportResult, Topic, VersionInfo,
};
use serde_json::{json, Value};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::Duration;
use tokio::task::JoinSet;

const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

pub struct Ctx {
    pub json: bool,
    pub color: bool,
    pub quiet: bool,
    pub verbose: u8,
    pub endpoint: Endpoint,
    pub timeout: Option<u64>,
    /// The installed background service (privilege separation), when `--socket`/`CIRQUORA_SOCKET`
    /// were not given and a root-owned `service.json` exists. `cirquora system ...` talks to it; everything else
    /// stays with the user's own daemon.
    pub service: Option<cirquora_system::service::ServiceConfig>,
}

impl Ctx {
    pub(crate) fn secs(&self, default: u64) -> Duration {
        Duration::from_secs(self.timeout.unwrap_or(default).max(1))
    }

    pub(crate) async fn connect(&self, default_timeout: u64) -> Result<IpcClient, CliError> {
        let cfg = ClientConfig {
            connect_timeout: Duration::from_secs(self.timeout.unwrap_or(5).clamp(1, 30)),
            request_timeout: self.secs(default_timeout),
            ..ClientConfig::default()
        };
        if self.verbose > 0 {
            eprintln!("connecting to {}", self.endpoint.display());
        }
        Ok(IpcClient::connect_with(&self.endpoint, cfg).await?)
    }

    /// Client for `cirquora system ...`: the background service when it is installed (its socket belongs to the
    /// engine account and is pinned), else the usual endpoint.
    pub(crate) async fn connect_system(&self, default_timeout: u64) -> Result<IpcClient, CliError> {
        let Some(svc) = &self.service else {
            return self.connect(default_timeout).await;
        };
        let ep = Endpoint::from_path(svc.ipc_socket());
        if self.verbose > 0 {
            eprintln!("connecting to the background service at {}", ep.display());
        }
        let policy = cirquora_ipc::ServicePolicy {
            server_uids: svc.engine_uids.clone(),
            client_uids: vec![],
        };
        Ok(IpcClient::connect_service(&ep, &policy).await?)
    }

    /// Like [`Ctx::connect_system`] with an explicit client configuration (the long `system connect` call).
    pub(crate) async fn connect_system_with(
        &self,
        cfg: ClientConfig,
    ) -> Result<IpcClient, CliError> {
        match &self.service {
            // The service transport has no per-call config; the long timeout is applied per request.
            Some(_) => self.connect_system(120).await,
            None => Ok(IpcClient::connect_with(&self.endpoint, cfg).await?),
        }
    }

    /// Authorise the next "protection off" / "restore" step with the gateway (a user action: the gateway checks
    /// our uid on its control socket). No-op without a service. Errors are reported, never swallowed: without the
    /// grant the service cannot remove the kill switch.
    #[cfg(unix)]
    pub(crate) async fn authorize(
        &self,
        kind: cirquora_system::gateway::GrantKind,
    ) -> Result<(), CliError> {
        let Some(svc) = &self.service else {
            return Ok(());
        };
        let r = cirquora_system::gateway::unix::request_grant(
            std::path::Path::new(&svc.control_socket()),
            &svc.controller_uids,
            kind,
            // A hardened helper (`require_off_confirmation`) wants the root-minted one-time token of
            // `cirquora-netd confirm`; hand it over when the operator has one.
            std::env::var("CIRQUORA_OFF_TOKEN")
                .ok()
                .filter(|t| !t.is_empty()),
        )
        .await
        .map_err(|e| {
            let msg = format!("cannot reach the Cirquora gateway to authorise this: {e}");
            // A gateway that is stopped or crashed ("no such socket" / "connection refused") is a different case
            // from a refusal: `system restore` must still be able to fall back to the daemonless restore.
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) {
                CliError::NotRunning(msg)
            } else {
                CliError::Usage(msg)
            }
        })?;
        if r.ok {
            Ok(())
        } else {
            Err(CliError::Usage(format!(
                "the gateway refused the authorisation: {}",
                r.error.unwrap_or_default()
            )))
        }
    }
    #[cfg(not(unix))]
    pub(crate) async fn authorize(
        &self,
        _kind: cirquora_system::gateway::GrantKind,
    ) -> Result<(), CliError> {
        Ok(())
    }

    pub(crate) fn print_json(&self, v: &Value) {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    }

    pub(crate) fn info(&self, s: impl AsRef<str>) {
        if !self.quiet {
            println!("{}", s.as_ref());
        }
    }
}

pub async fn run(cli: Cli) -> Result<(), CliError> {
    let explicit = cli.socket.is_some() || std::env::var_os("CIRQUORA_SOCKET").is_some();
    let endpoint = cli
        .socket
        .clone()
        .or_else(|| std::env::var_os("CIRQUORA_SOCKET").map(Into::into))
        .map(Endpoint::from_path)
        .unwrap_or_else(Endpoint::default_for_user);
    let service = if explicit {
        None
    } else {
        cirquora_system::service::ServiceConfig::load(std::path::Path::new(
            cirquora_system::service::default_service_config_path(),
        ))
        .ok()
    };
    let color = !cli.no_color
        && !cli.json
        && std::env::var_os("NO_COLOR").is_none()
        && std::io::stdout().is_terminal();
    let ctx = Ctx {
        json: cli.json,
        color,
        quiet: cli.quiet,
        verbose: cli.verbose,
        endpoint,
        timeout: cli.timeout,
        service,
    };
    match cli.cmd {
        Cmd::Status => status(&ctx).await,
        Cmd::List(a) => list(&ctx, a).await,
        Cmd::Start(a) => start(&ctx, a).await,
        Cmd::Stop(a) => stop(&ctx, a).await,
        Cmd::Rotate(a) => rotate(&ctx, a).await,
        Cmd::Inspect(a) => inspect(&ctx, a).await,
        Cmd::Config(c) => config(&ctx, c).await,
        Cmd::Groups(g) => groups(&ctx, g).await,
        Cmd::Logs(a) => logs(&ctx, a).await,
        Cmd::Geoip(g) => geoip(&ctx, g).await,
        Cmd::Stats(a) => stats(&ctx, a).await,
        Cmd::System(c) => crate::system::run(&ctx, c).await,
        Cmd::Version => version(&ctx).await,
        Cmd::Daemon(DaemonCmd::Stop) => daemon_stop(&ctx).await,
    }
}

pub(crate) async fn call<T: serde::de::DeserializeOwned>(
    c: &IpcClient,
    cmd: Command,
) -> Result<T, CliError> {
    Ok(c.call(cmd).await?)
}

// ------------------------------------------------------------------ helpers

fn engine_text(s: &EngineState) -> String {
    match s {
        EngineState::Stopped => "stopped".into(),
        EngineState::Bootstrapping { percent, .. } => format!("bootstrapping {percent}%"),
        EngineState::Ready => "ready".into(),
        EngineState::Failed { reason } => format!("failed: {reason}"),
        EngineState::Stopping => "stopping".into(),
    }
}

fn kind_text(k: cirquora_core::EngineKind) -> &'static str {
    match k {
        cirquora_core::EngineKind::Mock => "mock",
        cirquora_core::EngineKind::Arti => "arti",
        cirquora_core::EngineKind::CTor => "c-tor",
    }
}

fn short(id: &ProxyId) -> String {
    id.as_str().chars().take(8).collect()
}

fn dash<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "-".into())
}

fn group_name(groups: &[GroupConfig], id: &Option<GroupId>) -> String {
    id.as_ref()
        .map(|g| {
            groups
                .iter()
                .find(|x| &x.id == g)
                .map(|x| x.name.clone())
                .unwrap_or_else(|| g.to_string())
        })
        .unwrap_or_else(|| "-".into())
}

fn exit_country(v: &ProxyView) -> Option<String> {
    v.status
        .exit
        .as_ref()
        .and_then(|e| e.country.as_ref())
        .map(|c| c.to_string())
}

fn exit_ip(v: &ProxyView) -> Option<String> {
    v.status
        .exit
        .as_ref()
        .and_then(|e| e.ip.as_ref())
        .map(|c| c.to_string())
}

/// `unique` / `DUP` (measured duplicate) / `-` (unknown or not applicable).
fn unique_text(v: &ProxyView) -> &'static str {
    match v.status.exit_unique {
        Some(true) => "unique",
        Some(false) => "DUP",
        None => "-",
    }
}

fn find_group<'a>(groups: &'a [GroupConfig], s: &str) -> Result<&'a GroupConfig, CliError> {
    if let Some(g) = groups.iter().find(|g| g.id.as_str() == s) {
        return Ok(g);
    }
    let by_name: Vec<_> = groups.iter().filter(|g| g.name == s).collect();
    match by_name.len() {
        1 => return Ok(by_name[0]),
        n if n > 1 => {
            return Err(CliError::Usage(format!(
                "group name '{s}' is ambiguous; use its id"
            )))
        }
        _ => {}
    }
    if s.len() >= 4 {
        let p: Vec<_> = groups
            .iter()
            .filter(|g| g.id.as_str().starts_with(s))
            .collect();
        if p.len() == 1 {
            return Ok(p[0]);
        }
    }
    Err(CliError::Daemon {
        code: "not_found".into(),
        message: format!("group '{s}' not found"),
    })
}

fn find_proxy<'a>(all: &'a [ProxyView], s: &str) -> Result<&'a ProxyView, CliError> {
    if let Some(p) = all.iter().find(|p| p.config.id.as_str() == s) {
        return Ok(p);
    }
    let by_name: Vec<_> = all.iter().filter(|p| p.config.name == s).collect();
    match by_name.len() {
        1 => return Ok(by_name[0]),
        n if n > 1 => {
            return Err(CliError::Usage(format!(
                "endpoint name '{s}' is ambiguous; use its id"
            )))
        }
        _ => {}
    }
    if s.len() >= 4 {
        let p: Vec<_> = all
            .iter()
            .filter(|p| p.config.id.as_str().starts_with(s))
            .collect();
        match p.len() {
            1 => return Ok(p[0]),
            n if n > 1 => return Err(CliError::Usage(format!("id prefix '{s}' is ambiguous"))),
            _ => {}
        }
    }
    Err(CliError::Daemon {
        code: "not_found".into(),
        message: format!("endpoint '{s}' not found"),
    })
}

fn resolve<'a>(
    all: &'a [ProxyView],
    groups: &[GroupConfig],
    sel: &Selector,
) -> Result<Vec<&'a ProxyView>, CliError> {
    if sel.targets.is_empty() && sel.group.is_none() && !sel.all {
        return Err(CliError::Usage(
            "specify endpoints (ids or names), --group <g> or --all".into(),
        ));
    }
    let mut out: Vec<&ProxyView> = vec![];
    let push = |p: &'a ProxyView, out: &mut Vec<&'a ProxyView>| {
        if !out.iter().any(|x| x.config.id == p.config.id) {
            out.push(p);
        }
    };
    if sel.all {
        for p in all {
            push(p, &mut out);
        }
    }
    if let Some(g) = &sel.group {
        let g = find_group(groups, g)?;
        for p in all
            .iter()
            .filter(|p| p.config.group.as_ref() == Some(&g.id))
        {
            push(p, &mut out);
        }
    }
    for t in &sel.targets {
        push(find_proxy(all, t)?, &mut out);
    }
    Ok(out)
}

pub(crate) fn confirm(what: &str, yes: bool) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(CliError::Usage(format!(
            "{what}: refusing to continue without --yes in non-interactive mode"
        )));
    }
    eprint!("{what} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    if matches!(s.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(CliError::Other("aborted".into()))
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ------------------------------------------------------------------ status

async fn status(ctx: &Ctx) -> Result<(), CliError> {
    let c = ctx.connect(10).await?;
    let ov: OverviewDto = call(&c, Command::Overview).await?;
    let ver: VersionInfo = call(&c, Command::Version).await?;
    if ctx.json {
        let mut eps = serde_json::Map::new();
        eps.insert("total".into(), ov.endpoints.into());
        for (k, v) in &ov.by_state {
            eps.insert(k.clone(), (*v).into());
        }
        ctx.print_json(&json!({
            "engine": { "kind": ov.engine.kind, "state": ov.engine.state },
            "endpoints": eps,
            "connections": ov.active_connections,
            "traffic": {
                "bytes_in": ov.bytes_in, "bytes_out": ov.bytes_out,
                "in_bps": ov.in_bps, "out_bps": ov.out_bps,
            },
            "daemon_version": ver.daemon_version,
        }));
        return Ok(());
    }
    println!(
        "Engine:       {} ({})",
        kind_text(ov.engine.kind),
        engine_text(&ov.engine.state)
    );
    println!(
        "Endpoints:    {} total, {} serving, {} with problems",
        ov.endpoints, ov.serving, ov.problems
    );
    let nz: Vec<String> = ov
        .by_state
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|(k, n)| format!("{k} {n}"))
        .collect();
    if !nz.is_empty() {
        println!("              {}", nz.join(", "));
    }
    println!("Connections:  {} active", ov.active_connections);
    println!(
        "Traffic:      in {} ({}), out {} ({})",
        fmt::bytes(ov.bytes_in),
        fmt::rate(ov.in_bps),
        fmt::bytes(ov.bytes_out),
        fmt::rate(ov.out_bps)
    );
    println!("Daemon:       {}", ver.daemon_version);
    Ok(())
}

// ------------------------------------------------------------------ list

async fn list(ctx: &Ctx, a: ListArgs) -> Result<(), CliError> {
    let c = ctx.connect(10).await?;
    let mut all: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
    let groups: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
    if let Some(g) = &a.group {
        let g = find_group(&groups, g)?.id.clone();
        all.retain(|p| p.config.group.as_ref() == Some(&g));
    }
    if let Some(s) = &a.state {
        let st =
            fmt::parse_state(s).ok_or_else(|| CliError::Usage(format!("unknown state '{s}'")))?;
        all.retain(|p| p.status.state == st);
    }
    if let Some(cc) = &a.country {
        all.retain(|p| exit_country(p).map(|c| c.eq_ignore_ascii_case(cc)) == Some(true));
    }
    match a.sort {
        SortField::Id => all.sort_by(|a, b| a.config.id.cmp(&b.config.id)),
        SortField::Name => all.sort_by(|a, b| a.config.name.cmp(&b.config.name)),
        SortField::Status => all.sort_by_key(|p| fmt::state_name(p.status.state)),
        SortField::Group => all.sort_by_key(|p| group_name(&groups, &p.config.group)),
        SortField::Port => all.sort_by_key(|p| p.config.listen_port),
        SortField::Country => all.sort_by_key(exit_country),
        SortField::Latency => all.sort_by_key(|p| p.status.latency_ms.unwrap_or(u32::MAX)),
        SortField::Uptime => all.sort_by_key(|p| std::cmp::Reverse(p.status.uptime_secs)),
    }
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&all).unwrap_or(Value::Null));
        return Ok(());
    }
    let rows: Vec<Vec<(String, String)>> = all
        .iter()
        .map(|p| {
            let st = fmt::state_name(p.status.state).to_string();
            let cells = [
                short(&p.config.id),
                st.clone(),
                p.config.name.clone(),
                group_name(&groups, &p.config.group),
                p.config.endpoint(),
                dash(exit_country(p)),
                dash(exit_ip(p)),
                unique_text(p).to_string(),
                p.status
                    .latency_ms
                    .map(|l| format!("{l}ms"))
                    .unwrap_or_else(|| "-".into()),
                fmt::duration(p.status.uptime_secs),
            ];
            cells
                .into_iter()
                .enumerate()
                .map(|(i, s)| {
                    if i == 1 {
                        (fmt::colorize(&s, p.status.state, ctx.color), s)
                    } else if i == 7 && p.status.exit_unique == Some(false) && ctx.color {
                        (format!("\x1b[31m{s}\x1b[0m"), s)
                    } else {
                        (s.clone(), s)
                    }
                })
                .collect()
        })
        .collect();
    let header: Option<&[&str]> = if a.no_header {
        None
    } else {
        Some(&[
            "ID", "STATUS", "NAME", "GROUP", "LOCAL", "EXIT", "EXIT IP", "UNIQUE", "LATENCY",
            "UPTIME",
        ])
    };
    print!("{}", fmt::table(header, &rows));
    let dups = all
        .iter()
        .filter(|p| p.status.exit_unique == Some(false))
        .count();
    if dups > 0 && !ctx.quiet {
        eprintln!(
            "{dups} endpoint(s) share an exit IP with another endpoint (DUP). Unique exits are \
enforced best-effort; run `cirquora rotate <endpoint>` or see `cirquora inspect`."
        );
    }
    Ok(())
}

// ------------------------------------------------------------------ start / stop

struct OpResult {
    id: ProxyId,
    name: String,
    res: Result<ProxyView, CliError>,
}

/// At most this many requests of one batch are in flight at once: well under the daemon's
/// per-connection cap (`max_inflight_per_conn`, 32), so bulk operations on hundreds of endpoints
/// never trip "too many in-flight requests".
const MAX_PARALLEL_OPS: usize = 16;

/// One request, retried with backoff while the daemon answers `overloaded` (transient).
async fn call_retrying(c: &IpcClient, cmd: Command) -> Result<ProxyView, CliError> {
    let mut delay = Duration::from_millis(50);
    for attempt in 0..8 {
        match c.call::<ProxyView>(cmd.clone()).await {
            Err(cirquora_ipc::ClientError::Wire(w)) if w.code == "overloaded" && attempt < 7 => {
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(2));
            }
            other => return other.map_err(Into::into),
        }
    }
    unreachable!("the last attempt returns")
}

async fn run_ops(
    c: &IpcClient,
    targets: &[&ProxyView],
    mk: impl Fn(ProxyId) -> Command,
) -> Vec<OpResult> {
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_PARALLEL_OPS));
    let mut set = JoinSet::new();
    for (i, t) in targets.iter().enumerate() {
        let c = c.clone();
        let id = t.config.id.clone();
        let name = t.config.name.clone();
        let cmd = mk(id.clone());
        let sem = sem.clone();
        set.spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            let r = call_retrying(&c, cmd).await;
            (i, OpResult { id, name, res: r })
        });
    }
    let mut out: Vec<(usize, OpResult)> = vec![];
    while let Some(r) = set.join_next().await {
        if let Ok(x) = r {
            out.push(x);
        }
    }
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

fn report_ops(ctx: &Ctx, verb: &str, results: Vec<OpResult>) -> Result<(), CliError> {
    let failed = results.iter().filter(|r| r.res.is_err()).count();
    if ctx.json {
        let arr: Vec<Value> = results
            .iter()
            .map(|r| match &r.res {
                Ok(v) => json!({"id": r.id, "name": r.name, "ok": true, "state": v.status.state,
                                "listen": v.config.endpoint()}),
                Err(e) => json!({"id": r.id, "name": r.name, "ok": false,
                                 "error": {"code": e.code(), "message": e.message()}}),
            })
            .collect();
        ctx.print_json(&json!({ "results": arr }));
    } else if results.len() == 1 {
        if let Ok(v) = &results[0].res {
            ctx.info(format!(
                "{} {} ({}) -> {}",
                verb,
                results[0].name,
                v.config.endpoint(),
                fmt::colorize(fmt::state_name(v.status.state), v.status.state, ctx.color)
            ));
        }
    } else {
        for r in &results {
            match &r.res {
                Ok(v) => ctx.info(format!(
                    "ok    {} ({}) -> {}",
                    r.name,
                    v.config.endpoint(),
                    fmt::state_name(v.status.state)
                )),
                Err(e) => eprintln!("FAIL  {}: {}", r.name, e.message()),
            }
        }
        if failed > 0 {
            ctx.info(format!("{} of {} failed", failed, results.len()));
        }
    }
    if failed == 0 {
        return Ok(());
    }
    if results.len() == 1 {
        return Err(results.into_iter().next().unwrap().res.unwrap_err());
    }
    Err(CliError::Partial)
}

async fn start(ctx: &Ctx, a: StartArgs) -> Result<(), CliError> {
    let c = ctx.connect(240).await?;
    let all: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
    let groups: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
    let targets = resolve(&all, &groups, &a.sel)?;
    start_targets(ctx, &c, &targets, !a.no_wait).await
}

async fn start_targets(
    ctx: &Ctx,
    c: &IpcClient,
    targets: &[&ProxyView],
    wait: bool,
) -> Result<(), CliError> {
    if targets.is_empty() {
        ctx.info("nothing to start");
        return Ok(());
    }
    let res = run_ops(c, targets, |id| Command::StartProxy { id, wait }).await;
    report_ops(ctx, "started", res)
}

async fn stop(ctx: &Ctx, a: StopArgs) -> Result<(), CliError> {
    let c = ctx.connect(60).await?;
    let all: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
    let groups: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
    let targets = resolve(&all, &groups, &a.sel)?;
    if a.sel.all && !targets.is_empty() {
        confirm(&format!("Stop ALL {} endpoints?", targets.len()), a.yes)?;
    }
    stop_targets(ctx, &c, &targets, a.force).await
}

async fn stop_targets(
    ctx: &Ctx,
    c: &IpcClient,
    targets: &[&ProxyView],
    force: bool,
) -> Result<(), CliError> {
    if targets.is_empty() {
        ctx.info("nothing to stop");
        return Ok(());
    }
    let res = run_ops(c, targets, |id| Command::StopProxy { id, force }).await;
    report_ops(ctx, "stopped", res)
}

// ------------------------------------------------------------------ rotate

async fn rotate(ctx: &Ctx, a: RotateArgs) -> Result<(), CliError> {
    let c = ctx.connect(120).await?;
    let all: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
    let groups: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
    let mut targets = resolve(&all, &groups, &a.sel)?;
    if a.sel.targets.is_empty() {
        // --all / --group: only endpoints that are serving have an exit to rotate.
        targets.retain(|t| t.status.state.is_serving());
    }
    if targets.is_empty() {
        ctx.info("nothing to rotate (no serving endpoints selected)");
        return Ok(());
    }
    let ids: Vec<ProxyId> = targets.iter().map(|t| t.config.id.clone()).collect();
    let res: Vec<RotateResultDto> = call(
        &c,
        Command::RotateIp {
            ids,
            wait: !a.no_wait,
        },
    )
    .await?;
    report_rotate(ctx, &targets, &res)
}

fn report_rotate(
    ctx: &Ctx,
    targets: &[&ProxyView],
    res: &[RotateResultDto],
) -> Result<(), CliError> {
    let name = |id: &ProxyId| {
        targets
            .iter()
            .find(|t| &t.config.id == id)
            .map(|t| t.config.name.clone())
            .unwrap_or_else(|| short(id))
    };
    let failed = res.iter().filter(|r| !r.ok && !r.pending).count();
    if ctx.json {
        let arr: Vec<Value> = res
            .iter()
            .map(|r| {
                json!({"id": r.id, "name": name(&r.id), "ok": r.ok, "old_ip": r.old_ip,
                       "new_ip": r.new_ip, "attempts": r.attempts, "unique": r.unique,
                       "pending": r.pending, "error": r.error})
            })
            .collect();
        ctx.print_json(&json!({ "results": arr }));
    } else {
        for r in res {
            let n = name(&r.id);
            if r.pending {
                ctx.info(format!("..    {n}: rotating in the background"));
            } else if r.ok {
                let uq = match r.unique {
                    Some(true) => "unique",
                    Some(false) => "DUP",
                    None => "?",
                };
                ctx.info(format!(
                    "ok    {n}: {} -> {} ({uq}, {} attempt(s))",
                    dash(r.old_ip),
                    dash(r.new_ip),
                    r.attempts
                ));
            } else {
                eprintln!(
                    "FAIL  {n}: {}",
                    r.error.clone().unwrap_or_else(|| "failed".into())
                );
            }
        }
        if failed > 0 {
            ctx.info(format!("{failed} of {} failed", res.len()));
        }
    }
    match failed {
        0 => Ok(()),
        _ if res.len() == 1 => {
            let r = &res[0];
            Err(CliError::Daemon {
                code: "engine".into(),
                message: r.error.clone().unwrap_or_else(|| "rotation failed".into()),
            })
        }
        _ => Err(CliError::Partial),
    }
}

// ------------------------------------------------------------------ inspect

async fn inspect(ctx: &Ctx, a: InspectArgs) -> Result<(), CliError> {
    let c = ctx.connect(10).await?;
    let all: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
    let groups: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
    let v = find_proxy(&all, &a.target)?.clone();
    let events: Vec<ActivityEvent> = call(
        &c,
        Command::ActivityQuery(ActivityQueryParams {
            proxy: Some(v.config.id.clone()),
            limit: Some(a.events),
            ..Default::default()
        }),
    )
    .await?;
    if ctx.json {
        ctx.print_json(&json!({ "endpoint": v, "events": events }));
        return Ok(());
    }
    let cfg = &v.config;
    let st = &v.status;
    println!("Name:         {}", cfg.name);
    println!("Id:           {}", cfg.id);
    println!("Group:        {}", group_name(&groups, &cfg.group));
    println!(
        "State:        {}",
        fmt::colorize(fmt::state_name(st.state), st.state, ctx.color)
    );
    println!("Listen:       {} ({:?})", cfg.endpoint(), cfg.protocol);
    println!("Auto-start:   {}", cfg.auto_start);
    let geo = &v.effective.geo;
    println!(
        "Geo policy:   allow [{}] exclude [{}] strict={} (resolved with group defaults)",
        geo.allow
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(","),
        geo.exclude
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(","),
        geo.strict
    );
    println!(
        "Recovery:     enabled={} max_attempts={} backoff {}..{} ms",
        v.effective.recovery.enabled,
        v.effective.recovery.max_attempts,
        v.effective.recovery.base_backoff_ms,
        v.effective.recovery.max_backoff_ms
    );
    {
        let next = match st.next_retry_at {
            Some(at) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(at);
                format!(", next attempt in {} s", (at - now).max(0))
            }
            None => String::new(),
        };
        println!(
            "Auto-recover: {}{}",
            if v.effective.recovery.auto_recover {
                "on"
            } else {
                "off"
            },
            next
        );
    }
    println!(
        "Last error:   {}",
        st.last_error.clone().unwrap_or_else(|| "-".into())
    );
    println!(
        "Last check:   {}",
        st.last_check
            .map(|t| fmt::timestamp(t * 1000))
            .unwrap_or_else(|| "-".into())
    );
    println!("Connections:  {}", st.active_connections);
    println!(
        "Traffic:      in {}, out {}",
        fmt::bytes(st.bytes_in),
        fmt::bytes(st.bytes_out)
    );
    println!("Uptime:       {}", fmt::duration(st.uptime_secs));
    println!(
        "Latency:      {}",
        st.latency_ms
            .map(|l| format!("{l} ms"))
            .unwrap_or_else(|| "-".into())
    );
    println!(
        "Observed exit: country {}, ip {} (observation, not a guarantee)",
        dash(exit_country(&v)),
        dash(exit_ip(&v))
    );
    println!(
        "Exit unique:  {} (measured against other serving endpoints; unique_exit={})",
        match st.exit_unique {
            Some(true) => "yes",
            Some(false) => "NO - shares its exit IP with another endpoint",
            None => "unknown",
        },
        v.effective.unique_exit
    );
    println!(
        "IP changed:   {}",
        st.ip_changed_at
            .map(|t| fmt::timestamp(t * 1000))
            .unwrap_or_else(|| "-".into())
    );
    println!(
        "Rotation:     {}",
        match &v.effective.rotation {
            Some(r) if r.sticky => "sticky (never rotated automatically)".to_string(),
            Some(r) => r
                .interval_secs
                .map(|n| format!("new IP every {n} s"))
                .unwrap_or_else(|| "on demand".into()),
            None => "on demand".into(),
        }
    );
    if !events.is_empty() {
        println!("\nRecent events:");
        for e in &events {
            println!("  {}", log_line(e, false));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ config

fn settings_path<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |cur, k| cur.get(k))
}

fn set_path(v: &mut Value, key: &str, new: Value) -> bool {
    let parts: Vec<&str> = key.split('.').collect();
    let mut cur = v;
    for (i, k) in parts.iter().enumerate() {
        let Some(obj) = cur.as_object_mut() else {
            return false;
        };
        if i + 1 == parts.len() {
            return match obj.get_mut(*k) {
                Some(slot) => {
                    *slot = new;
                    true
                }
                None => false,
            };
        }
        match obj.get_mut(*k) {
            Some(n) => cur = n,
            None => return false,
        }
    }
    false
}

fn format_from_path(p: &Path) -> Option<ProfileFormat> {
    match p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("json") => Some(ProfileFormat::Json),
        Some("toml") => Some(ProfileFormat::Toml),
        _ => None,
    }
}

fn read_profile(file: &Path) -> Result<(String, Option<ProfileFormat>), CliError> {
    let md = std::fs::metadata(file)
        .map_err(|e| CliError::Usage(format!("cannot read {}: {e}", file.display())))?;
    if !md.is_file() {
        return Err(CliError::Usage(format!(
            "{} is not a regular file",
            file.display()
        )));
    }
    if md.len() > MAX_IMPORT_BYTES {
        return Err(CliError::Daemon {
            code: "limit_exceeded".into(),
            message: "profile file is larger than 8 MiB".into(),
        });
    }
    let text = std::fs::read_to_string(file)
        .map_err(|e| CliError::Usage(format!("cannot read {}: {e}", file.display())))?;
    Ok((text, format_from_path(file)))
}

fn print_import(ctx: &Ctx, r: &ImportResult, dry: bool) {
    if ctx.json {
        ctx.print_json(&serde_json::to_value(r).unwrap_or(Value::Null));
        return;
    }
    let verb = if dry { "would apply" } else { "applied" };
    ctx.info(format!(
        "{verb}: {} added, {} updated, {} removed",
        r.added, r.updated, r.removed
    ));
    for c in &r.conflicts {
        eprintln!(
            "conflict: {} '{}' ({}): {}",
            c.entity, c.name, c.kind, c.detail
        );
    }
    if !r.ignored_settings.is_empty() {
        eprintln!(
            "ignored (security-relevant, never imported from files): {}",
            r.ignored_settings.join(", ")
        );
    }
    for w in &r.warnings {
        eprintln!("warning: {w}");
    }
}

/// `system.*` settings belong to the whole-system engine, which is the background service when it is installed
/// (found on a real Linux VM: `config set system.dispatch ...` went to the per-user daemon, which was not running,
/// so the service's lanes/dispatch could not be changed from the CLI). Everything else stays with the user's daemon.
async fn config_client(ctx: &Ctx, key: Option<&str>) -> Result<IpcClient, CliError> {
    if key.is_some_and(is_system_key) {
        ctx.connect_system(10).await
    } else {
        ctx.connect(10).await
    }
}

fn is_system_key(k: &str) -> bool {
    k == "system" || k.starts_with("system.")
}

async fn config(ctx: &Ctx, cmd: ConfigCmd) -> Result<(), CliError> {
    match cmd {
        ConfigCmd::Path => {
            let data = data_dir();
            if ctx.json {
                ctx.print_json(&json!({
                    "data_dir": data, "config_dir": data,
                    "socket": ctx.endpoint.display(),
                }));
            } else {
                println!("data:    {}", data);
                println!(
                    "config:  {} (settings are stored in the data directory database)",
                    data
                );
                println!("socket:  {}", ctx.endpoint.display());
            }
            Ok(())
        }
        ConfigCmd::Get { key } => {
            let c = config_client(ctx, key.as_deref()).await?;
            let s: AppSettings = call(&c, Command::GetSettings).await?;
            let v = serde_json::to_value(&s).unwrap_or(Value::Null);
            let out = match &key {
                Some(k) => settings_path(&v, k)
                    .cloned()
                    .ok_or_else(|| CliError::Daemon {
                        code: "invalid_config".into(),
                        message: format!("unknown setting '{k}'"),
                    })?,
                None => v,
            };
            if ctx.json || !out.is_string() {
                ctx.print_json(&out);
            } else {
                println!("{}", out.as_str().unwrap_or_default());
            }
            Ok(())
        }
        ConfigCmd::Set { key, value } => {
            let c = config_client(ctx, Some(&key)).await?;
            let s: AppSettings = call(&c, Command::GetSettings).await?;
            let mut v = serde_json::to_value(&s).unwrap_or(Value::Null);
            let new = serde_json::from_str::<Value>(&value).unwrap_or(Value::String(value));
            if !set_path(&mut v, &key, new) {
                return Err(CliError::Daemon {
                    code: "invalid_config".into(),
                    message: format!("unknown setting '{key}'"),
                });
            }
            let settings: AppSettings =
                serde_json::from_value(v).map_err(|e| CliError::Daemon {
                    code: "invalid_config".into(),
                    message: format!("invalid value for '{key}': {e}"),
                })?;
            let out: AppSettings = call(&c, Command::SetSettings { settings }).await?;
            if ctx.json {
                ctx.print_json(&serde_json::to_value(out).unwrap_or(Value::Null));
            } else {
                ctx.info(format!("{key} updated"));
            }
            Ok(())
        }
        ConfigCmd::Export { format, output } => {
            let c = ctx.connect(30).await?;
            let f = if format == FormatArg::Toml {
                ProfileFormat::Toml
            } else {
                ProfileFormat::Json
            };
            let r: ExportResult = call(&c, Command::ExportProfile { format: f }).await?;
            match output {
                Some(p) => {
                    write_private(&p, r.text.as_bytes())?;
                    ctx.info(format!("exported to {}", p.display()));
                }
                None => {
                    print!("{}", r.text);
                    if !r.text.ends_with('\n') {
                        println!();
                    }
                }
            }
            Ok(())
        }
        ConfigCmd::Import {
            file,
            dry_run,
            replace,
        } => {
            let (text, fmt) = read_profile(&file)?;
            let c = ctx.connect(60).await?;
            let r: ImportResult = call(
                &c,
                Command::ImportProfile {
                    text,
                    format: fmt,
                    dry_run,
                    replace,
                },
            )
            .await?;
            print_import(ctx, &r, dry_run);
            if !r.conflicts.is_empty() {
                return Err(CliError::Daemon {
                    code: "invalid_config".into(),
                    message: format!("{} conflict(s); nothing was changed", r.conflicts.len()),
                });
            }
            Ok(())
        }
        ConfigCmd::Validate { file } => {
            let (text, fmt) = read_profile(&file)?;
            let c = ctx.connect(30).await?;
            let r: ImportResult = call(
                &c,
                Command::ImportProfile {
                    text,
                    format: fmt,
                    dry_run: true,
                    replace: true,
                },
            )
            .await?;
            if ctx.json {
                ctx.print_json(&json!({ "valid": true, "report": r }));
            } else {
                ctx.info(format!("{} is valid", file.display()));
            }
            Ok(())
        }
    }
}

fn write_private(p: &Path, data: &[u8]) -> Result<(), CliError> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(p)?;
    f.write_all(data)?;
    Ok(())
}

fn data_dir() -> String {
    if let Some(d) = std::env::var_os("CIRQUORA_DATA_DIR").filter(|v| !v.is_empty()) {
        return Path::new(&d).display().to_string();
    }
    #[cfg(target_os = "windows")]
    let p = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Cirquora"));
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    #[cfg(target_os = "macos")]
    let p = home.map(|h| h.join("Library/Application Support/Cirquora"));
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let p = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(|x| std::path::PathBuf::from(x).join("cirquora"))
        .or_else(|| home.map(|h| h.join(".local/share/cirquora")));
    p.map(|p| p.display().to_string())
        .unwrap_or_else(|| "?".into())
}

// ------------------------------------------------------------------ groups

async fn groups(ctx: &Ctx, cmd: GroupsCmd) -> Result<(), CliError> {
    match cmd {
        GroupsCmd::Start { group } => return groups_start_stop(ctx, true, group).await,
        GroupsCmd::Stop { group } => return groups_start_stop(ctx, false, group).await,
        _ => {}
    }
    let c = ctx.connect(60).await?;
    match cmd {
        GroupsCmd::List => {
            let gs: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
            let ps: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
            if ctx.json {
                let arr: Vec<Value> = gs
                    .iter()
                    .map(|g| {
                        let n = ps.iter().filter(|p| p.config.group.as_ref() == Some(&g.id)).count();
                        json!({"id": g.id, "name": g.name, "defaults": g.defaults, "proxy_count": n})
                    })
                    .collect();
                ctx.print_json(&Value::Array(arr));
                return Ok(());
            }
            let rows: Vec<Vec<(String, String)>> = gs
                .iter()
                .map(|g| {
                    let members: Vec<&ProxyView> = ps
                        .iter()
                        .filter(|p| p.config.group.as_ref() == Some(&g.id))
                        .collect();
                    let serving = members
                        .iter()
                        .filter(|p| p.status.state.is_serving())
                        .count();
                    [
                        g.id.as_str().chars().take(8).collect::<String>(),
                        g.name.clone(),
                        members.len().to_string(),
                        serving.to_string(),
                    ]
                    .into_iter()
                    .map(|s| (s.clone(), s))
                    .collect()
                })
                .collect();
            print!(
                "{}",
                fmt::table(Some(&["ID", "NAME", "ENDPOINTS", "SERVING"]), &rows)
            );
            Ok(())
        }
        GroupsCmd::Show { group } => {
            let gs: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
            let g = find_group(&gs, &group)?.clone();
            let ps: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
            let members: Vec<&ProxyView> = ps
                .iter()
                .filter(|p| p.config.group.as_ref() == Some(&g.id))
                .collect();
            if ctx.json {
                ctx.print_json(&json!({"group": g, "endpoints": members}));
                return Ok(());
            }
            println!("Group:  {} ({})", g.name, g.id);
            if let Some(geo) = &g.defaults.geo {
                println!(
                    "Geo:    allow [{}] exclude [{}] strict={}",
                    geo.allow
                        .iter()
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                    geo.exclude
                        .iter()
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                    geo.strict
                );
            }
            for p in members {
                println!(
                    "  {}  {:<12} {}  {}",
                    short(&p.config.id),
                    fmt::state_name(p.status.state),
                    p.config.endpoint(),
                    p.config.name
                );
            }
            Ok(())
        }
        GroupsCmd::Create { name } => {
            let g = GroupConfig {
                id: GroupId::new(),
                name,
                defaults: Overridable::default(),
            };
            let g: GroupConfig = call(&c, Command::UpsertGroup { group: g }).await?;
            if ctx.json {
                ctx.print_json(&serde_json::to_value(&g).unwrap_or(Value::Null));
            } else {
                ctx.info(format!("created group '{}' ({})", g.name, g.id));
            }
            Ok(())
        }
        GroupsCmd::Delete { group, yes } => {
            let gs: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
            let g = find_group(&gs, &group)?.clone();
            confirm(
                &format!(
                    "Delete group '{}' (its endpoints are kept, ungrouped)?",
                    g.name
                ),
                yes,
            )?;
            let r: Value = call(&c, Command::DeleteGroup { id: g.id.clone() }).await?;
            if ctx.json {
                ctx.print_json(&r);
            } else {
                ctx.info(format!("deleted group '{}'", g.name));
            }
            Ok(())
        }
        GroupsCmd::Start { .. } | GroupsCmd::Stop { .. } => unreachable!("handled by `groups`"),
    }
}

async fn groups_start_stop(ctx: &Ctx, start_it: bool, group: String) -> Result<(), CliError> {
    let c = ctx.connect(if start_it { 240 } else { 60 }).await?;
    let all: Vec<ProxyView> = call(&c, Command::ListProxies).await?;
    let groups: Vec<GroupConfig> = call(&c, Command::ListGroups).await?;
    let sel = Selector {
        targets: vec![],
        group: Some(group),
        all: false,
    };
    let targets = resolve(&all, &groups, &sel)?;
    if start_it {
        start_targets(ctx, &c, &targets, true).await
    } else {
        stop_targets(ctx, &c, &targets, false).await
    }
}

// ------------------------------------------------------------------ logs

fn level_text(l: LogLevel) -> &'static str {
    match l {
        LogLevel::Error => "ERROR",
        LogLevel::Warn => "WARN ",
        LogLevel::Info => "INFO ",
        LogLevel::Debug => "DEBUG",
    }
}

fn log_line(e: &ActivityEvent, with_date: bool) -> String {
    let ts = fmt::timestamp(e.ts_ms);
    let ts = if with_date { ts } else { ts[11..].to_string() };
    let proxy = e
        .proxy
        .as_ref()
        .map(|p| format!(" [{}]", short(p)))
        .unwrap_or_default();
    format!(
        "{ts} {} {}{} {}",
        level_text(e.level),
        e.component,
        proxy,
        e.message
    )
}

fn matches_filters(e: &ActivityEvent, a: &LogsArgs, since: Option<i64>) -> bool {
    let lvl = a.level.map(|l| match l {
        LevelArg::Error => LogLevel::Error,
        LevelArg::Warn => LogLevel::Warn,
        LevelArg::Info => LogLevel::Info,
        LevelArg::Debug => LogLevel::Debug,
    });
    lvl.map(|l| e.level >= l).unwrap_or(true)
        && a.component
            .as_ref()
            .map(|c| e.component.eq_ignore_ascii_case(c))
            .unwrap_or(true)
        && a.grep
            .as_ref()
            .map(|g| e.message.to_lowercase().contains(&g.to_lowercase()))
            .unwrap_or(true)
        && since.map(|s| e.ts_ms >= s).unwrap_or(true)
}

async fn logs(ctx: &Ctx, a: LogsArgs) -> Result<(), CliError> {
    let since = match &a.since {
        Some(s) => Some(
            fmt::parse_since(s, now_ms())
                .ok_or_else(|| CliError::Usage(format!("cannot parse --since '{s}'")))?,
        ),
        None => None,
    };
    let c = ctx.connect(10).await?;
    let mut rx = c.events();
    if a.follow {
        c.subscribe(vec![Topic::Activity]).await?;
    }
    let min_level = a.level.map(|l| match l {
        LevelArg::Error => LogLevel::Error,
        LevelArg::Warn => LogLevel::Warn,
        LevelArg::Info => LogLevel::Info,
        LevelArg::Debug => LogLevel::Debug,
    });
    let hist: Vec<ActivityEvent> = call(
        &c,
        Command::ActivityQuery(ActivityQueryParams {
            min_level,
            component: a.component.clone(),
            text: a.grep.clone(),
            limit: Some(a.lines),
            since_ms: since,
            ..Default::default()
        }),
    )
    .await?;
    let mut last_ts = hist.last().map(|e| e.ts_ms).unwrap_or(0);
    let mut seen_at_last: Vec<String> = hist
        .iter()
        .filter(|e| e.ts_ms == last_ts)
        .map(|e| e.message.clone())
        .collect();
    if ctx.json && !a.follow {
        ctx.print_json(&serde_json::to_value(&hist).unwrap_or(Value::Null));
        return Ok(());
    }
    for e in &hist {
        emit(ctx, e);
    }
    if !a.follow {
        return Ok(());
    }
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => return Ok(()),
            ev = rx.recv() => match ev {
                Ok(Event::Activity { event }) => {
                    // skip what the history query already returned
                    if event.ts_ms < last_ts || (event.ts_ms == last_ts && seen_at_last.contains(&event.message)) {
                        continue;
                    }
                    if event.ts_ms > last_ts { last_ts = event.ts_ms; seen_at_last.clear(); }
                    seen_at_last.push(event.message.clone());
                    if matches_filters(&event, &a, since) { emit(ctx, &event); }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    eprintln!("(skipped {n} entries)");
                }
                Err(_) => return Err(CliError::NotRunning("connection to the daemon was lost".into())),
            }
        }
    }
}

fn emit(ctx: &Ctx, e: &ActivityEvent) {
    if ctx.json {
        println!("{}", serde_json::to_string(e).unwrap_or_default());
    } else {
        println!("{}", log_line(e, true));
    }
}

// ------------------------------------------------------------------ geoip

fn geoip_lines(s: &cirquora_core::GeoipStatus) -> Vec<String> {
    use cirquora_core::GeoipState::*;
    let state = match s.state {
        Missing if s.waiting_for_tor => "missing (waiting for the Tor client)",
        Missing => "missing",
        Downloading => "downloading",
        Ready => "ready",
        Updating => "updating",
        Error => "error",
    };
    let when = |t: Option<i64>| {
        t.map(|t| {
            let ago = (now_ms() / 1000 - t).max(0);
            format!(
                "{} UTC ({} ago)",
                fmt::timestamp(t * 1000),
                fmt::duration(ago as u64)
            )
        })
        .unwrap_or_else(|| "never".into())
    };
    let mut v = vec![
        format!("state         {state}"),
        format!(
            "build         {}",
            s.version.clone().unwrap_or_else(|| "-".into())
        ),
        format!("last check    {}", when(s.last_checked)),
        format!("last update   {}", when(s.last_updated)),
        format!(
            "source        {}",
            s.source.clone().unwrap_or_else(|| "-".into())
        ),
    ];
    for e in &s.editions {
        v.push(format!(
            "edition       {} ({}, {:.1} MB)",
            e.edition,
            &fmt::timestamp(e.build_epoch * 1000)[..10],
            e.size as f64 / 1_048_576.0
        ));
    }
    if let Some(err) = &s.error {
        v.push(format!("error         {err}"));
    }
    v
}

async fn geoip(ctx: &Ctx, cmd: GeoipCmd) -> Result<(), CliError> {
    use cirquora_core::{GeoipState, GeoipStatus};
    let c = ctx.connect(10).await?;
    let out: GeoipStatus = match cmd {
        GeoipCmd::Status => call(&c, Command::GeoipStatus).await?,
        GeoipCmd::Update(a) => {
            let before: GeoipStatus = call(&c, Command::GeoipStatus).await?;
            let mut st: GeoipStatus = call(&c, Command::GeoipCheckNow).await?;
            if !a.no_wait {
                // Give the updater a moment to pick the request up, then follow it.
                let deadline = std::time::Instant::now() + ctx.secs(600);
                tokio::time::sleep(Duration::from_millis(500)).await;
                loop {
                    st = call(&c, Command::GeoipStatus).await?;
                    let busy = matches!(st.state, GeoipState::Downloading | GeoipState::Updating);
                    let progressed = st.last_checked != before.last_checked
                        || (st.error.is_some() && st.error != before.error)
                        || st.waiting_for_tor;
                    if !busy && progressed {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(CliError::Other(
                            "timed out waiting for the GeoIP check".into(),
                        ));
                    }
                    tokio::time::sleep(Duration::from_millis(700)).await;
                }
            }
            st
        }
    };
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&out).unwrap_or(Value::Null));
    } else {
        for l in geoip_lines(&out) {
            println!("{l}");
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ stats

fn range_of(r: RangeArg) -> cirquora_core::StatsRange {
    use cirquora_core::StatsRange as R;
    match r {
        RangeArg::Day => R::Day,
        RangeArg::Week => R::Week,
        RangeArg::Month => R::Month,
        RangeArg::Year => R::Year,
        RangeArg::All => R::All,
    }
}

fn range_label(r: cirquora_core::StatsRange) -> &'static str {
    use cirquora_core::StatsRange as R;
    match r {
        R::Day => "last 24 hours",
        R::Week => "last 7 days",
        R::Month => "last 30 days",
        R::Year => "last year",
        R::All => "all time",
    }
}

fn exit_sort_of(s: ExitSortArg) -> cirquora_core::ExitSort {
    use cirquora_core::ExitSort as S;
    match s {
        ExitSortArg::Traffic => S::Traffic,
        ExitSortArg::Used => S::TimesUsed,
        ExitSortArg::Time => S::SecondsUsed,
        ExitSortArg::Last => S::LastSeen,
    }
}

/// Left-align `cols` by the widest cell of each column (the last column is not padded).
fn table(rows: &[Vec<String>]) -> Vec<String> {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..n)
        .map(|i| {
            rows.iter()
                .filter_map(|r| r.get(i))
                .map(|c| c.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    rows.iter()
        .map(|r| {
            let mut line = String::new();
            for (i, c) in r.iter().enumerate() {
                if i + 1 == r.len() {
                    line.push_str(c);
                } else {
                    line.push_str(c);
                    line.push_str(&" ".repeat(widths[i] - c.chars().count() + 2));
                }
            }
            line
        })
        .collect()
}

fn exit_rows(rows: &[cirquora_core::ExitIpStat]) -> Vec<Vec<String>> {
    let mut t = vec![vec![
        "IP".to_string(),
        "COUNTRY".into(),
        "NETWORK".into(),
        "USED".into(),
        "TIME".into(),
        "IN".into(),
        "OUT".into(),
        "LAST SEEN (UTC)".into(),
    ]];
    for e in rows {
        let net = match (e.asn, e.asn_org.as_deref()) {
            (Some(a), Some(o)) => format!("AS{a} {o}"),
            (Some(a), None) => format!("AS{a}"),
            _ => "-".into(),
        };
        t.push(vec![
            e.ip.to_string(),
            e.country
                .as_ref()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            net,
            e.times_used.to_string(),
            fmt::duration(e.seconds_used),
            fmt::bytes(e.bytes_in),
            fmt::bytes(e.bytes_out),
            fmt::timestamp(e.last_seen * 1000),
        ]);
    }
    t
}

/// Human summary of a report: totals, top exit IPs, top countries. Pure (tested).
fn stats_lines(r: &cirquora_core::StatsReport) -> Vec<String> {
    let o = &r.overview;
    let t = &o.totals;
    let mut v = Vec::new();
    v.push(format!(
        "Statistics, {}{}",
        range_label(r.range),
        match o.since {
            Some(s) => format!(" (collecting since {} UTC)", fmt::timestamp(s * 1000)),
            None => " (nothing recorded yet)".into(),
        }
    ));
    if !o.collecting {
        v.push("collection is OFF (enable it in the settings: stats.enabled)".into());
    }
    v.push(String::new());
    let probes = t.probes_ok + t.probes_failed;
    let ok = if probes > 0 {
        format!(
            "{} ok / {} failed ({:.1} %)",
            t.probes_ok,
            t.probes_failed,
            t.probes_ok as f64 * 100.0 / probes as f64
        )
    } else {
        "none yet".into()
    };
    let uniq = r
        .uniqueness_success_rate
        .map(|x| {
            format!(
                "{:.1} % of identity changes ended on a unique exit ({} unresolved)",
                x * 100.0,
                t.duplicate_unresolved
            )
        })
        .unwrap_or_else(|| "n/a (no identity changes)".into());
    let net = match (o.network.relays_known, o.network.exit_relays_known) {
        (None, None) => "no data from the engine".to_string(),
        (r, e) => format!(
            "{} relays, {} exit relays in the current consensus",
            dash(r),
            dash(e)
        ),
    };
    v.extend(table(&[
        vec![
            "traffic".into(),
            format!(
                "in {}, out {}",
                fmt::bytes(t.bytes_in),
                fmt::bytes(t.bytes_out)
            ),
        ],
        vec!["connections".into(), t.connections.to_string()],
        vec![
            "exit IPs".into(),
            format!("{} seen, {} live now", t.exit_ips_seen, o.live_exit_ips),
        ],
        vec![
            "countries".into(),
            format!("{} ({} networks)", t.countries_seen, t.asns_seen),
        ],
        vec!["identity changes".into(), t.identity_changes.to_string()],
        vec!["probes".into(), ok],
        vec!["uniqueness".into(), uniq],
        vec![
            "Tor client".into(),
            format!(
                "{} sessions, ready {} (all time)",
                t.sessions,
                fmt::duration(t.engine_uptime_secs)
            ),
        ],
        vec!["Tor network".into(), net],
    ]));
    if !r.top_exits.is_empty() {
        v.push(String::new());
        v.push(format!("Top exit IPs ({})", r.top_exits.len()));
        v.extend(table(&exit_rows(&r.top_exits)));
    }
    if !r.countries.is_empty() {
        v.push(String::new());
        v.push("Countries".into());
        let mut t = vec![vec![
            "COUNTRY".to_string(),
            "EXIT IPS".into(),
            "USED".into(),
            "IN".into(),
            "OUT".into(),
        ]];
        for c in r.countries.iter().take(10) {
            t.push(vec![
                c.country.to_string(),
                c.exit_ips.to_string(),
                c.times_used.to_string(),
                fmt::bytes(c.bytes_in),
                fmt::bytes(c.bytes_out),
            ]);
        }
        v.extend(table(&t));
    }
    v.push(String::new());
    v.push(
        "Traffic is attributed to the exit IP an endpoint had at its last successful probe \
         (approximately); nothing about destinations or clients is recorded."
            .into(),
    );
    v
}

async fn stats(ctx: &Ctx, a: StatsArgs) -> Result<(), CliError> {
    match a.cmd {
        None => {
            let c = ctx.connect(20).await?;
            let r: cirquora_core::StatsReport = call(
                &c,
                Command::StatsReport {
                    range: range_of(a.range),
                    exit_sort: cirquora_core::ExitSort::Traffic,
                    limit: Some(10),
                    tz_offset_minutes: None,
                },
            )
            .await?;
            if ctx.json {
                ctx.print_json(&serde_json::to_value(&r).unwrap_or(Value::Null));
            } else {
                for l in stats_lines(&r) {
                    println!("{l}");
                }
            }
            Ok(())
        }
        Some(StatsCmd::Exits(e)) => {
            let c = ctx.connect(20).await?;
            let p: StatsExitIpsPage = call(
                &c,
                Command::StatsExitIps {
                    sort: exit_sort_of(e.sort),
                    limit: e.limit,
                    offset: e.offset,
                    search: e.search.filter(|s| !s.trim().is_empty()),
                },
            )
            .await?;
            if ctx.json {
                ctx.print_json(&serde_json::to_value(&p).unwrap_or(Value::Null));
            } else if p.rows.is_empty() {
                ctx.info("no exit IPs recorded yet");
            } else {
                for l in table(&exit_rows(&p.rows)) {
                    println!("{l}");
                }
                ctx.info(format!(
                    "{} of {} rows (offset {})",
                    p.rows.len(),
                    p.total,
                    e.offset
                ));
            }
            Ok(())
        }
        Some(StatsCmd::Export(e)) => {
            let c = ctx.connect(60).await?;
            let r: StatsExportResult = call(
                &c,
                Command::StatsExport {
                    format: match e.format {
                        StatsFormatArg::Json => StatsExportFormat::Json,
                        StatsFormatArg::Csv => StatsExportFormat::Csv,
                    },
                },
            )
            .await?;
            match e.out {
                Some(p) => {
                    write_private(&p, r.text.as_bytes())?;
                    if ctx.json {
                        ctx.print_json(
                            &json!({ "written": p.display().to_string(), "bytes": r.text.len() }),
                        );
                    } else {
                        ctx.info(format!(
                            "exported {} bytes to {}",
                            r.text.len(),
                            p.display()
                        ));
                    }
                }
                None => {
                    print!("{}", r.text);
                    if !r.text.ends_with('\n') {
                        println!();
                    }
                }
            }
            Ok(())
        }
        Some(StatsCmd::Reset(r)) => {
            confirm("Delete ALL statistics? This cannot be undone", r.yes)?;
            let c = ctx.connect(30).await?;
            let _: Value = call(&c, Command::StatsReset).await?;
            if ctx.json {
                ctx.print_json(&json!({ "reset": true }));
            } else {
                ctx.info("statistics deleted");
            }
            Ok(())
        }
    }
}

// ------------------------------------------------------------------ version

async fn version(ctx: &Ctx) -> Result<(), CliError> {
    let client = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "protocol_version": cirquora_ipc::PROTOCOL_VERSION,
        "target": format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
    });
    let daemon: Option<VersionInfo> = async {
        let cfg = ClientConfig {
            connect_timeout: Duration::from_secs(2),
            request_timeout: ctx.secs(5),
            ..ClientConfig::default()
        };
        let c = IpcClient::connect_with(&ctx.endpoint, cfg).await.ok()?;
        c.call(Command::Version).await.ok()
    }
    .await;
    if ctx.json {
        let mut o = json!({ "client": client });
        if let Some(d) = &daemon {
            o["daemon"] = serde_json::to_value(d).unwrap_or(Value::Null);
        }
        ctx.print_json(&o);
        return Ok(());
    }
    println!(
        "cirquora {} ({}), protocol {}",
        env!("CARGO_PKG_VERSION"),
        client["target"].as_str().unwrap_or(""),
        cirquora_ipc::PROTOCOL_VERSION
    );
    match daemon {
        Some(d) => println!(
            "daemon   {} (protocol {}), engine {}",
            d.daemon_version,
            d.protocol_version,
            kind_text(d.engine_kind)
        ),
        None => println!("daemon   not running"),
    }
    Ok(())
}

// ------------------------------------------------------------------ daemon stop

async fn daemon_stop(ctx: &Ctx) -> Result<(), CliError> {
    let c = ctx.connect(10).await?;
    let _: Value = call(&c, Command::Shutdown).await?;
    drop(c);
    // The daemon answers first, then shuts down (bounded, ~20 s worst case): wait until the
    // socket stops accepting connections.
    let deadline = std::time::Instant::now() + ctx.secs(30);
    loop {
        let gone = IpcClient::connect_with(
            &ctx.endpoint,
            ClientConfig {
                connect_timeout: Duration::from_millis(500),
                ..ClientConfig::default()
            },
        )
        .await
        .is_err();
        if gone {
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err(CliError::Daemon {
                code: "timeout".into(),
                message: "the daemon accepted the stop request but is still running".into(),
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if ctx.json {
        ctx.print_json(&json!({ "stopped": true }));
    } else {
        ctx.info("daemon stopped");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::{Protocol, ProxyConfig};

    #[test]
    fn system_keys_are_routed_to_the_service() {
        assert!(is_system_key("system"));
        assert!(is_system_key("system.lanes"));
        assert!(!is_system_key("systemd"));
        assert!(!is_system_key("limits.max_endpoints"));
    }
    use cirquora_ipc::EffectiveDto;

    fn view(unique: Option<bool>) -> ProxyView {
        let cfg = ProxyConfig::new("a", 9050, Protocol::Socks5);
        let mut status = cirquora_core::ProxyStatus::stopped(cfg.id.clone());
        status.exit_unique = unique;
        ProxyView {
            effective: EffectiveDto {
                geo: Default::default(),
                recovery: Default::default(),
                rotation: None,
                unique_exit: true,
            },
            config: cfg,
            status,
        }
    }

    #[test]
    fn duplicates_are_flagged_unknown_is_a_dash() {
        assert_eq!(unique_text(&view(Some(true))), "unique");
        assert_eq!(unique_text(&view(Some(false))), "DUP");
        assert_eq!(unique_text(&view(None)), "-");
    }

    fn report() -> cirquora_core::StatsReport {
        use cirquora_core::*;
        let exit = |ip: &str, cc: &str, used| ExitIpStat {
            ip: ip.parse().unwrap(),
            country: CountryCode::new(cc),
            asn: Some(24940),
            asn_org: Some("HETZNER-AS".into()),
            city: None,
            first_seen: 1_796_000_000,
            last_seen: 1_796_003_600,
            times_used: used,
            seconds_used: 3700,
            bytes_in: 3 * 1024 * 1024,
            bytes_out: 2048,
            connections: 4,
        };
        StatsReport {
            range: StatsRange::Month,
            overview: StatsOverview {
                collecting: true,
                since: Some(1_795_000_000),
                totals: StatsTotals {
                    bytes_in: 5 * 1024 * 1024,
                    bytes_out: 4096,
                    connections: 12,
                    sessions: 2,
                    engine_uptime_secs: 7300,
                    identity_changes: 9,
                    probes_ok: 97,
                    probes_failed: 3,
                    exit_ips_seen: 14,
                    countries_seen: 5,
                    asns_seen: 4,
                    duplicate_unresolved: 1,
                },
                network: NetworkInfo::default(),
                live_exit_ips: 6,
            },
            series: TimeSeries {
                range: StatsRange::Month,
                bucket_secs: 86_400,
                points: vec![],
            },
            top_exits: vec![exit("203.0.113.5", "DE", 3), exit("2001:db8::1", "NL", 1)],
            countries: vec![CountryStat {
                country: CountryCode::new("DE").unwrap(),
                exit_ips: 2,
                times_used: 4,
                bytes_in: 1024,
                bytes_out: 2048,
            }],
            asns: vec![],
            latency: Histogram::default(),
            heatmap: Heatmap::default(),
            top_endpoints: vec![],
            uniqueness_success_rate: Some(0.9),
        }
    }

    #[test]
    fn stats_summary_is_honest_and_complete() {
        let text = stats_lines(&report()).join("\n");
        for want in [
            "last 30 days",
            "in 5.0 MiB, out 4.0 KiB",
            "14 seen, 6 live now",
            "97 ok / 3 failed (97.0 %)",
            "90.0 % of identity changes ended on a unique exit (1 unresolved)",
            "no data from the engine",
            "203.0.113.5",
            "AS24940 HETZNER-AS",
            "approximately",
        ] {
            assert!(text.contains(want), "missing `{want}` in:\n{text}");
        }
        // empty state: no invented numbers
        let mut r = report();
        r.overview.since = None;
        r.overview.collecting = false;
        r.overview.totals = Default::default();
        r.top_exits.clear();
        r.countries.clear();
        r.uniqueness_success_rate = None;
        let text = stats_lines(&r).join("\n");
        assert!(text.contains("nothing recorded yet") && text.contains("collection is OFF"));
        assert!(text.contains("none yet") && text.contains("n/a"));
        assert!(!text.contains("Top exit IPs"));
    }

    #[test]
    fn table_aligns_columns_and_leaves_the_last_unpadded() {
        let t = table(&[
            vec!["a".into(), "bbb".into(), "c".into()],
            vec!["aaaa".into(), "b".into(), "cc".into()],
        ]);
        assert_eq!(t, vec!["a     bbb  c", "aaaa  b    cc"]);
    }
}
