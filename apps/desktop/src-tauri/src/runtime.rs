//! Start-up: data dir, choosing the Embedded or Remote backend, spawning the daemon, shell prefs.

use crate::backend::{Backend, Embedded, Remote};
use crate::error::AppError;
use crate::secrets::{KeychainResolver, SecretStore};
use cirquora_core::{AppSettings, EngineKind, RunMode};
use cirquora_daemon::{fdlimit, make_engine, Manager, ManagerConfig};
use cirquora_ipc::Endpoint;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Overrides for development and verification (not UI-exposed settings).
pub const ENV_ENGINE: &str = "CIRQUORA_ENGINE"; // arti | ctor | mock (mock needs the `mock-engine` feature)
pub const ENV_SOCKET: &str = "CIRQUORA_SOCKET";
pub const ENV_DAEMON_BIN: &str = "CIRQUORA_DAEMON_BIN";

/// Shell-only preferences (not part of `AppSettings`, which belongs to the core).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellPrefs {
    /// Closing the window hides it to the tray instead of quitting.
    pub close_to_tray: bool,
}

impl ShellPrefs {
    fn path(dir: &Path) -> PathBuf {
        dir.join("shell.json")
    }
    pub fn load(dir: &Path) -> Self {
        std::fs::read(Self::path(dir))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, dir: &Path) -> Result<(), AppError> {
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| AppError::internal(e.to_string()))?;
        write_private_atomic(&Self::path(dir), &bytes)
            .map_err(|e| AppError::new("io", e.to_string()))
    }
}

/// Write `bytes` to `path` atomically with owner-only permissions (0600 on Unix): a fresh temp file
/// in the same directory (exclusive create, never following a pre-planted path), fsync, rename.
pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = path.with_file_name(name);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let res = (|| {
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

pub fn endpoint() -> Endpoint {
    std::env::var_os(ENV_SOCKET)
        .filter(|v| !v.is_empty())
        .map(Endpoint::from_path)
        .unwrap_or_else(Endpoint::default_for_user)
}

fn engine_override() -> Option<EngineKind> {
    match std::env::var(ENV_ENGINE)
        .ok()?
        .to_ascii_lowercase()
        .as_str()
    {
        #[cfg(feature = "mock-engine")]
        "mock" => Some(EngineKind::Mock),
        "arti" => Some(EngineKind::Arti),
        "ctor" | "c_tor" | "c-tor" => Some(EngineKind::CTor),
        other => {
            tracing::warn!(value = other, "ignoring unsupported {ENV_ENGINE} value");
            None
        }
    }
}

pub struct Started {
    pub backend: Arc<dyn Backend>,
    pub settings: AppSettings,
    pub note: Option<String>,
}

fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("cirquora.db")
}

/// Read settings without opening the database for real (the manager does that itself and owns
/// corruption recovery / upgrade reporting).
async fn peek_settings(data_dir: &Path) -> AppSettings {
    cirquora_storage::Storage::peek_settings(&db_path(data_dir))
        .await
        .unwrap_or_default()
}

fn daemon_file_name() -> &'static str {
    if cfg!(windows) {
        "cirquora-daemon.exe"
    } else {
        "cirquora-daemon"
    }
}

/// A daemon candidate is trusted only if it is a regular file (symlinks resolved) that is not
/// writable by group/other and is owned by the current user or root (Unix). On Windows only
/// "is a regular file" can be checked here (ACLs are not inspected).
fn trusted_daemon_file(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let me = crate::single::euid();
        if meta.mode() & 0o022 != 0 || (meta.uid() != me && meta.uid() != 0) {
            return false;
        }
    }
    true
}

/// Where to find `cirquora-daemon`, never through `PATH`. Trusted locations only:
/// 1. `CIRQUORA_DAEMON_BIN`, but only an absolute path to a trusted file (owned by the current
///    user or root, not group/world-writable);
/// 2. next to this executable;
/// 3. macOS bundle: `Contents/Resources/binaries/` (the executable is in `Contents/MacOS/`).
///
/// `None` when nothing trusted exists (the caller then runs the manager in-process).
pub fn daemon_binary() -> Option<PathBuf> {
    resolve_daemon(
        std::env::var_os(ENV_DAEMON_BIN),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
            .as_deref(),
    )
}

fn resolve_daemon(env: Option<std::ffi::OsString>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        if p.is_absolute() && trusted_daemon_file(&p) {
            return Some(p);
        }
        tracing::warn!(
            path = %p.display(),
            "ignoring CIRQUORA_DAEMON_BIN: must be an absolute path to a file owned by the current user and not group/world-writable"
        );
    }
    let name = daemon_file_name();
    let dir = exe_dir?;
    let mut candidates = vec![dir.join(name)];
    if cfg!(target_os = "macos") {
        if let Some(contents) = dir.parent() {
            candidates.push(contents.join("Resources").join("binaries").join(name));
        }
    }
    candidates.into_iter().find(|c| trusted_daemon_file(c))
}

/// Start `cirquora-daemon` detached from this process (it must outlive the GUI).
pub fn spawn_daemon(bin: &Path, socket: Option<&Path>) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new(bin);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(s) = socket {
        cmd.arg("--socket").arg(s);
    }
    if let Some(e) = engine_override() {
        cmd.arg("--engine").arg(match e {
            EngineKind::Mock => "mock",
            EngineKind::Arti => "arti",
            EngineKind::CTor => "ctor",
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0); // own group: survives the GUI and its terminal
    }
    #[cfg(windows)]
    {
        // `DETACHED_PROCESS` and `CREATE_NO_WINDOW` are mutually exclusive (the latter is ignored
        // when combined), so only the latter is used: a hidden console, own process group.
        // Try to leave the parent's job object first so the daemon survives the installer/shell;
        // jobs that forbid breakaway make that spawn fail with access denied -> retry without.
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        let base = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
        cmd.creation_flags(base | CREATE_BREAKAWAY_FROM_JOB);
        match cmd.spawn() {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                cmd.creation_flags(base);
            }
            Err(e) => return Err(e),
        }
    }
    cmd.spawn().map(|_| ())
}

async fn embedded(
    data_dir: &Path,
    settings: &AppSettings,
    secrets: Arc<dyn SecretStore>,
) -> Result<Arc<dyn Backend>, AppError> {
    let mut kind = engine_override().unwrap_or(settings.engine);
    if !cirquora_daemon::engine_compiled_in(kind) {
        tracing::warn!(
            ?kind,
            "configured engine is not part of this build; using arti"
        );
        kind = EngineKind::Arti;
    }
    // Descriptor budget: raise the soft limit, then make sure max_endpoints fits (clear error
    // instead of EMFILE after a few hundred binds).
    let fd_limit = fdlimit::raise_nofile_limit();
    fdlimit::ensure_capacity(fd_limit, settings.limits.max_endpoints)?;
    let engine = make_engine(kind, data_dir)?;
    let mut cfg = ManagerConfig::new(db_path(data_dir), engine);
    cfg.fd_limit = Some(fd_limit);
    cfg.secrets = Arc::new(KeychainResolver(secrets));
    // Self-updating local GeoIP database (the mock engine has no network, so no updates).
    cfg.geoip.updates = kind != EngineKind::Mock;
    let mgr = Manager::open(cfg).await?;
    Ok(Arc::new(Embedded::new(mgr, true)))
}

/// Pick the backend:
/// 1. a daemon is already listening -> Remote;
/// 2. `run_mode == background` -> spawn the daemon, then Remote (falls back to Embedded if the
///    daemon cannot be started, so the app is never blank);
/// 3. otherwise the manager runs in-process.
pub async fn start(data_dir: &Path, secrets: Arc<dyn SecretStore>) -> Result<Started, AppError> {
    let ep = endpoint();
    if let Ok(r) = Remote::connect(ep.clone()).await {
        let b: Arc<dyn Backend> = Arc::new(r);
        let settings = b
            .call(cirquora_ipc::Command::GetSettings)
            .await
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        return Ok(Started {
            backend: b,
            settings,
            note: Some("connected to the running daemon".into()),
        });
    }

    let settings = peek_settings(data_dir).await;
    let mut note = None;
    if settings.run_mode == RunMode::Background {
        let bin = daemon_binary();
        let sock = std::env::var_os(ENV_SOCKET)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let spawned = match &bin {
            Some(b) => spawn_daemon(b, sock.as_deref()).map_err(|e| (b.clone(), e)),
            None => Err((
                PathBuf::from(daemon_file_name()),
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no trusted daemon binary next to the app (PATH is never searched)",
                ),
            )),
        };
        match spawned {
            Ok(()) => {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
                loop {
                    match Remote::connect(ep.clone()).await {
                        Ok(r) => {
                            return Ok(Started {
                                backend: Arc::new(r),
                                settings,
                                note: Some("started the background daemon".into()),
                            })
                        }
                        Err(_) if tokio::time::Instant::now() < deadline => {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                        Err(e) => {
                            note =
                                Some(format!("daemon did not come up ({e}); running in-process"));
                            break;
                        }
                    }
                }
            }
            Err((b, e)) => {
                note = Some(format!(
                    "cannot start {} ({e}); running in-process",
                    b.display()
                ));
            }
        }
    }
    let backend = embedded(data_dir, &settings, secrets).await?;
    Ok(Started {
        backend,
        settings,
        note,
    })
}

/// The installed background service of whole-system mode, when there is one: its root-owned `service.json` is
/// trusted, its socket belongs to the engine account (pinned) and it answers. `None` otherwise (the embedded
/// manager then refuses whole-system mode with `requires_service`). Ignored when `CIRQUORA_SOCKET` redirects the
/// app to a development daemon.
pub async fn connect_service() -> Option<(Remote, crate::backend::GrantRoute)> {
    if std::env::var_os(ENV_SOCKET).is_some_and(|v| !v.is_empty()) {
        return None;
    }
    let path = std::env::var_os("CIRQUORA_SERVICE_CONFIG")
        .filter(|v| !v.is_empty() && cfg!(debug_assertions))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(cirquora_system::service::default_service_config_path()));
    let cfg = cirquora_system::service::ServiceConfig::load(&path).ok()?;
    let ep = Endpoint::from_path(cfg.ipc_socket());
    let policy = cirquora_ipc::ServicePolicy {
        server_uids: cfg.engine_uids.clone(),
        client_uids: vec![],
    };
    let remote = Remote::connect_service(ep, policy).await.ok()?;
    Some((
        remote,
        crate::backend::GrantRoute {
            control_socket: PathBuf::from(cfg.control_socket()),
            controller_uids: cfg.controller_uids.clone(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_roundtrip_and_default() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(ShellPrefs::load(d.path()), ShellPrefs::default());
        let p = ShellPrefs {
            close_to_tray: true,
        };
        p.save(d.path()).unwrap();
        assert_eq!(ShellPrefs::load(d.path()), p);
        std::fs::write(d.path().join("shell.json"), b"not json").unwrap();
        assert_eq!(ShellPrefs::load(d.path()), ShellPrefs::default());
    }

    #[test]
    fn prefs_file_is_private_and_atomic() {
        let d = tempfile::tempdir().unwrap();
        ShellPrefs {
            close_to_tray: true,
        }
        .save(d.path())
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(d.path().join("shell.json")).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o600);
        }
        let leftovers = std::fs::read_dir(d.path()).unwrap().count();
        assert_eq!(leftovers, 1, "temp file must be renamed away");
    }

    #[cfg(unix)]
    mod daemon_resolution {
        use super::super::*;
        use std::os::unix::fs::PermissionsExt;

        fn make(dir: &Path, name: &str, mode: u32) -> PathBuf {
            let p = dir.join(name);
            std::fs::write(&p, b"#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            p
        }

        #[test]
        fn never_uses_path_and_rejects_relative_env() {
            let d = tempfile::tempdir().unwrap();
            // Nothing next to the exe: None (PATH is never consulted).
            assert_eq!(resolve_daemon(None, Some(d.path())), None);
            assert_eq!(
                resolve_daemon(Some("cirquora-daemon".into()), Some(d.path())),
                None
            );
        }

        #[test]
        fn env_must_be_absolute_owned_and_not_world_writable() {
            let d = tempfile::tempdir().unwrap();
            let good = make(d.path(), "ok", 0o755);
            assert_eq!(resolve_daemon(Some(good.clone().into()), None), Some(good));
            let bad = make(d.path(), "ww", 0o777);
            assert_eq!(resolve_daemon(Some(bad.into()), None), None);
            let gw = make(d.path(), "gw", 0o775);
            assert_eq!(resolve_daemon(Some(gw.into()), None), None);
            assert_eq!(
                resolve_daemon(Some(d.path().join("missing").into()), None),
                None
            );
            assert_eq!(resolve_daemon(Some(d.path().into()), None), None); // directory
        }

        #[test]
        fn next_to_exe_and_bundle_resources() {
            let d = tempfile::tempdir().unwrap();
            let macos = d.path().join("Contents/MacOS");
            std::fs::create_dir_all(&macos).unwrap();
            let p = make(&macos, "cirquora-daemon", 0o755);
            assert_eq!(resolve_daemon(None, Some(&macos)), Some(p.clone()));
            // A world-writable sibling is refused.
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o757)).unwrap();
            assert_eq!(resolve_daemon(None, Some(&macos)), None);
            #[cfg(target_os = "macos")]
            {
                let res = d.path().join("Contents/Resources/binaries");
                std::fs::create_dir_all(&res).unwrap();
                let q = make(&res, "cirquora-daemon", 0o755);
                assert_eq!(resolve_daemon(None, Some(&macos)), Some(q));
            }
        }
    }
}
