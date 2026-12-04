//! `cirquora-gateway`: the CONTROLLER of whole-system mode (privilege separation).
//!
//! Runs as the dedicated controller account (`cirquora-ctl` / `_cirquora_gw`), the only peer of the privileged
//! helper `cirquora-netd` (`netd.json: allowed_uids`). It serves two sockets:
//!
//! * the **gateway socket** (netd wire protocol) for the engine service only: safe operations are forwarded to the
//!   helper, `disarm`/`restore` only while a user grant is in force (see `cirquora_system::gateway`);
//! * the **control socket** for the interactive users listed in `service.json`: they create the grants.
//!
//! It fails closed on any identity mismatch (not the controller account, `service.json` not root-owned, `netd.json`
//! disagreeing with the roles). Unix only; the Windows transport is not implemented (docs/system-mode-windows.md).

#[cfg(not(unix))]
fn main() {
    eprintln!(
        "cirquora-gateway: the privilege-separated controller is not implemented on this platform \
         (Windows named-pipe transport for the gateway is unverified work, see docs/system-mode-windows.md)"
    );
    std::process::exit(2);
}

#[cfg(unix)]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    use clap::Parser;

    #[derive(Parser)]
    #[command(
        name = "cirquora-gateway",
        version,
        about = "Controller of Cirquora whole-system mode"
    )]
    struct Cli {
        /// `service.json` (default: the platform path).
        #[arg(long, value_name = "FILE")]
        service_config: Option<std::path::PathBuf>,
        /// Seconds a user grant (disconnect, protection off, restore) stays valid.
        #[arg(long, default_value_t = 60)]
        grant_ttl_secs: u64,
        /// Log filter (RUST_LOG syntax).
        #[arg(long, default_value = "info")]
        log: String,
        /// Validate configuration and identity, print the verdict and exit (no sockets).
        #[arg(long)]
        check: bool,
    }
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("RUST_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cli.log)),
        )
        .with_target(false)
        .init();

    use cirquora_system::gateway::{self, Grants};
    use cirquora_system::service::{
        default_service_config_path, own_identity, verify_controller_identity, NetdConfigPin,
        ServiceConfig,
    };
    let path = cli
        .service_config
        .unwrap_or_else(|| std::path::PathBuf::from(default_service_config_path()));
    let svc = ServiceConfig::load(&path).with_context(|| {
        format!(
            "service config {} is missing or not trusted",
            path.display()
        )
    })?;
    let pin_src = NetdConfigPin::new(svc.netd_config_path());
    let netd = pin_src
        .load_config()
        .context("the helper's netd.json is missing or not trusted")?;
    svc.cross_check_netd(&netd)
        .context("service.json and netd.json disagree about the roles")?;
    let own = own_identity()?;
    verify_controller_identity(&own, &svc).context("refusing to run the gateway")?;
    let me = own.uid.unwrap_or_default();
    if cli.check {
        println!(
            "ok: controller uid {me}, engine {:?}, users {:?}, helper pin {:?}",
            svc.engine_uids, svc.user_uids, netd.engine_uids
        );
        return Ok(());
    }
    let pin = netd.identity_pin();

    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async move {
            use std::sync::Arc;
            use tokio_util::sync::CancellationToken;
            let grants = Grants::new(std::time::Duration::from_secs(cli.grant_ttl_secs.clamp(5, 300)));
            // The helper: root-owned socket, pinned server uid 0.
            let helper = Arc::new(cirquora_netd::NetdClient::new(cirquora_netd::transport::Endpoint::system(
                svc.netd_socket(),
            )));
            let server = gateway::build_gateway_server_with(
                Arc::new(gateway::HelperBackend(helper.clone())),
                &svc,
                pin,
                grants.clone(),
                // the user's one-time protection-off token rides along with the grant
                Some(helper as Arc<dyn gateway::OffTokenSink>),
            );
            let gw_path = std::path::PathBuf::from(svc.gateway_socket());
            let gw = cirquora_netd::transport::unix::bind(&cirquora_netd::transport::unix::UnixListenCfg {
                path: gw_path.clone(),
                owner_uid: None,
                dir_owner: me,
            })
            .with_context(|| format!("cannot bind {}", gw_path.display()))?;
            {
                // The engine account reaches it through the supplementary group of the socket directory.
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&gw_path, std::fs::Permissions::from_mode(0o660))?;
            }
            let ctl_path = std::path::PathBuf::from(svc.control_socket());
            let ctl = gateway::unix::bind_in_owned_dir(&ctl_path, me, 0o660)
                .with_context(|| format!("cannot bind {}", ctl_path.display()))?;
            let cancel = CancellationToken::new();
            tokio::spawn(gateway::unix::serve_gateway(server, gw, cancel.clone()));
            tokio::spawn(gateway::unix::serve_control(ctl, svc.user_uids.clone(), grants, cancel.clone()));
            tracing::info!(gateway = %gw_path.display(), control = %ctl_path.display(), uid = me, "cirquora-gateway ready");
            {
                use tokio::signal::unix::{signal, SignalKind};
                let mut term = signal(SignalKind::terminate())?;
                let mut int = signal(SignalKind::interrupt())?;
                tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            }
            // Stopping the gateway never touches the kernel rules: they stay armed.
            cancel.cancel();
            Ok(())
        })
}
