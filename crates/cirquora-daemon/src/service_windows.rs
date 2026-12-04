//! Windows Service mode (`cirquora-daemon service install|uninstall|run`), cargo feature
//! `windows-service`.
//!
//! Design notes (unverified on a Windows host; this module is compile-checked only):
//! * `service install --user <account>` registers an auto-start service that runs
//!   `cirquora-daemon service run [flags]`. The default pipe name and the pipe DACL are per user
//!   (`\\.\pipe\cirquora-<SID>`, current user + SYSTEM), so the service MUST run as the account
//!   that uses the GUI/CLI; a LocalSystem service would be unreachable to that user. Hence
//!   `--user` is required; the password is read from the `CIRQUORA_SERVICE_PASSWORD` environment
//!   variable (never from argv, which is visible to other processes), or omitted for accounts
//!   without a password requirement (managed/virtual service accounts such as `NT SERVICE\..`).
//! * `service run` is what the Service Control Manager launches. Stop/Shutdown controls cancel
//!   the token that the daemon's `shutdown_signal` already awaits, so the normal ordered
//!   shutdown runs; the SCM is told `StopPending` while it does.
//! * No Windows Event Log integration: tracing goes to stderr, which a service does not have.

use crate::{run, RunArgs};
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::sync::OnceLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

const SERVICE_NAME: &str = "CirquoraDaemon";
const SERVICE_DISPLAY: &str = "Cirquora Tor proxy daemon";
const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;

#[derive(clap::Subcommand)]
pub enum ServiceCmd {
    /// Register the Windows service (auto start). Needs an elevated prompt.
    Install(InstallArgs),
    /// Stop (if running) and remove the Windows service. Needs an elevated prompt.
    Uninstall,
    /// Entry point used by the Service Control Manager; not meant to be run by hand.
    Run(RunArgs),
}

#[derive(clap::Args, Clone)]
pub struct InstallArgs {
    /// Account the service runs as, e.g. `.\alice` or `DOMAIN\alice` (must be the account that
    /// uses Cirquora: the IPC pipe is private to that user). Password: env
    /// CIRQUORA_SERVICE_PASSWORD.
    #[arg(long)]
    user: String,
    /// Flags passed to `service run` (everything after `--`), e.g. `-- --engine arti`.
    #[arg(last = true)]
    run_flags: Vec<OsString>,
}

static RUN_ARGS: OnceLock<RunArgs> = OnceLock::new();
static STOP: OnceLock<CancellationToken> = OnceLock::new();

/// Cancelled when the SCM asks the service to stop or the system shuts down. Awaited by the
/// daemon's `shutdown_signal` (a never-cancelled token when not running as a service).
pub fn stop_token() -> CancellationToken {
    STOP.get_or_init(CancellationToken::new).clone()
}

pub fn install(a: InstallArgs) -> Result<()> {
    let manager =
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CREATE_SERVICE)
            .context("cannot open the service manager (run from an elevated prompt)")?;
    let mut launch: Vec<OsString> = vec!["service".into(), "run".into()];
    launch.extend(a.run_flags);
    let password = std::env::var_os("CIRQUORA_SERVICE_PASSWORD");
    let info = ServiceInfo {
        name: SERVICE_NAME.into(),
        display_name: SERVICE_DISPLAY.into(),
        service_type: SERVICE_TYPE,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe().context("cannot locate own executable")?,
        launch_arguments: launch,
        dependencies: vec![],
        account_name: Some(a.user.into()),
        account_password: password,
    };
    let service = manager
        .create_service(&info, ServiceAccess::CHANGE_CONFIG)
        .context("cannot create the service")?;
    service
        .set_description("Cirquora: local Tor proxy-pool orchestrator (headless daemon).")
        .context("service created, but setting its description failed")?;
    println!("service {SERVICE_NAME} installed; start it with: sc start {SERVICE_NAME}");
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .context("cannot open the service manager (run from an elevated prompt)")?;
    let service = manager
        .open_service(
            SERVICE_NAME,
            ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
        )
        .context("cannot open the service (is it installed?)")?;
    if service.query_status()?.current_state != ServiceState::Stopped {
        let _ = service.stop();
        for _ in 0..50 {
            if service.query_status()?.current_state == ServiceState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    service.delete().context("cannot delete the service")?;
    println!("service {SERVICE_NAME} removed");
    Ok(())
}

/// Hand the process over to the SCM dispatcher; returns when the service has stopped.
pub fn dispatch(args: RunArgs) -> Result<()> {
    let _ = RUN_ARGS.set(args);
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .context("not started by the Service Control Manager (use `run` for a foreground daemon)")
}

define_windows_service!(ffi_service_main, service_main);

fn status(
    state: ServiceState,
    accept: ServiceControlAccept,
    code: u32,
    hint: Duration,
) -> ServiceStatus {
    ServiceStatus {
        service_type: SERVICE_TYPE,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: hint,
        process_id: None,
    }
}

fn service_main(_scm_args: Vec<OsString>) {
    if let Err(e) = service_body() {
        tracing::error!(error = %e, "service failed");
    }
}

fn service_body() -> Result<()> {
    let stop = stop_token();
    let stop_for_handler = stop.clone();
    let handle = service_control_handler::register(SERVICE_NAME, move |ctl| match ctl {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            stop_for_handler.cancel();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })
    .context("cannot register the service control handler")?;

    let accept = ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN;
    let _ = handle.set_service_status(status(
        ServiceState::StartPending,
        ServiceControlAccept::empty(),
        0,
        Duration::from_secs(30),
    ));

    let result = (|| -> Result<()> {
        let args = RUN_ARGS
            .get()
            .cloned()
            .context("service arguments missing")?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("cirquora")
            .build()?;
        let _ = handle.set_service_status(status(
            ServiceState::Running,
            accept,
            0,
            Duration::default(),
        ));
        rt.block_on(run(args))
    })();

    let _ = handle.set_service_status(status(
        ServiceState::StopPending,
        ServiceControlAccept::empty(),
        0,
        Duration::from_secs(10),
    ));
    let exit = u32::from(result.is_err());
    if let Err(e) = &result {
        tracing::error!(error = %e, "daemon exited with an error");
    }
    let _ = handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        exit,
        Duration::default(),
    ));
    result
}
