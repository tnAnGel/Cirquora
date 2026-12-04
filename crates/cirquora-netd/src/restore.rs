//! Daemonless emergency restore: used by the `cirquora-restore` binary, `cirquora system restore`
//! and the helper itself. Talks to the platform backend directly: no daemon, no helper, no state needed.

use crate::backend::{backend_for_state, platform_backend_with_state, Platform, SharedBackend};
use crate::engine::Engine;
use crate::error::Result;
use crate::proto::RestoreReport;
use crate::store::FileStore;
use std::sync::Arc;

pub struct RestoreOptions {
    pub dry_run: bool,
    /// Directory of the persisted protection plan to forget (so the helper does not re-arm at boot).
    pub state_dir: Option<String>,
    /// Dry-run only: show what another platform's backend would run.
    pub platform: Option<Platform>,
}

/// The state directory restore must use: `--state-dir` (only when it is one of the known locations, see
/// [`checked_state_dir`]), else `state_dir` of the installed `netd.json`, else the platform default. (Before this,
/// an omitted `--state-dir` left the persisted plan in place, so the helper re-armed the kill switch at the
/// next boot after the user had restored their network.)
///
/// UNCHECKED resolution (an explicit directory is returned as given): used for dry runs and by library callers
/// that own the directory (tests). The `cirquora-restore` binary goes through [`run_restore`], which applies
/// [`checked_state_dir`] first.
pub fn effective_state_dir(explicit: Option<&str>) -> String {
    if let Some(d) = explicit {
        return d.to_string();
    }
    let allowed = RestoreEnv::real().allowed;
    allowed
        .last()
        .cloned()
        .unwrap_or_else(|| crate::config::default_state_dir().to_string())
}

/// Ambient facts of the restore process (injected by tests).
#[derive(Clone, Debug)]
pub struct RestoreEnv {
    /// Locations a state directory may have: the platform default and the `state_dir` of a trustworthy
    /// (root-owned, not group/other-writable) `netd.json`.
    pub allowed: Vec<String>,
    /// Started through `pkexec` / `sudo` (an unprivileged user chose the arguments): `--state-dir` is not accepted.
    pub via_elevation: bool,
    /// The uid whose ownership of the state directory is required (root, or the running uid when not root).
    pub required_owner: Option<u32>,
}

impl RestoreEnv {
    pub fn real() -> Self {
        let mut allowed = vec![crate::config::default_state_dir().to_string()];
        if let Some(c) = trusted_config() {
            allowed.push(c.state_dir());
        }
        #[cfg(unix)]
        let required_owner = Some(rustix::process::geteuid().as_raw());
        #[cfg(not(unix))]
        let required_owner = None;
        Self {
            allowed,
            via_elevation: std::env::var_os("PKEXEC_UID").is_some()
                || std::env::var_os("SUDO_UID").is_some(),
            required_owner,
        }
    }
}

/// The installed config, but only when a root-owned, not group/other-writable file backs it (an
/// unprivileged user must not be able to choose directories for a root tool through `netd.json`).
fn trusted_config() -> Option<crate::config::NetdConfig> {
    let p = std::path::Path::new(crate::config::default_config_path());
    if !p.exists() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::symlink_metadata(p).ok()?;
        let me = rustix::process::geteuid().as_raw();
        if !m.is_file() || m.uid() != me || m.mode() & 0o022 != 0 {
            tracing::warn!(
                "{} is not a root-owned plain file: ignored by restore",
                p.display()
            );
            return None;
        }
    }
    crate::config::NetdConfig::load(p).ok()
}

/// validate a state directory before a root process reads markers from it and acts on them
/// (`ip link del <name>`, `ln -s <target> /etc/resolv.conf`, `cp <file> /etc/resolv.conf`, `rm`).
/// * an explicit directory is accepted only when it IS one of `env.allowed` (compared after canonicalisation)
///   and never when the tool was started through pkexec/sudo (then the arguments are the unprivileged caller's);
/// * the directory (if it exists) must be a real directory (not a symlink), owned by `required_owner`, not
///   writable by group/other.
///
/// Returns the directory and whether it exists.
pub fn checked_state_dir(explicit: Option<&str>, env: &RestoreEnv) -> Result<(String, bool)> {
    use crate::error::NetdError;
    let default = env
        .allowed
        .last()
        .cloned()
        .unwrap_or_else(|| crate::config::default_state_dir().to_string());
    let dir = match explicit {
        None => default,
        Some(d) => {
            if env.via_elevation {
                return Err(NetdError::Permission(
                    "--state-dir is not accepted when cirquora-restore runs through pkexec/sudo: the installed \
                     state directory is used"
                        .into(),
                ));
            }
            let canon = |p: &str| {
                std::fs::canonicalize(p)
                    .map(|c| c.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| p.trim_end_matches('/').to_string())
            };
            let want = canon(d);
            if !env.allowed.iter().any(|a| canon(a) == want) {
                return Err(NetdError::Permission(format!(
                    "--state-dir {d} is not a known state directory (allowed: {}); refusing to act on markers in it",
                    env.allowed.join(", ")
                )));
            }
            d.to_string()
        }
    };
    let p = std::path::Path::new(&dir);
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((dir, false)),
        Err(e) => return Err(e.into()),
        Ok(m) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if !m.is_dir() {
                    return Err(NetdError::Permission(format!(
                        "state dir {dir} is not a plain directory (symlink or file)"
                    )));
                }
                if let Some(o) = env.required_owner {
                    if m.uid() != o {
                        return Err(NetdError::Permission(format!(
                            "state dir {dir} is owned by uid {}, expected {o}: refusing to read markers from it",
                            m.uid()
                        )));
                    }
                }
                if m.mode() & 0o022 != 0 {
                    return Err(NetdError::Permission(format!(
                        "state dir {dir} is writable by group/other (mode {:o}): refusing to read markers from it",
                        m.mode() & 0o7777
                    )));
                }
            }
            #[cfg(not(unix))]
            let _ = m;
        }
    }
    Ok((dir, true))
}

pub async fn run_restore_with(
    backend: SharedBackend,
    opts: &RestoreOptions,
) -> Result<RestoreReport> {
    let dir = effective_state_dir(opts.state_dir.as_deref());
    restore_in_dir(backend, opts, &dir).await
}

async fn restore_in_dir(
    backend: SharedBackend,
    opts: &RestoreOptions,
    dir: &str,
) -> Result<RestoreReport> {
    let mut e = Engine::new(backend).dry_run(opts.dry_run);
    e = e.with_store(Arc::new(FileStore::new(dir)));
    let r = e.restore().await;
    if !opts.dry_run {
        // The "running on the emergency default-deny" marker is moot once the user restored.
        let _ =
            std::fs::remove_file(std::path::Path::new(dir).join(crate::helper::EMERGENCY_MARKER));
    }
    r
}

pub async fn run_restore(opts: &RestoreOptions) -> Result<RestoreReport> {
    run_restore_in(opts, &RestoreEnv::real()).await
}

/// [`run_restore`] with injected ambient facts. A dry run only renders text, so it does not need a trusted dir.
///
/// * an explicit `--state-dir` that is not a known location (or any explicit one under pkexec/sudo) is a hard
///   error and NOTHING runs;
/// * the INSTALLED state directory failing the trust checks (not root-owned, group/other-writable, a symlink) does
///   not block the emergency exit: restore runs STATELESS (no marker is read, no file in the directory is
///   touched), removes everything findable by name (nft table, policy rules, interfaces recorded in the kernel
///   table, WFP/pf objects), and reports the problem as an error so the exit status is non-zero.
pub async fn run_restore_in(opts: &RestoreOptions, env: &RestoreEnv) -> Result<RestoreReport> {
    let mut untrusted: Option<String> = None;
    let dir = if opts.dry_run {
        effective_state_dir(opts.state_dir.as_deref())
    } else {
        match checked_state_dir(opts.state_dir.as_deref(), env) {
            Ok((d, _)) => d,
            Err(e) if opts.state_dir.is_none() => {
                untrusted = Some(format!(
                    "state directory not trusted ({e}); restored statelessly: markers were NOT read, the persisted \
                     plan was NOT forgotten (fix the directory, then run cirquora-restore again)"
                ));
                STATELESS_DIR.to_string()
            }
            Err(e) => return Err(e),
        }
    };
    let backend = match opts.platform {
        Some(p) => backend_for_state(p, Some(&dir)),
        None => platform_backend_with_state(Some(&dir)),
    };
    let mut r = restore_in_dir(backend, opts, &dir).await?;
    if let Some(u) = untrusted {
        r.errors.push(u);
        r.already_clean = false;
    }
    Ok(r)
}

/// A directory that does not exist: the backends find no markers in it and `rm -f` of its files is a no-op.
const STATELESS_DIR: &str = "/nonexistent/cirquora-untrusted-state";

/// Human-readable summary printed by the binary.
pub fn render_report(r: &RestoreReport) -> String {
    let mut s = String::new();
    if r.dry_run {
        s.push_str("DRY RUN: nothing was changed. Commands that would run:\n");
        for c in &r.commands {
            s.push_str(c);
            s.push('\n');
        }
        return s;
    }
    if r.already_clean {
        s.push_str("Nothing to remove: the network is already clean.\n");
    } else {
        s.push_str("Removed:\n");
        for x in &r.removed {
            s.push_str(&format!("  - {x}\n"));
        }
    }
    for e in &r.errors {
        s.push_str(&format!("ERROR: {e}\n"));
    }
    s
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn me() -> u32 {
        rustix::process::geteuid().as_raw()
    }
    fn env(allowed: &[&std::path::Path]) -> RestoreEnv {
        RestoreEnv {
            allowed: allowed
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            via_elevation: false,
            required_owner: Some(me()),
        }
    }
    fn dir(mode: u32) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        d
    }

    #[test]
    fn explicit_dir_must_be_a_known_location() {
        let ok = dir(0o700);
        let evil = dir(0o700);
        let e = env(&[ok.path()]);
        let (d, exists) = checked_state_dir(ok.path().to_str(), &e).unwrap();
        assert!(exists && std::path::Path::new(&d) == ok.path());
        let r = checked_state_dir(evil.path().to_str(), &e);
        assert!(matches!(r, Err(crate::NetdError::Permission(_))), "{r:?}");
        // omitted: the configured/default location
        assert_eq!(
            std::path::Path::new(&checked_state_dir(None, &e).unwrap().0),
            ok.path()
        );
    }

    #[test]
    fn via_pkexec_or_sudo_no_argument_is_accepted() {
        let ok = dir(0o700);
        let mut e = env(&[ok.path()]);
        e.via_elevation = true;
        assert!(checked_state_dir(ok.path().to_str(), &e).is_err());
        // without the argument it works as usual
        assert!(checked_state_dir(None, &e).is_ok());
    }

    #[test]
    fn writable_or_foreign_or_symlinked_dirs_are_refused() {
        let w = dir(0o777);
        let e = env(&[w.path()]);
        let r = checked_state_dir(None, &e);
        assert!(matches!(r, Err(crate::NetdError::Permission(_))), "{r:?}");
        // owner mismatch (pretend root is required)
        let ok = dir(0o700);
        let mut e = env(&[ok.path()]);
        e.required_owner = Some(me() + 1);
        assert!(checked_state_dir(None, &e).is_err());
        // a symlink to a good directory is not a good directory
        let target = dir(0o700);
        let hold = dir(0o700);
        let link = hold.path().join("state");
        symlink(target.path(), &link).unwrap();
        let e = env(&[&link]);
        assert!(checked_state_dir(None, &e).is_err());
    }

    #[test]
    fn missing_dir_is_fine_stateless_restore() {
        let hold = dir(0o700);
        let p = hold.path().join("nope");
        let (d, exists) = checked_state_dir(None, &env(&[&p])).unwrap();
        assert!(!exists && std::path::Path::new(&d) == p);
    }

    /// SAFETY of this test: the only path exercised is the explicit-directory refusal, which returns before any
    /// backend exists (a stateless fallback would run the platform backend for real).
    #[tokio::test]
    async fn restore_with_an_unknown_explicit_dir_fails_before_any_backend_runs() {
        let ok = dir(0o700);
        let evil = dir(0o700);
        std::fs::write(evil.path().join("tun.name"), "victim0").unwrap();
        let opts = RestoreOptions {
            dry_run: false,
            state_dir: Some(evil.path().to_string_lossy().into_owned()),
            platform: None,
        };
        let r = run_restore_in(&opts, &env(&[ok.path()])).await;
        assert!(matches!(r, Err(crate::NetdError::Permission(_))), "{r:?}");
    }
}
