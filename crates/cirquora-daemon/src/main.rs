//! `cirquora-daemon`: headless host of the endpoint pool.

use anyhow::{Context, Result};
use cirquora_core::EngineKind;
use cirquora_daemon::fdlimit;
use cirquora_daemon::{
    default_secrets, make_engine_with, EngineOptions, IpcHandler, Manager, ManagerConfig,
};
use cirquora_ipc::{Endpoint, IpcError, IpcServer, ServerConfig};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[cfg(all(windows, feature = "windows-service"))]
mod service_windows;

#[derive(Copy, Clone, Debug, ValueEnum)]
enum EngineArg {
    /// In-process fake Tor client. Development/tests only (cargo feature `mock-engine`).
    #[cfg(feature = "mock-engine")]
    Mock,
    /// Embedded Arti (pure Rust).
    Arti,
    /// Official C Tor binary driven over its control port (needs `tor` installed).
    Ctor,
}

#[derive(Parser)]
#[command(
    name = "cirquora-daemon",
    version,
    about = "Cirquora Tor proxy orchestrator daemon"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
    #[command(flatten)]
    run: RunArgs,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon in the foreground (default).
    Run(RunArgs),
    /// Windows Service management and entry point (cargo feature `windows-service`).
    #[cfg(all(windows, feature = "windows-service"))]
    #[command(subcommand)]
    Service(service_windows::ServiceCmd),
}

#[derive(clap::Args, Clone)]
struct RunArgs {
    /// Data directory (database, Tor state). Default: platform data dir / CIRQUORA_DATA_DIR.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Tor engine backend. Default: the engine stored in settings.
    #[arg(long, value_enum)]
    engine: Option<EngineArg>,
    /// Path of the `tor` binary for `--engine ctor` (default: $CIRQUORA_TOR_BIN, then PATH).
    #[arg(long, value_name = "PATH")]
    tor_bin: Option<PathBuf>,
    /// IPC socket path / pipe name. Default: $CIRQUORA_SOCKET, then the per-user runtime location.
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Log filter (RUST_LOG syntax).
    #[arg(long, default_value = "info")]
    log: String,
    /// Run as the whole-system ENGINE SERVICE: the process must run as the dedicated engine account named in the
    /// root-owned `service.json`, which must agree with the helper's `netd.json` pin; it talks to the helper only
    /// through the gateway and serves the interactive users on a group-restricted socket. Fails closed on any mismatch. Needs `--data-dir`.
    #[cfg(feature = "system")]
    #[arg(long)]
    system_service: bool,
    /// `service.json` of the engine service (default: the platform path).
    #[cfg(feature = "system")]
    #[arg(long, value_name = "FILE", requires = "system_service")]
    service_config: Option<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    #[cfg(all(windows, feature = "windows-service"))]
    let mut service_mode = false;
    let args = match cli.command {
        Some(Cmd::Run(a)) => a,
        #[cfg(all(windows, feature = "windows-service"))]
        Some(Cmd::Service(service_windows::ServiceCmd::Install(i))) => {
            return service_windows::install(i)
        }
        #[cfg(all(windows, feature = "windows-service"))]
        Some(Cmd::Service(service_windows::ServiceCmd::Uninstall)) => {
            return service_windows::uninstall()
        }
        #[cfg(all(windows, feature = "windows-service"))]
        Some(Cmd::Service(service_windows::ServiceCmd::Run(a))) => {
            service_mode = true;
            a
        }
        None => cli.run,
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("RUST_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&args.log)),
        )
        .with_target(false)
        .init();
    #[cfg(all(windows, feature = "windows-service"))]
    if service_mode {
        return service_windows::dispatch(args);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("cirquora")
        .build()?;
    rt.block_on(run(args))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
    }
    #[cfg(windows)]
    {
        // Ctrl+C, Ctrl+Break, console close (`taskkill` without /F, closing the host window),
        // logoff and system shutdown all take the same graceful path.
        use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
        // Service Control Manager stop/shutdown (cargo feature `windows-service`).
        #[cfg(feature = "windows-service")]
        let svc = service_windows::stop_token();
        #[cfg(not(feature = "windows-service"))]
        let svc = tokio_util::sync::CancellationToken::new();
        let (Ok(mut c), Ok(mut b), Ok(mut cl), Ok(mut lo), Ok(mut sd)) = (
            ctrl_c(),
            ctrl_break(),
            ctrl_close(),
            ctrl_logoff(),
            ctrl_shutdown(),
        ) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = c.recv() => {},
            _ = b.recv() => {},
            _ = cl.recv() => {},
            _ = lo.recv() => {},
            _ = sd.recv() => {},
            _ = svc.cancelled() => {},
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Best-effort protected DACL (current user + SYSTEM) for the data dir; failure only warns.
#[cfg(windows)]
fn harden_windows(path: &std::path::Path, is_dir: bool) {
    if let Err(e) = cirquora_ipc::restrict_to_current_user(path, is_dir) {
        tracing::warn!(path = %path.display(), error = %e, "cannot restrict the ACL of the data dir");
    }
}

/// `--socket` wins over `CIRQUORA_SOCKET`; an empty value counts as unset.
fn resolve_socket(flag: Option<PathBuf>, env: Option<std::ffi::OsString>) -> Option<PathBuf> {
    flag.filter(|p| !p.as_os_str().is_empty())
        .or_else(|| env.filter(|v| !v.is_empty()).map(PathBuf::from))
}

/// Start-up of `--system-service`: read the root-owned configs, verify the process identity against the pin.
/// Returns the context for `SystemOptions::service`.
#[cfg(feature = "system")]
fn service_context(args: &RunArgs) -> Result<cirquora_daemon::system::ServiceContext> {
    use cirquora_system::service::{default_service_config_path, NetdConfigPin, ServiceConfig};
    if args.socket.is_some() || std::env::var_os("CIRQUORA_SOCKET").is_some() {
        anyhow::bail!("--system-service uses the socket of service.json; --socket / CIRQUORA_SOCKET are not allowed");
    }
    if args.data_dir.is_none() {
        anyhow::bail!("--system-service needs --data-dir (the service account has no home)");
    }
    let path = args
        .service_config
        .clone()
        .unwrap_or_else(|| PathBuf::from(default_service_config_path()));
    let svc = ServiceConfig::load(&path).with_context(|| {
        format!(
            "service config {} is missing or not trusted",
            path.display()
        )
    })?;
    let pin = NetdConfigPin::new(svc.netd_config_path());
    let netd = pin
        .load_config()
        .context("the helper's netd.json is missing or not trusted")?;
    cirquora_daemon::system::ServiceContext::verify(svc, &pin, Some(&netd))
        .context("refusing to run the engine service")
}

async fn run(args: RunArgs) -> Result<()> {
    // Fail closed BEFORE any state is touched: the engine service runs as the engine account or not at all.
    #[cfg(feature = "system")]
    let service = if args.system_service {
        Some(Arc::new(service_context(&args)?))
    } else {
        None
    };
    #[cfg(not(feature = "system"))]
    let service: Option<Arc<()>> = None;
    let data_dir = match args.data_dir.clone() {
        Some(d) => {
            #[cfg(windows)]
            let existed = d.exists();
            // Unix: create 0700 / verify ownership and tighten, fail closed on a foreign
            // directory. A symlink is only accepted if we own it.
            cirquora_storage::prepare_data_dir(&d).context("unsafe or unusable data dir")?;
            // Windows: lock a data dir that we just created down to the current user and SYSTEM.
            // A pre-existing user-chosen directory is left alone (it may be shared on purpose).
            #[cfg(windows)]
            if !existed {
                harden_windows(&d, true);
            }
            d
        }
        None => {
            let d = cirquora_storage::ensure_data_dir()?;
            // The default per-user data dir is ours alone: keep its ACL private (idempotent).
            #[cfg(windows)]
            harden_windows(&d, true);
            d
        }
    };
    let db = data_dir.join("cirquora.db");

    // Descriptor budget: raise the soft limit, then make sure the configured max_endpoints fits.
    let fd_limit = fdlimit::raise_nofile_limit();
    // Read-only peek: the manager opens the database itself and owns corruption recovery and
    // upgrade reporting, which a real `Storage::open` here would swallow.
    let stored = cirquora_storage::Storage::peek_settings(&db)
        .await
        .unwrap_or_default();
    fdlimit::ensure_capacity(fd_limit, stored.limits.max_endpoints)?;

    // Engine kind: flag > stored settings.
    let kind = match args.engine {
        #[cfg(feature = "mock-engine")]
        Some(EngineArg::Mock) => EngineKind::Mock,
        Some(EngineArg::Arti) => EngineKind::Arti,
        Some(EngineArg::Ctor) => EngineKind::CTor,
        None => stored.engine,
    };
    // A database written by a development build may name the mock engine; production builds
    // do not contain it, so fall back to the real default instead of refusing to start.
    #[cfg(not(feature = "mock-engine"))]
    let kind = if kind == EngineKind::Mock {
        tracing::warn!("stored engine is `mock`, which this build does not include; using arti");
        EngineKind::Arti
    } else {
        kind
    };
    let engine = make_engine_with(
        kind,
        &data_dir,
        &EngineOptions {
            tor_bin: args.tor_bin.clone(),
        },
    )?;
    let mut cfg = ManagerConfig::new(&db, engine);
    #[cfg(feature = "system")]
    {
        cfg.system.service = service.clone();
    }
    cfg.secrets = default_secrets();
    cfg.fd_limit = Some(fd_limit);
    // Self-updating local GeoIP database (the mock engine has no network, so no updates).
    cfg.geoip.updates = kind != EngineKind::Mock;
    let mgr = Manager::open(cfg).await?;

    // Precedence (same as the CLI and the desktop app): --socket > CIRQUORA_SOCKET > default.
    #[cfg(feature = "system")]
    let svc_cfg = service.as_ref().map(|s| s.config.clone());
    #[cfg(not(feature = "system"))]
    let svc_cfg: Option<()> = None;
    let endpoint = match &svc_cfg {
        #[cfg(feature = "system")]
        Some(c) => Endpoint::from_path(c.ipc_socket()),
        #[cfg(not(feature = "system"))]
        Some(()) => unreachable!(),
        None => resolve_socket(args.socket.clone(), std::env::var_os("CIRQUORA_SOCKET"))
            .map(Endpoint::from_path)
            .unwrap_or_else(Endpoint::default_for_user),
    };
    let handler = IpcHandler::new(mgr.clone());
    let stop_requested = handler.shutdown_requested();
    let bound = match &svc_cfg {
        // Service endpoint: owned by the engine account, group-restricted, only the listed users admitted.
        #[cfg(not(feature = "system"))]
        Some(()) => unreachable!(),
        #[cfg(feature = "system")]
        Some(c) => {
            IpcServer::bind_service(
                endpoint.clone(),
                cirquora_ipc::ServicePolicy {
                    server_uids: vec![],
                    client_uids: c.user_uids.clone(),
                },
                Arc::new(handler),
                ServerConfig::default(),
            )
            .await
        }
        None => IpcServer::bind(endpoint.clone(), Arc::new(handler), ServerConfig::default()).await,
    };
    let server = match bound {
        Ok(s) => s,
        Err(IpcError::AlreadyRunning(p)) => {
            mgr.shutdown().await;
            anyhow::bail!("a Cirquora daemon is already running on {p}");
        }
        Err(e) => {
            mgr.shutdown().await;
            return Err(e).context("cannot bind IPC endpoint");
        }
    };
    tracing::info!(socket = %endpoint.display(), engine = ?kind, "cirquora-daemon ready");

    #[cfg(feature = "http-api")]
    let http = cirquora_daemon::http_api::spawn_if_enabled(&mgr, &data_dir).await?;

    let recover = {
        let m = mgr.clone();
        tokio::spawn(async move { m.recover().await })
    };

    // Whole-system mode: measure the kernel (rules of an earlier run), then honour `auto_connect`.
    let system_init = {
        let m = mgr.clone();
        tokio::spawn(async move { m.system_init().await })
    };

    tokio::select! {
        _ = shutdown_signal() => tracing::info!("shutdown signal received"),
        _ = stop_requested.cancelled() => tracing::info!("shutdown requested over IPC"),
    }
    recover.abort();
    system_init.abort();
    #[cfg(feature = "http-api")]
    if let Some(h) = http {
        h.stop().await;
    }
    server.shutdown(Duration::from_secs(2)).await;
    mgr.shutdown().await;
    if mgr.system_rules_left_in_place() {
        tracing::warn!(
            "network protection stays armed in the kernel and the network remains blocked \
             (restart the daemon and connect, or run `cirquora system restore`)"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_precedence_flag_then_env_then_default() {
        let p = |s: &str| Some(PathBuf::from(s));
        let e = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(resolve_socket(p("/f"), e("/e")), p("/f"));
        assert_eq!(resolve_socket(None, e("/e")), p("/e"));
        assert_eq!(resolve_socket(None, None), None);
        assert_eq!(resolve_socket(None, e("")), None);
        assert_eq!(resolve_socket(p(""), e("/e")), p("/e"));
    }
}
