//! `cirquora system ...`: whole-system mode (docs/system-mode.md, docs/cli.md).

use crate::args::{
    ModeArg, SwitchArg, SystemCmd, SystemConnectArgs, SystemDisconnectArgs, SystemProtectionArgs,
    SystemRefreshArgs, SystemRestoreArgs,
};
use crate::cmds::{call, confirm, Ctx};
use crate::error::CliError;
use crate::fmt;
use cirquora_core::{
    AppSettings, ConnectMode, LaneStatus, ProtectionState, SystemState, SystemStatus,
};
use cirquora_ipc::{ClientConfig, Command, IpcClient, SystemRefreshResult, SystemRestoreResult};
use serde_json::json;
use std::time::Duration;

pub async fn run(ctx: &Ctx, cmd: SystemCmd) -> Result<(), CliError> {
    match cmd {
        SystemCmd::Connect(a) => connect(ctx, a).await,
        SystemCmd::Disconnect(a) => disconnect(ctx, a).await,
        SystemCmd::Status => status(ctx).await,
        SystemCmd::Lanes => lanes(ctx).await,
        SystemCmd::Refresh(a) => refresh(ctx, a).await,
        SystemCmd::Restore(a) => restore(ctx, a).await,
        SystemCmd::Protection(a) => protection(ctx, a).await,
    }
}

// ------------------------------------------------------------------ text helpers

pub fn mode_text(m: ConnectMode) -> &'static str {
    match m {
        ConnectMode::WholeSystem => "whole-system",
        ConnectMode::ProxyPool => "proxy-pool",
    }
}

pub fn state_text(s: &SystemState) -> String {
    match s {
        SystemState::Disconnected => "disconnected".into(),
        SystemState::Preparing => "preparing (installing the firewall rules and the TUN)".into(),
        SystemState::Connecting {
            lanes_up,
            lanes_total,
        } => format!("connecting ({lanes_up}/{lanes_total} lanes up)"),
        SystemState::Connected => "connected".into(),
        SystemState::Degraded {
            lanes_up,
            lanes_total,
        } => format!("degraded ({lanes_up}/{lanes_total} lanes alive)"),
        SystemState::Blocked => "BLOCKED (no live lane)".into(),
        SystemState::Disconnecting => "disconnecting".into(),
        SystemState::Failed { reason } => format!("failed: {reason}"),
    }
}

pub fn protection_text(p: &ProtectionState, enabled: bool) -> String {
    match p {
        ProtectionState::Off if enabled => "on (rules not installed: not connected)".into(),
        ProtectionState::Off => "OFF".into(),
        ProtectionState::Armed => "on (armed, traffic flows through Tor)".into(),
        ProtectionState::Blocking { since_ms } => format!(
            "on (BLOCKING the network since {}; nothing leaks)",
            fmt::timestamp(*since_ms)
        ),
        ProtectionState::Unavailable { reason } => format!("UNAVAILABLE: {reason}"),
    }
}

fn status_lines(s: &SystemStatus) -> Vec<String> {
    let mut v = vec![
        format!("Mode:         {}", mode_text(s.mode)),
        format!("State:        {}", state_text(&s.state)),
        format!(
            "Protection:   {}",
            protection_text(&s.protection, s.ip_protection_enabled)
        ),
        format!("Lanes:        {} alive of {}", s.lanes_alive, s.lanes_total),
    ];
    if !s.exit_countries.is_empty() {
        let c: Vec<&str> = s.exit_countries.iter().map(|c| c.as_str()).collect();
        v.push(format!("Exit countries: {}", c.join(", ")));
    }
    if let Some(ms) = s.median_latency_ms {
        v.push(format!("Latency:      {ms} ms (median of live lanes)"));
    }
    v.push(format!("Flows:        {} active", s.active_flows));
    v.push(format!(
        "Traffic:      in {}, out {}",
        fmt::bytes(s.bytes_in),
        fmt::bytes(s.bytes_out)
    ));
    v.push(format!(
        "Blocked UDP:  {} packet(s) (Tor cannot carry UDP)",
        s.blocked_udp_packets
    ));
    if let Some(e) = &s.last_error {
        v.push(format!("Last error:   {e}"));
    }
    v
}

fn lane_rows(lanes: &[LaneStatus], now_s: i64, color: bool) -> String {
    let rows: Vec<Vec<(String, String)>> = lanes
        .iter()
        .map(|l| {
            let st = fmt::state_name(l.state).to_string();
            let ip = l
                .exit
                .as_ref()
                .and_then(|e| e.ip)
                .map(|i| i.to_string())
                .unwrap_or_else(|| "-".into());
            let cc = l
                .exit
                .as_ref()
                .and_then(|e| e.country.as_ref())
                .map(|c| c.as_str().to_string())
                .unwrap_or_else(|| "-".into());
            let lat = l
                .latency_ms
                .map(|m| format!("{m} ms"))
                .unwrap_or_else(|| "-".into());
            let age = l
                .ip_changed_at
                .map(|t| fmt::duration(now_s.saturating_sub(t).max(0) as u64))
                .unwrap_or_else(|| "-".into());
            let dup = if l.duplicate_exit { "DUP" } else { "-" };
            let plain = [
                l.id.to_string(),
                st.clone(),
                ip,
                cc,
                lat,
                l.active_flows.to_string(),
                fmt::bytes(l.bytes_in),
                fmt::bytes(l.bytes_out),
                age,
                dup.to_string(),
            ];
            plain
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    if i == 1 {
                        (fmt::colorize(s, l.state, color), s.clone())
                    } else {
                        (s.clone(), s.clone())
                    }
                })
                .collect()
        })
        .collect();
    fmt::table(
        Some(&[
            "LANE", "STATE", "EXIT IP", "CC", "LATENCY", "FLOWS", "IN", "OUT", "IP AGE", "DUP",
        ]),
        &rows,
    )
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ------------------------------------------------------------------ commands

async fn fetch(c: &IpcClient) -> Result<SystemStatus, CliError> {
    call(c, Command::SystemStatus).await
}

async fn status(ctx: &Ctx) -> Result<(), CliError> {
    let c = ctx.connect_system(10).await?;
    let s = fetch(&c).await?;
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&s).unwrap_or_default());
        return Ok(());
    }
    for l in status_lines(&s) {
        println!("{l}");
    }
    if s.state == SystemState::Blocked && !ctx.quiet {
        eprintln!(
            "The network is blocked because Tor is not usable (this is the protection working). \
             `cirquora system refresh` retries; `cirquora system restore` lifts the block (exposes your IP)."
        );
    }
    Ok(())
}

async fn lanes(ctx: &Ctx) -> Result<(), CliError> {
    let c = ctx.connect_system(10).await?;
    let s = fetch(&c).await?;
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&s.lanes).unwrap_or_default());
        return Ok(());
    }
    if s.lanes.is_empty() {
        ctx.info(format!(
            "no lanes: whole-system mode is {}",
            state_text(&s.state)
        ));
        return Ok(());
    }
    print!("{}", lane_rows(&s.lanes, now_secs(), ctx.color));
    Ok(())
}

async fn refresh(ctx: &Ctx, a: SystemRefreshArgs) -> Result<(), CliError> {
    let c = ctx.connect_system(30).await?;
    let r: SystemRefreshResult = call(&c, Command::SystemRefreshLanes { ids: a.lanes }).await?;
    if ctx.json {
        ctx.print_json(&json!({ "refreshed": r.refreshed }));
    } else {
        ctx.info(format!(
            "new identity requested for {} lane(s)",
            r.refreshed
        ));
    }
    Ok(())
}

async fn disconnect(ctx: &Ctx, a: SystemDisconnectArgs) -> Result<(), CliError> {
    use cirquora_system::gateway::GrantKind;
    ctx.authorize(if a.restore_network {
        GrantKind::Restore
    } else {
        GrantKind::ProtectionOff
    })
    .await?;
    let c = ctx.connect_system(60).await?;
    let s: SystemStatus = call(
        &c,
        Command::SystemDisconnect {
            restore_network: a.restore_network,
        },
    )
    .await?;
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&s).unwrap_or_default());
    } else {
        ctx.info(if a.restore_network {
            "disconnected; the network was restored"
        } else {
            "disconnected"
        });
    }
    Ok(())
}

async fn protection(ctx: &Ctx, a: SystemProtectionArgs) -> Result<(), CliError> {
    let enable = a.state == SwitchArg::On;
    if !enable {
        confirm(
            "Switch the IP-exposure protection OFF? If Tor fails, your real IP address is exposed",
            a.yes,
        )?;
    }
    if !enable {
        ctx.authorize(cirquora_system::gateway::GrantKind::ProtectionOff)
            .await?;
    }
    let c = ctx.connect_system(60).await?;
    let s: SystemStatus = call(
        &c,
        Command::SystemSetProtection {
            enabled: enable,
            confirmed: !enable,
        },
    )
    .await?;
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&s).unwrap_or_default());
    } else {
        ctx.info(format!(
            "protection: {}",
            protection_text(&s.protection, s.ip_protection_enabled)
        ));
    }
    Ok(())
}

async fn connect(ctx: &Ctx, a: SystemConnectArgs) -> Result<(), CliError> {
    if a.no_protection {
        confirm(
            "Connect WITHOUT the IP-exposure protection? If Tor fails, your real IP address is exposed",
            a.yes,
        )?;
    }
    if a.accept_incomplete_relay_list {
        confirm(
            "Accept an incomplete Tor relay list? The kill switch then permits Tor's connections only on a \
             best-effort basis (the protection is weaker)",
            a.yes,
        )?;
    }
    let c = ctx.connect_system(60).await?;
    // Settings first (lanes / protection), validated by the daemon again.
    if a.lanes.is_some() || a.no_protection {
        let mut s: AppSettings = call(&c, Command::GetSettings).await?;
        if let Some(n) = a.lanes {
            s.system.lanes = n;
        }
        if a.no_protection {
            s.system.ip_protection = false;
        }
        let _: AppSettings = call(&c, Command::SetSettings { settings: s }).await?;
    }
    // `system connect` means whole-system unless `--mode proxy-pool` is given (the IPC default, the saved
    // mode, is for the desktop's one button).
    let mode = Some(match a.mode.unwrap_or(ModeArg::WholeSystem) {
        ModeArg::WholeSystem => ConnectMode::WholeSystem,
        ModeArg::ProxyPool => ConnectMode::ProxyPool,
    });
    // The helper step can take a while (firewall + TUN); the lanes then come up in the background.
    let first: SystemStatus = {
        let cfg = ClientConfig {
            request_timeout: ctx.secs(120),
            ..ClientConfig::default()
        };
        let long = ctx.connect_system_with(cfg).await?;
        call(
            &long,
            Command::SystemConnect {
                mode,
                accept_incomplete_relay_list: a.accept_incomplete_relay_list,
            },
        )
        .await?
    };
    let proxy_pool =
        first.mode == ConnectMode::ProxyPool && first.state == SystemState::Disconnected;
    if proxy_pool {
        if ctx.json {
            ctx.print_json(&serde_json::to_value(&first).unwrap_or_default());
        } else {
            ctx.info("proxy pool: engine and endpoints started (use `cirquora list`)");
        }
        return Ok(());
    }
    let mut last = first;
    if !a.no_wait {
        let deadline = std::time::Instant::now() + ctx.secs(180);
        let mut shown = String::new();
        loop {
            match &last.state {
                SystemState::Connected | SystemState::Degraded { .. } => break,
                SystemState::Failed { reason } => {
                    return Err(CliError::Daemon {
                        code: "netd_failed".into(),
                        message: reason.clone(),
                    })
                }
                SystemState::Disconnected => {
                    return Err(CliError::Other(
                        "whole-system mode disconnected while connecting".into(),
                    ))
                }
                _ => {}
            }
            if std::time::Instant::now() >= deadline {
                return Err(CliError::Daemon {
                    code: "timeout".into(),
                    message: format!(
                        "still {} after waiting; the network stays protected. Check `cirquora system status`",
                        state_text(&last.state)
                    ),
                });
            }
            let line = state_text(&last.state);
            if !ctx.quiet && !ctx.json && line != shown {
                eprintln!("{line}");
                shown = line;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            last = fetch(&c).await?;
        }
    }
    if ctx.json {
        ctx.print_json(&serde_json::to_value(&last).unwrap_or_default());
    } else {
        for l in status_lines(&last) {
            ctx.info(l);
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ restore (works without the daemon)

async fn restore(ctx: &Ctx, a: SystemRestoreArgs) -> Result<(), CliError> {
    if a.platform.is_some() && !a.dry_run {
        return Err(CliError::Usage(
            "--platform is only allowed together with --dry-run".into(),
        ));
    }
    let platform = match &a.platform {
        Some(p) => Some(cirquora_netd::backend::Platform::parse(p).ok_or_else(|| {
            CliError::Usage(format!("unknown platform '{p}' (linux, macos, windows)"))
        })?),
        None => None,
    };
    if a.dry_run {
        // Never contacts the daemon and never changes anything.
        let r = local_restore(true, platform).await?;
        return print_local(ctx, &r, "dry run");
    }
    confirm(
        "This removes ALL Cirquora network protection (kill switch, routes, TUN, DNS overrides). Your real IP \
         address is exposed to every application afterwards. Continue?",
        a.yes,
    )?;
    // Through the daemon when it runs (it also stops the session cleanly) ...
    let cfg = ClientConfig {
        connect_timeout: Duration::from_secs(2),
        request_timeout: ctx.secs(60),
        ..ClientConfig::default()
    };
    if ctx.service.is_some() {
        // The service cannot remove the kill switch without the user's grant (T10). When the gateway itself is
        // not running there is no service to ask: the emergency path must not depend on it (found on a real
        // Linux VM: with the gateway stopped `restore` was refused instead of falling back).
        match ctx
            .authorize(cirquora_system::gateway::GrantKind::Restore)
            .await
        {
            Ok(()) => {}
            Err(CliError::NotRunning(_)) => {
                return run_local(ctx, "the gateway and the daemon are not running").await
            }
            Err(e) => return Err(e),
        }
    }
    let conn = match &ctx.service {
        Some(svc) => {
            let ep = cirquora_ipc::Endpoint::from_path(svc.ipc_socket());
            let policy = cirquora_ipc::ServicePolicy {
                server_uids: svc.engine_uids.clone(),
                client_uids: vec![],
            };
            IpcClient::connect_service(&ep, &policy).await
        }
        None => IpcClient::connect_with(&ctx.endpoint, cfg).await,
    };
    let via_daemon = match conn {
        Ok(c) => Some(call::<SystemRestoreResult>(&c, Command::SystemRestore).await),
        // Only "nothing is listening" means no daemon. Any other failure (slow, refused, protocol) must NOT
        // silently switch to touching the network from here.
        Err(cirquora_ipc::IpcError::NotRunning(..)) => None,
        Err(e) => return Err(e.into()),
    };
    match via_daemon {
        Some(Ok(r)) => {
            if ctx.json {
                ctx.print_json(&json!({
                    "via": "daemon", "removed": r.removed,
                    "already_clean": r.already_clean, "errors": r.errors,
                }));
            } else if r.already_clean {
                ctx.info("nothing to remove: the network is already clean");
            } else {
                ctx.info("network restored (through the daemon). Removed:");
                for x in &r.removed {
                    ctx.info(format!("  - {x}"));
                }
            }
            if r.errors.is_empty() {
                Ok(())
            } else {
                for e in &r.errors {
                    eprintln!("ERROR: {e}");
                }
                Err(CliError::Partial)
            }
        }
        // ... and without it (daemon stopped/crashed, or its helper is gone): the same code as `cirquora-restore`.
        None => run_local(ctx, "the daemon is not running").await,
        Some(Err(CliError::Daemon { code, .. }))
            if code == "helper_missing" || code == "unsupported" =>
        {
            run_local(ctx, "the daemon cannot reach the helper").await
        }
        Some(Err(e)) => Err(e),
    }
}

async fn run_local(ctx: &Ctx, why: &str) -> Result<(), CliError> {
    // The daemonless restore edits the firewall, routes and /etc/resolv.conf and trusts only a root-owned state
    // directory. Run by an unprivileged user it can only fail half way, so say what to do before touching anything.
    #[cfg(unix)]
    if rustix::process::geteuid().as_raw() != 0 {
        return Err(CliError::Other(format!(
            "{why}, and the daemonless restore needs administrator rights: run `sudo cirquora system restore --yes` \
             (or `sudo cirquora-restore --yes`)"
        )));
    }
    if !ctx.quiet && !ctx.json {
        eprintln!(
            "{why}: running the daemonless restore directly (the same code as `cirquora-restore`; \
             needs administrator rights)"
        );
    }
    let r = local_restore(false, None).await?;
    print_local(ctx, &r, "daemonless")
}

async fn local_restore(
    dry_run: bool,
    platform: Option<cirquora_netd::backend::Platform>,
) -> Result<cirquora_netd::RestoreReport, CliError> {
    cirquora_netd::restore::run_restore(&cirquora_netd::restore::RestoreOptions {
        dry_run,
        state_dir: None,
        platform,
    })
    .await
    .map_err(|e| {
        let hint = if matches!(e, cirquora_netd::NetdError::Permission(_)) {
            " (run as root / Administrator)"
        } else {
            ""
        };
        CliError::Other(format!("restore failed: {e}{hint}"))
    })
}

fn print_local(ctx: &Ctx, r: &cirquora_netd::RestoreReport, via: &str) -> Result<(), CliError> {
    if ctx.json {
        ctx.print_json(&json!({
            "via": via, "dry_run": r.dry_run, "removed": r.removed,
            "already_clean": r.already_clean, "errors": r.errors, "commands": r.commands,
        }));
    } else {
        print!("{}", cirquora_netd::restore::render_report(r));
    }
    if r.errors.is_empty() {
        Ok(())
    } else {
        Err(CliError::Partial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stopped gateway is "not running" (so `restore` can fall back), a missing/foreign directory is not.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_stopped_gateway_is_reported_as_not_running() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = |sock: String| Ctx {
            json: false,
            color: false,
            quiet: true,
            verbose: 0,
            endpoint: cirquora_ipc::Endpoint::from_path("/nonexistent/d.sock"),
            timeout: None,
            service: Some(cirquora_system::service::ServiceConfig {
                controller_uids: vec![rustix::process::geteuid().as_raw()],
                control_socket: Some(sock),
                ..Default::default()
            }),
        };
        // directory of the right owner, nobody listening: ConnectionRefused / NotFound
        let sock = dir.path().join("control.sock");
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o750),
        )
        .unwrap();
        let e = ctx(sock.display().to_string())
            .authorize(cirquora_system::gateway::GrantKind::Restore)
            .await
            .unwrap_err();
        assert!(matches!(e, CliError::NotRunning(_)), "{e:?}");
        // the directory does not exist at all
        let e = ctx("/nonexistent-dir/control.sock".into())
            .authorize(cirquora_system::gateway::GrantKind::Restore)
            .await
            .unwrap_err();
        assert!(matches!(e, CliError::NotRunning(_)), "{e:?}");
    }

    #[test]
    fn texts_are_honest() {
        assert!(state_text(&SystemState::Blocked).contains("BLOCKED"));
        assert!(state_text(&SystemState::Connecting {
            lanes_up: 3,
            lanes_total: 12
        })
        .contains("3/12"));
        assert_eq!(protection_text(&ProtectionState::Off, false), "OFF");
        assert!(protection_text(&ProtectionState::Off, true).contains("not connected"));
        assert!(
            protection_text(&ProtectionState::Blocking { since_ms: 0 }, true)
                .contains("nothing leaks")
        );
    }
}
