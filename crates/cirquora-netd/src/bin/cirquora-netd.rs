//! `cirquora-netd`: the privileged helper process.
//!
//! Usage: cirquora-netd [--config FILE] [--dry-run] [--mock] [--socket PATH] [--allow-uid N]...
//!                      [--reapply-only] [--check-state] [--accept-downgrade]
//!                      [--restore-on-idle SECS] [--reconcile-secs SECS]
//!        cirquora-netd service run                (Windows SCM entry; the installer registers this)
//!        cirquora-netd confirm [--config FILE] [--socket PATH]
//!                                                 (root only: print a one-time token that lets a controller turn
//!                                                  protection OFF; run it through pkexec/sudo so a human authenticates)
//!
//! Runs as root/SYSTEM (installed by the platform installer). `--mock` uses the in-memory backend (tests);
//! `--dry-run` prints commands instead of executing them.
//!
//! `--reapply-only` is the boot unit: it FAILS CLOSED. If the persisted plan cannot be re-armed for any
//! reason it installs a minimal emergency default-deny (loopback + DHCP/ND only), logs loudly and exits
//! non-zero (3 refused-version, 4 fail-closed, 5 even that failed); see `cirquora_netd::helper`.

use cirquora_netd::config::NetdConfig;
use cirquora_netd::helper::*;
use cirquora_netd::server::NetdServer;
use std::path::PathBuf;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!(
        "usage: cirquora-netd [--config FILE] [--dry-run] [--mock] [--socket PATH] [--allow-uid N] \
         [--reapply-only] [--check-state] [--accept-downgrade] [--restore-on-idle SECS] [--reconcile-secs SECS]\n       \
         cirquora-netd service run   (Windows)"
    );
    std::process::exit(EXIT_USAGE)
}

struct Args {
    cfg_path: Option<PathBuf>,
    opts: HelperOptions,
    socket: Option<String>,
    uids: Vec<u32>,
    idle: Option<u64>,
    reconcile: Option<u64>,
    service_run: bool,
    confirm: bool,
}

fn parse_args() -> Args {
    let mut a = Args {
        cfg_path: None,
        opts: HelperOptions::default(),
        socket: None,
        uids: vec![],
        idle: None,
        reconcile: None,
        service_run: false,
        confirm: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--config" => a.cfg_path = it.next().map(PathBuf::from).or_else(|| usage()),
            "--dry-run" => a.opts.dry_run = true,
            "--mock" => a.opts.mock = true,
            "--reapply-only" => a.opts.reapply_only = true,
            "--check-state" => a.opts.check_state = true,
            "--accept-downgrade" => a.opts.accept_downgrade = true,
            "--socket" => a.socket = it.next().or_else(|| usage()),
            "--allow-uid" => a.uids.push(
                it.next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| usage()),
            ),
            "--restore-on-idle" => {
                a.idle = Some(
                    it.next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or_else(|| usage()),
                )
            }
            "--reconcile-secs" => {
                a.reconcile = Some(
                    it.next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or_else(|| usage()),
                )
            }
            "confirm" => a.confirm = true,
            "service" => {
                // `service run [--config FILE ...]`: the other flags are parsed as usual.
                if it.next().as_deref() == Some("run") {
                    a.service_run = true;
                } else {
                    usage()
                }
            }
            _ => usage(),
        }
    }
    a
}

fn effective_config(a: &Args) -> Result<NetdConfig, String> {
    let mut cfg = load_config(a.cfg_path.as_deref()).map_err(|e| e.to_string())?;
    cfg.allowed_uids.extend(a.uids.iter().copied());
    if a.socket.is_some() {
        cfg.socket = a.socket.clone();
    }
    if a.idle.is_some() {
        cfg.restore_on_idle_secs = a.idle;
    }
    if a.reconcile.is_some() {
        cfg.reconcile_secs = a.reconcile;
    }
    Ok(cfg)
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();
}

/// The configuration could not be used. Fail CLOSED when a boot re-arm was asked for: a broken netd.json must not
/// turn a persisted kill switch into an open machine.
async fn bad_config(a: &Args, why: &str) -> i32 {
    eprintln!("cirquora-netd: {why}");
    if a.opts.reapply_only && !a.opts.dry_run && !a.opts.mock {
        let cfg = NetdConfig::default();
        let engine = build_engine(&cfg, &a.opts);
        let r = engine.emergency_block().await;
        return match r {
            Ok(_) => {
                eprintln!("cirquora-netd: FAIL-CLOSED: emergency default-deny installed (config unusable)");
                EXIT_FAIL_CLOSED
            }
            Err(e) => {
                eprintln!("cirquora-netd: FAIL-OPEN RISK: emergency default-deny failed: {e}");
                EXIT_OPEN
            }
        };
    }
    EXIT_FAIL
}

async fn run_console(a: Args) -> i32 {
    let cfg = match effective_config(&a) {
        Ok(c) => c,
        Err(e) => return bad_config(&a, &e).await,
    };
    if a.opts.check_state {
        return match check_state(&cfg) {
            Ok(m) => {
                println!("{m}");
                EXIT_OK
            }
            Err(e) => {
                eprintln!("state check failed: {e}");
                EXIT_REFUSED
            }
        };
    }
    // Serving with an unusable pin/config is refused (validate runs inside startup); reapply-only is handled by
    // the fail-closed path below.
    let (engine, boot) = match startup(&cfg, &a.opts).await {
        Ok(x) => x,
        Err((code, msg)) => {
            return if a.opts.reapply_only {
                bad_config(&a, &msg).await
            } else {
                eprintln!("cirquora-netd: {msg}");
                code
            };
        }
    };
    if a.opts.reapply_only {
        if boot.exit_code() != EXIT_OK {
            eprintln!("cirquora-netd: boot re-arm did not succeed: {boot:?}");
        }
        return boot.exit_code();
    }
    if let Boot::FailClosed {
        refused: true,
        cause,
    } = &boot
    {
        // Version/rollback problem: this binary must not serve (it could rewrite state it does not understand).
        eprintln!("cirquora-netd: refusing to serve: {cause}");
        return EXIT_REFUSED;
    }
    let sc = match server_config(&cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return EXIT_FAIL;
        }
    };
    let server: Arc<NetdServer> = NetdServer::new(engine, sc);
    let cancel = tokio_util::sync::CancellationToken::new();
    server.spawn_watchdog(cancel.clone());
    server.spawn_reconciler(cancel.clone());
    let c2 = cancel.clone();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            if let Ok(mut term) = signal(SignalKind::terminate()) {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            } else {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        c2.cancel();
    });
    match serve_forever(server, &cfg, cancel).await {
        Ok(()) => EXIT_OK,
        Err(e) => {
            eprintln!("cannot serve: {e}");
            EXIT_FAIL
        }
    }
}

/// `cirquora-netd confirm`: ask the running helper (as root) for a one-time protection-off token and print it.
async fn run_confirm(a: Args) -> i32 {
    #[cfg(unix)]
    if rustix::process::geteuid().as_raw() != 0 {
        eprintln!("cirquora-netd confirm: must run as root (use pkexec or sudo: the authentication IS the confirmation)");
        return EXIT_FAIL;
    }
    let cfg = match effective_config(&a) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cirquora-netd confirm: {e}");
            return EXIT_FAIL;
        }
    };
    let c = cirquora_netd::NetdClient::new(cirquora_netd::transport::Endpoint::system(
        cfg.socket_path(),
    ));
    match c.issue_off_token().await {
        Ok((tok, ttl)) => {
            println!("{tok}");
            eprintln!("token valid for {ttl}s, single use");
            EXIT_OK
        }
        Err(e) => {
            eprintln!("cirquora-netd confirm: {e} (is the helper running?)");
            EXIT_FAIL
        }
    }
}

fn main() {
    let a = parse_args();
    init_tracing();
    if a.confirm {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        std::process::exit(rt.block_on(run_confirm(a)));
    }
    if a.service_run {
        #[cfg(windows)]
        {
            std::process::exit(service::run(a));
        }
        #[cfg(not(windows))]
        {
            eprintln!("`service run` is the Windows Service Control Manager entry point");
            std::process::exit(EXIT_USAGE);
        }
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let code = rt.block_on(run_console(a));
    std::process::exit(code);
}

/// Windows Service Control Manager mode (`cirquora-netd.exe service run`), registered by the installer with
/// `start= auto`, `depend= BFE` (the persistent WFP filters live in the Base Filtering Engine).
///
/// Start order: StartPending -> read config (a broken config fails CLOSED: the emergency filters go in) ->
/// boot re-arm (persisted plan, else emergency default-deny) -> Running. A fail-closed/open boot reports a
/// service-specific exit code (4/5) and stops, so `sc failure` actions restart it and nothing shows "success".
/// Stop/Shutdown never touches the filters: the persistent WFP filters stay in place by design.
/// Compiled for Windows only; NOT run on Windows (see docs/system-mode-windows.md).
#[cfg(windows)]
mod service {
    use super::*;
    use std::ffi::OsString;
    use std::sync::OnceLock;
    use std::time::Duration;
    use windows_service::service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::{define_windows_service, service_dispatcher};

    const NAME: &str = "cirquora-netd";
    static ARGS: OnceLock<std::sync::Mutex<Option<Args>>> = OnceLock::new();

    define_windows_service!(ffi_service_main, service_main);

    pub fn run(a: Args) -> i32 {
        let _ = ARGS.set(std::sync::Mutex::new(Some(a)));
        match service_dispatcher::start(NAME, ffi_service_main) {
            Ok(()) => EXIT_OK,
            Err(e) => {
                eprintln!(
                    "service dispatcher: {e} (run this only through the Service Control Manager)"
                );
                EXIT_FAIL
            }
        }
    }

    fn status(
        state: ServiceState,
        code: u32,
        accept: ServiceControlAccept,
        hint: u64,
    ) -> ServiceStatus {
        ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: if code == 0 {
                ServiceExitCode::Win32(0)
            } else {
                ServiceExitCode::ServiceSpecific(code)
            },
            checkpoint: 0,
            wait_hint: Duration::from_secs(hint),
            process_id: None,
        }
    }

    fn service_main(_args: Vec<OsString>) {
        let a = ARGS
            .get()
            .and_then(|m| m.lock().ok().and_then(|mut g| g.take()))
            .expect("service arguments");
        let cancel = tokio_util::sync::CancellationToken::new();
        let c2 = cancel.clone();
        let handler = move |c| match c {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                // Only the helper stops; the persistent WFP filters stay (kill switch survives).
                c2.cancel();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(h) = service_control_handler::register(NAME, handler) else {
            return;
        };
        let none = ServiceControlAccept::empty();
        let _ = h.set_service_status(status(ServiceState::StartPending, 0, none, 30));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let code = rt.block_on(async {
            let cfg = match effective_config(&a) {
                Ok(c) => c,
                Err(e) => {
                    return bad_config(
                        &Args {
                            opts: HelperOptions {
                                reapply_only: true,
                                ..a.opts.clone()
                            },
                            ..a
                        },
                        &e,
                    )
                    .await
                }
            };
            let (engine, boot) = match startup(&cfg, &a.opts).await {
                Ok(x) => x,
                Err((code, msg)) => {
                    eprintln!("cirquora-netd: {msg}");
                    return code;
                }
            };
            if boot.exit_code() != EXIT_OK {
                eprintln!("cirquora-netd: boot re-arm did not succeed: {boot:?}");
                return boot.exit_code();
            }
            let sc = match server_config(&cfg) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{e}");
                    return EXIT_FAIL;
                }
            };
            let server = NetdServer::new(engine, sc);
            server.spawn_watchdog(cancel.clone());
            server.spawn_reconciler(cancel.clone());
            let accept = ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN;
            let _ = h.set_service_status(status(ServiceState::Running, 0, accept, 0));
            match serve_forever(server, &cfg, cancel.clone()).await {
                Ok(()) => EXIT_OK,
                Err(e) => {
                    eprintln!("cannot serve: {e}");
                    EXIT_FAIL
                }
            }
        });
        let _ = h.set_service_status(status(
            ServiceState::Stopped,
            code as u32,
            ServiceControlAccept::empty(),
            0,
        ));
    }
}
