//! Process-level logic of the `cirquora-netd` binary, kept in the library so the console entry, the Windows
//! service entry and the tests share it: configuration loading, the FAIL-CLOSED boot re-arm, version checks
//! and the listeners.
//!
//! # Exit codes (systemd/launchd/SCM treat non-zero as a failed unit)
//! * `0` ok (re-armed, or nothing persisted)
//! * `1` ordinary failure (bad arguments to a subcommand, cannot listen, ...)
//! * `2` usage error
//! * `3` REFUSED: the persisted state is newer than this binary / this binary is older than the state
//!   (downgrade or rollback). The kill switch that is in the kernel stays as it is; in `--reapply-only` mode the
//!   emergency default-deny was installed because the plan could not be trusted.
//! * `4` FAIL-CLOSED: re-arming the persisted plan failed; the minimal emergency default-deny is in place.
//! * `5` re-arming failed AND the emergency default-deny failed: the machine may be OPEN. Shout.

use crate::backend::{platform_backend_with_policy, BackendPolicy, SharedBackend};
use crate::config::NetdConfig;
use crate::engine::{Engine, Reapply};
use crate::error::NetdError;
use crate::mock::MockBackend;
use crate::store::{helper_build, FileStore, StateStore};
use std::path::Path;
use std::sync::Arc;

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAIL: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_REFUSED: i32 = 3;
pub const EXIT_FAIL_CLOSED: i32 = 4;
pub const EXIT_OPEN: i32 = 5;

/// Marker file next to the state: present while the machine runs on the emergency default-deny instead of its
/// persisted plan. Removed by a successful boot re-arm, by `arm_protection`'s persisted plan, and by restore.
pub const EMERGENCY_MARKER: &str = "EMERGENCY-BLOCK.txt";

#[derive(Clone, Debug, Default)]
pub struct HelperOptions {
    pub dry_run: bool,
    pub mock: bool,
    pub reapply_only: bool,
    /// Validate the persisted state (format, epoch, helper version) and exit; no side effects.
    pub check_state: bool,
    /// Explicit operator action: forget the recorded minimum helper build.
    pub accept_downgrade: bool,
}

/// Result of the startup re-arm.
#[derive(Debug, PartialEq, Eq)]
pub enum Boot {
    /// Persisted plan applied (blocking) or nothing persisted.
    Ok { rearmed: bool },
    /// Fail-closed engaged: emergency default-deny installed. `refused` = version/rollback problem.
    FailClosed { cause: String, refused: bool },
    /// Even the emergency default-deny could not be installed.
    Open {
        cause: String,
        emergency_error: String,
    },
}

impl Boot {
    pub fn exit_code(&self) -> i32 {
        match self {
            Boot::Ok { .. } => EXIT_OK,
            Boot::FailClosed { refused: true, .. } => EXIT_REFUSED,
            Boot::FailClosed { .. } => EXIT_FAIL_CLOSED,
            Boot::Open { .. } => EXIT_OPEN,
        }
    }
}

pub fn load_config(path: Option<&Path>) -> Result<NetdConfig, NetdError> {
    match path {
        Some(p) => NetdConfig::load(p),
        None => {
            // No config file at the default place: defaults (root/SYSTEM only). A config that EXISTS but is
            // broken is an error, never silently replaced by defaults.
            let p = Path::new(crate::config::default_config_path());
            if p.exists() {
                NetdConfig::load(p)
            } else {
                Ok(NetdConfig::default())
            }
        }
    }
}

pub fn build_engine(cfg: &NetdConfig, o: &HelperOptions) -> Arc<Engine> {
    let backend: SharedBackend = if o.mock {
        Arc::new(MockBackend::new())
    } else {
        platform_backend_with_policy(
            Some(&cfg.state_dir()),
            BackendPolicy {
                engine_egress: cfg.engine_egress,
                lan_scope: cfg.lan_scope,
            },
        )
    };
    Arc::new(
        Engine::new(backend)
            .dry_run(o.dry_run)
            .with_require_pin(cfg.ip_protection && !o.mock && !o.dry_run)
            .with_store(Arc::new(FileStore::new(cfg.state_dir())))
            .with_identity_pin(cfg.identity_pin()),
    )
}

fn marker_path(cfg: &NetdConfig) -> std::path::PathBuf {
    Path::new(&cfg.state_dir()).join(EMERGENCY_MARKER)
}

fn write_marker(cfg: &NetdConfig, text: &str) {
    let p = marker_path(cfg);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, text);
}

/// FAIL CLOSED: re-arm the persisted plan in posture `Blocking`; if that fails for any reason install
/// the emergency default-deny and report it. Never returns "ok" while the machine is open because of a failure.
pub async fn boot_rearm(engine: &Engine, cfg: &NetdConfig, dry_run: bool) -> Boot {
    match engine.reapply_or_block().await {
        Reapply::Nothing => {
            if !dry_run {
                let _ = std::fs::remove_file(marker_path(cfg));
            }
            Boot::Ok { rearmed: false }
        }
        Reapply::Rearmed(_) => {
            if !dry_run {
                let _ = std::fs::remove_file(marker_path(cfg));
            }
            tracing::info!("persisted protection re-armed (blocking)");
            Boot::Ok { rearmed: true }
        }
        Reapply::EmergencyBlock { cause, installed } => {
            let refused = matches!(cause, NetdError::Version(_) | NetdError::Order(_));
            match installed {
                Ok(_) => {
                    tracing::error!(
                        "FAIL-CLOSED: the persisted protection could not be re-armed ({cause}); the machine is on the \
                         minimal emergency default-deny (loopback + DHCP/ND only). Fix the cause and re-arm, or run \
                         cirquora-restore to get the network back."
                    );
                    if !dry_run {
                        write_marker(
                            cfg,
                            &format!(
                                "The persisted Cirquora protection could not be re-armed:\n  {cause}\n\
                                 The machine is blocked by the minimal emergency default-deny.\n\
                                 Run `cirquora-restore --yes` to remove it, or fix the cause and restart cirquora-netd.\n"
                            ),
                        );
                    }
                    Boot::FailClosed {
                        cause: cause.to_string(),
                        refused,
                    }
                }
                Err(e) => {
                    tracing::error!(
                        "FAIL-OPEN RISK: re-arming failed ({cause}) AND the emergency default-deny failed ({e}). \
                         THE MACHINE MAY BE UNPROTECTED."
                    );
                    Boot::Open {
                        cause: cause.to_string(),
                        emergency_error: e.to_string(),
                    }
                }
            }
        }
    }
}

/// `--check-state`: Ok(summary) when this binary may use the persisted state.
pub fn check_state(cfg: &NetdConfig) -> Result<String, NetdError> {
    let store = FileStore::new(cfg.state_dir());
    store.check_helper_version()?;
    match store.load_persisted()? {
        None => Ok("no persisted plan".into()),
        Some(p) => Ok(format!(
            "persisted plan ok: format {}, epoch {}, written by helper build {} (this build {})",
            p.format,
            p.epoch,
            p.helper_build,
            helper_build()
        )),
    }
}

/// Account-database checks of the pin (Unix): no controller account may belong to a pinned engine group.
fn validate_host_accounts(cfg: &NetdConfig) -> Result<(), NetdError> {
    #[cfg(unix)]
    {
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let group = std::fs::read_to_string("/etc/group").unwrap_or_default();
        cfg.validate_accounts(&passwd, &group)?;
    }
    #[cfg(not(unix))]
    let _ = cfg;
    Ok(())
}

/// Everything before listening. Returns the engine and the boot result. `Err` = refuse to serve (exit code in
/// `.0`).
pub async fn startup(
    cfg: &NetdConfig,
    o: &HelperOptions,
) -> Result<(Arc<Engine>, Boot), (i32, String)> {
    let valid = if o.mock || o.dry_run {
        cfg.validate_relaxed()
    } else {
        cfg.validate().and_then(|_| validate_host_accounts(cfg))
    };
    if let Err(e) = valid {
        return Err((EXIT_FAIL, e.to_string()));
    }
    let store = FileStore::new(cfg.state_dir());
    if o.accept_downgrade && !o.dry_run {
        store
            .accept_downgrade()
            .map_err(|e| (EXIT_FAIL, format!("--accept-downgrade: {e}")))?;
    }
    let engine = build_engine(cfg, o);
    let boot = boot_rearm(&engine, cfg, o.dry_run).await;
    if matches!(boot, Boot::Ok { .. }) && !o.dry_run {
        // Only a helper that could use the state records itself as the minimum build.
        if let Err(e) = store.record_helper_version() {
            tracing::warn!("cannot record the helper version: {e}");
        }
    }
    Ok((engine, boot))
}

/// Serve until `cancel`. Unix: the root-owned socket; Windows: control + data pipes.
pub async fn serve_forever(
    server: Arc<crate::server::NetdServer>,
    cfg: &NetdConfig,
    cancel: tokio_util::sync::CancellationToken,
) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use crate::transport::unix::{bind, serve, UnixListenCfg};
        let l = bind(&UnixListenCfg {
            path: cfg.socket_path().into(),
            owner_uid: cfg.allowed_uids.first().copied(),
            dir_owner: 0,
        })?;
        tracing::info!(socket = %cfg.socket_path(), "cirquora-netd listening");
        serve(server, l, cancel).await;
        Ok(())
    }
    #[cfg(windows)]
    {
        let data_name = server.config().data_pipe_name.clone();
        let ctl_name = cfg.socket_path();
        let data = crate::transport::windows::serve_data(
            server.clone(),
            &data_name,
            cfg.allowed_sids.clone(),
            cancel.clone(),
        );
        let ctl =
            crate::transport::windows::serve(server, &ctl_name, cfg.allowed_sids.clone(), cancel);
        let (a, b) = tokio::join!(ctl, data);
        a.and(b)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (server, cfg, cancel);
        Err(std::io::Error::other("unsupported platform"))
    }
}

pub fn server_config(cfg: &NetdConfig) -> Result<crate::server::ServerConfig, String> {
    let mut sc = crate::server::ServerConfig::new(cfg.peer_policy());
    let audit: Arc<dyn crate::audit::AuditSink> = match &cfg.audit_log {
        Some(p) => Arc::new(
            crate::audit::FileAudit::open(Path::new(p))
                .map_err(|e| format!("cannot open audit log {p}: {e}"))?,
        ),
        None => Arc::new(crate::audit::TracingAudit),
    };
    sc.audit = audit;
    sc.off_confirmation = cfg.require_off_confirmation;
    sc.reject_self_identity = true;
    sc.fast_check_every = match cfg.reconcile_fast_ms {
        Some(0) => None,
        Some(ms) => Some(std::time::Duration::from_millis(ms)),
        None => Some(std::time::Duration::from_millis(1000)),
    };
    sc.restore_on_idle = cfg.restore_on_idle_secs.map(std::time::Duration::from_secs);
    sc.reconcile_every = cfg
        .reconcile_secs
        .filter(|s| *s > 0)
        .map(std::time::Duration::from_secs);
    // A data pipe next to a non-default control pipe keeps its name derivable.
    if let Some(sock) = &cfg.socket {
        if cfg!(windows) {
            sc.data_pipe_name = format!("{sock}-data");
        }
    }
    Ok(sc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Posture;
    #[cfg(unix)]
    use crate::validate::sample_plan;

    fn cfg_for(dir: &Path) -> NetdConfig {
        NetdConfig {
            state_dir: Some(dir.to_str().unwrap().into()),
            ..Default::default()
        }
    }

    fn mock_engine(cfg: &NetdConfig) -> (Arc<Engine>, Arc<MockBackend>) {
        let mock = MockBackend::shared();
        let e = Arc::new(
            Engine::new(mock.clone())
                .with_store(Arc::new(FileStore::new(cfg.state_dir())))
                .with_identity_pin(cfg.identity_pin()),
        );
        (e, mock)
    }

    #[tokio::test]
    async fn nothing_persisted_is_ok() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let (e, mock) = mock_engine(&cfg);
        assert_eq!(
            boot_rearm(&e, &cfg, false).await,
            Boot::Ok { rearmed: false }
        );
        assert_eq!(mock.state().fw, Posture::Disarmed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn good_state_rearms_blocking() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let (e, mock) = mock_engine(&cfg);
        e.arm_protection(&sample_plan().protection_plan(true))
            .await
            .unwrap();
        mock.tamper_flush(); // "reboot": kernel state gone
        assert_eq!(
            boot_rearm(&e, &cfg, false).await,
            Boot::Ok { rearmed: true }
        );
        assert_eq!(mock.state().fw, Posture::Blocking);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn corrupt_state_fails_closed_not_open() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let (e, mock) = mock_engine(&cfg);
        std::fs::write(d.path().join("protection.json"), b"{ garbage").unwrap();
        let b = boot_rearm(&e, &cfg, false).await;
        assert!(
            matches!(b, Boot::FailClosed { refused: false, .. }),
            "{b:?}"
        );
        assert_eq!(b.exit_code(), EXIT_FAIL_CLOSED);
        assert_eq!(
            mock.state().fw,
            Posture::Blocking,
            "emergency default-deny installed"
        );
        assert!(d.path().join(EMERGENCY_MARKER).exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn newer_state_is_refused_and_blocks() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let (e, mock) = mock_engine(&cfg);
        e.arm_protection(&sample_plan().protection_plan(false))
            .await
            .unwrap();
        mock.tamper_flush();
        let p = d.path().join("protection.json");
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        v["format"] = 99.into();
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        let b = boot_rearm(&e, &cfg, false).await;
        assert_eq!(b.exit_code(), EXIT_REFUSED, "{b:?}");
        assert_eq!(mock.state().fw, Posture::Blocking);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plan_with_unpinned_identity_is_not_applied_but_blocks() {
        let d = tempfile::tempdir().unwrap();
        let mut cfg = cfg_for(d.path());
        // persisted by an unpinned helper ...
        let (e0, mock0) = mock_engine(&cfg);
        e0.arm_protection(&sample_plan().protection_plan(false))
            .await
            .unwrap();
        drop((e0, mock0));
        // ... then the install pins another engine uid
        cfg.engine_uids = vec![4711];
        let (e, mock) = mock_engine(&cfg);
        let b = boot_rearm(&e, &cfg, false).await;
        assert!(matches!(b, Boot::FailClosed { .. }), "{b:?}");
        assert_eq!(mock.state().fw, Posture::Blocking);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn emergency_failure_is_reported_as_open() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let (e, mock) = mock_engine(&cfg);
        std::fs::write(d.path().join("protection.json"), b"{ garbage").unwrap();
        mock.inject(crate::mock::Fault::new(
            "arm_protection",
            1,
            crate::mock::FaultWhen::Before,
        ));
        let b = boot_rearm(&e, &cfg, false).await;
        assert_eq!(b.exit_code(), EXIT_OPEN, "{b:?}");
    }

    #[cfg(unix)]
    #[test]
    fn check_state_reports_version_problems() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        assert!(check_state(&cfg).unwrap().contains("no persisted plan"));
        FileStore::new(d.path())
            .save(&sample_plan().protection_plan(false))
            .unwrap();
        assert!(check_state(&cfg).unwrap().contains("epoch 1"));
        std::fs::write(
            d.path().join("helper.version"),
            (helper_build() + 5).to_string(),
        )
        .unwrap();
        assert!(matches!(check_state(&cfg), Err(NetdError::Version(_))));
    }
}
