//! Signed auto-update (see `docs/updater.md`).
//!
//! The webview gets NO updater permission: it can only call the app commands
//! `check_for_update` / `install_update` / `get_update_prefs` / `set_update_prefs`; the Rust side
//! drives `tauri-plugin-updater`. Safety properties:
//!
//! * artifacts are minisign-verified against the public key in `tauri.conf.json`
//!   (`plugins.updater.pubkey`); `requireSignedVersion` additionally binds the signature to the
//!   version announced by the (unsigned) manifest, so an old signed build cannot be replayed as a
//!   "new" version;
//! * only strictly newer versions are offered (downgrades rejected), and the stable channel never
//!   offers pre-releases;
//! * installing needs an explicit `install_update(version)` call naming the version the user was
//!   shown; nothing is ever installed automatically;
//! * the database is backed up right before the installer runs; the storage crate also snapshots
//!   it on schema upgrades and refuses to open a newer schema.

use crate::error::AppError;
use crate::AppState;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::{Update, UpdaterExt};

pub const EV_UPDATE: &str = "cirquora://update";
/// Overrides the manifest URL from `tauri.conf.json` (https only).
pub const ENV_ENDPOINT: &str = "CIRQUORA_UPDATE_ENDPOINT";
/// The value shipped in `tauri.conf.json` until a real key is generated.
const PUBKEY_PLACEHOLDER_PREFIX: &str = "REPLACE_WITH_";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(45);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const BACKUP_PREFIX: &str = "cirquora.db.pre-update-";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}

/// User-visible updater settings (`update.json` in the data dir; separate from `shell.json` so
/// older UIs saving `ShellPrefs` cannot reset them).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePrefs {
    /// Check on start and every 24 h. Default on. Never installs by itself.
    pub auto_check: bool,
    pub channel: Channel,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            auto_check: true,
            channel: Channel::Stable,
        }
    }
}

impl UpdatePrefs {
    fn path(dir: &Path) -> PathBuf {
        dir.join("update.json")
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
        crate::runtime::write_private_atomic(&Self::path(dir), &bytes)
            .map_err(|e| AppError::new("io", e.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    /// RFC 3339.
    pub date: Option<String>,
}

/// Held between `check_for_update` and `install_update`.
#[derive(Default)]
pub struct UpdateState {
    pending: Mutex<Option<Update>>,
    installing: std::sync::atomic::AtomicBool,
}

// ------------------------------------------------------------------------- pure helpers

/// Offer `remote` only if it is strictly newer than `current` and, on the stable channel, not a
/// pre-release.
pub fn acceptable(current: &Version, remote: &Version, channel: Channel) -> bool {
    remote > current && (channel == Channel::Beta || remote.pre.is_empty())
}

/// Manifest URL for a channel. `{{channel}}` in the base is substituted; otherwise the beta channel
/// uses `latest-beta.json` next to `latest.json`. https only.
pub fn endpoint_for(base: &str, channel: Channel) -> Result<Url, AppError> {
    let name = match channel {
        Channel::Stable => "stable",
        Channel::Beta => "beta",
    };
    let mut s = base.trim().replace("{{channel}}", name);
    if channel == Channel::Beta && !base.contains("{{channel}}") && s.ends_with("/latest.json") {
        s.truncate(s.len() - "latest.json".len());
        s.push_str("latest-beta.json");
    }
    let u = Url::parse(&s).map_err(|_| AppError::invalid("invalid update URL"))?;
    if u.scheme() != "https" || u.host_str().is_none() || !u.username().is_empty() {
        return Err(AppError::invalid("the update URL must be https"));
    }
    Ok(u)
}

/// Copy the database (and a leftover WAL, which SQLite replays on open) to
/// `cirquora.db.pre-update-<version>`, keeping only the newest such backup. `Ok(None)` when there is
/// no database yet.
pub fn backup_db(data_dir: &Path, version: &str) -> std::io::Result<Option<PathBuf>> {
    let db = data_dir.join("cirquora.db");
    if !db.is_file() {
        return Ok(None);
    }
    let safe: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dest = data_dir.join(format!("{BACKUP_PREFIX}{safe}"));
    // Drop older pre-update backups (and stale WAL copies) first.
    for e in std::fs::read_dir(data_dir)?.flatten() {
        if e.file_name().to_string_lossy().starts_with(BACKUP_PREFIX) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    std::fs::copy(&db, &dest)?;
    let wal = data_dir.join("cirquora.db-wal");
    if wal.is_file() {
        std::fs::copy(&wal, data_dir.join(format!("{BACKUP_PREFIX}{safe}-wal")))?;
    }
    Ok(Some(dest))
}

// ------------------------------------------------------------------------------ plumbing

fn configured_pubkey(app: &AppHandle) -> Option<String> {
    let v = app.config().plugins.0.get("updater")?;
    let k = v.get("pubkey")?.as_str()?.trim();
    (!k.is_empty() && !k.starts_with(PUBKEY_PLACEHOLDER_PREFIX)).then(|| k.to_owned())
}

fn configured_endpoint(app: &AppHandle) -> Option<String> {
    if let Some(e) = std::env::var(ENV_ENDPOINT)
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        return Some(e);
    }
    let v = app.config().plugins.0.get("updater")?;
    v.get("endpoints")?.get(0)?.as_str().map(str::to_owned)
}

/// True when a real signing key is configured (otherwise the updater is inert: no network).
pub fn available(app: &AppHandle) -> bool {
    configured_pubkey(app).is_some()
}

fn emit(app: &AppHandle, payload: serde_json::Value) {
    let _ = app.emit(EV_UPDATE, payload);
}

fn err(e: impl std::fmt::Display) -> AppError {
    AppError::new("update_failed", e.to_string())
}

fn channel(app: &AppHandle) -> Channel {
    let st = app.state::<AppState>();
    let c = st
        .update_prefs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .channel;
    c
}

/// Query the manifest. `Ok(None)` = up to date.
pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, AppError> {
    if !available(app) {
        return Err(AppError::new(
            "update_unavailable",
            "this build has no update signing key configured",
        ));
    }
    let ch = channel(app);
    let base = configured_endpoint(app)
        .ok_or_else(|| AppError::new("update_unavailable", "no update endpoint configured"))?;
    let url = endpoint_for(&base, ch)?;
    emit(app, serde_json::json!({ "state": "checking" }));
    let updater = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(err)?
        .timeout(Duration::from_secs(30))
        .version_comparator(move |current, remote| acceptable(&current, &remote.version, ch))
        .build()
        .map_err(err)?;
    let found = match updater.check().await {
        Ok(f) => f,
        Err(e) => {
            emit(
                app,
                serde_json::json!({ "state": "error", "message": e.to_string() }),
            );
            return Err(err(e));
        }
    };
    let state = app.state::<UpdateState>();
    match found {
        Some(u) => {
            let info = UpdateInfo {
                version: u.version.clone(),
                current_version: u.current_version.clone(),
                notes: u.body.clone(),
                date: u.date.map(|d| d.to_string()),
            };
            *state.pending.lock().unwrap_or_else(|p| p.into_inner()) = Some(u);
            emit(
                app,
                serde_json::json!({ "state": "available", "info": info }),
            );
            Ok(Some(info))
        }
        None => {
            *state.pending.lock().unwrap_or_else(|p| p.into_inner()) = None;
            emit(app, serde_json::json!({ "state": "none" }));
            Ok(None)
        }
    }
}

/// Download (verified), stop the backend, back up the database, run the installer, restart.
/// `version` must equal the pending update's version: the user confirmed exactly that one.
pub async fn install(app: &AppHandle, version: String) -> Result<(), AppError> {
    let state = app.state::<UpdateState>();
    if state
        .installing
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        return Err(AppError::invalid("an update is already being installed"));
    }
    let r = install_inner(app, &version).await;
    if r.is_err() {
        state
            .installing
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
    r
}

async fn install_inner(app: &AppHandle, version: &str) -> Result<(), AppError> {
    let state = app.state::<UpdateState>();
    let update = {
        let g = state.pending.lock().unwrap_or_else(|p| p.into_inner());
        match g.as_ref() {
            Some(u) if u.version == version => u.clone(),
            _ => {
                return Err(AppError::invalid(
                    "no such pending update; check for updates again",
                ))
            }
        }
    };
    let progress = app.clone();
    let mut got: u64 = 0;
    let bytes = update
        .download(
            move |chunk, total| {
                got += chunk as u64;
                emit(
                    &progress,
                    serde_json::json!({ "state": "downloading", "received": got, "total": total }),
                );
            },
            || {},
        )
        .await
        .map_err(|e| {
            emit(
                app,
                serde_json::json!({ "state": "error", "message": e.to_string() }),
            );
            err(e)
        })?;
    // `download` verified the minisign signature; `install` verifies again.
    emit(app, serde_json::json!({ "state": "installing" }));

    let st = app.state::<AppState>();
    st.quitting.store(true, std::sync::atomic::Ordering::SeqCst);
    if st.api.backend().kind() == crate::backend::BackendKind::Remote {
        // The daemon binary is about to be replaced.
        let _ = st.api.stop_background_service().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    st.api.backend().shutdown(crate::SHUTDOWN_DEADLINE).await;
    match backup_db(&st.data_dir, version) {
        Ok(Some(p)) => tracing::info!(path = %p.display(), "database backed up before update"),
        Ok(None) => {}
        Err(e) => {
            // Never install without a safety copy.
            tracing::error!(error = %e, "pre-update database backup failed; aborting update");
            emit(
                app,
                serde_json::json!({ "state": "error", "message": "backup failed" }),
            );
            app.restart();
        }
    }
    if let Err(e) = update.install(&bytes) {
        tracing::error!(error = %e, "update install failed; restarting the current version");
        emit(
            app,
            serde_json::json!({ "state": "error", "message": e.to_string() }),
        );
        app.restart();
    }
    // Windows: the installer has taken over and the process exits inside `install`.
    app.restart()
}

/// Background loop: first check shortly after start, then every 24 h while enabled.
pub async fn schedule(app: AppHandle) {
    tokio::time::sleep(FIRST_CHECK_DELAY).await;
    let mut notified: Option<String> = None;
    loop {
        let on = app
            .state::<AppState>()
            .update_prefs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .auto_check;
        if on && available(&app) {
            match check(&app).await {
                Ok(Some(info)) if notified.as_deref() != Some(&info.version) => {
                    notified = Some(info.version.clone());
                    if app
                        .state::<AppState>()
                        .flags
                        .notifications
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        let _ = app
                            .notification()
                            .builder()
                            .title("Cirquora update available")
                            .body(format!("Version {} is ready to install.", info.version))
                            .show();
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(error = %e, "scheduled update check failed"),
            }
        }
        tokio::time::sleep(CHECK_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn downgrade_and_same_version_rejected() {
        let cur = v("1.2.0");
        assert!(!acceptable(&cur, &v("1.1.9"), Channel::Stable));
        assert!(!acceptable(&cur, &v("1.2.0"), Channel::Stable));
        assert!(!acceptable(&cur, &v("1.0.0"), Channel::Beta));
        assert!(acceptable(&cur, &v("1.2.1"), Channel::Stable));
        assert!(acceptable(&cur, &v("2.0.0"), Channel::Beta));
    }

    #[test]
    fn stable_never_offers_prereleases() {
        let cur = v("1.0.0");
        assert!(!acceptable(&cur, &v("1.1.0-beta.1"), Channel::Stable));
        assert!(acceptable(&cur, &v("1.1.0-beta.1"), Channel::Beta));
        // A pre-release of the current version is older than the release.
        assert!(!acceptable(&v("1.0.0"), &v("1.0.0-rc.1"), Channel::Beta));
        assert!(acceptable(
            &v("1.0.0-beta.1"),
            &v("1.0.0-beta.2"),
            Channel::Beta
        ));
    }

    #[test]
    fn endpoints_are_https_only_and_channelled() {
        let base = "https://github.com/tnAnGel/Cirquora/releases/latest/download/latest.json";
        assert_eq!(endpoint_for(base, Channel::Stable).unwrap().as_str(), base);
        assert_eq!(
            endpoint_for(base, Channel::Beta).unwrap().as_str(),
            "https://github.com/tnAnGel/Cirquora/releases/latest/download/latest-beta.json"
        );
        assert_eq!(
            endpoint_for("https://u.example/{{channel}}/latest.json", Channel::Beta)
                .unwrap()
                .as_str(),
            "https://u.example/beta/latest.json"
        );
        for bad in [
            "http://u.example/latest.json",
            "file:///etc/passwd",
            "ftp://u.example/x",
            "https://user:pw@u.example/latest.json",
            "not a url",
            "",
        ] {
            assert!(endpoint_for(bad, Channel::Stable).is_err(), "{bad}");
        }
    }

    #[test]
    fn prefs_default_on_stable_and_survive_garbage() {
        let d = tempfile::tempdir().unwrap();
        let def = UpdatePrefs::load(d.path());
        assert!(def.auto_check);
        assert_eq!(def.channel, Channel::Stable);
        let p = UpdatePrefs {
            auto_check: false,
            channel: Channel::Beta,
        };
        p.save(d.path()).unwrap();
        assert_eq!(UpdatePrefs::load(d.path()), p);
        std::fs::write(d.path().join("update.json"), b"{broken").unwrap();
        assert_eq!(UpdatePrefs::load(d.path()), UpdatePrefs::default());
        // Unknown channel value does not enable anything surprising.
        std::fs::write(d.path().join("update.json"), br#"{"channel":"nightly"}"#).unwrap();
        assert_eq!(UpdatePrefs::load(d.path()), UpdatePrefs::default());
    }

    #[test]
    fn backup_copies_db_wal_and_keeps_only_the_newest() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(backup_db(d.path(), "1.1.0").unwrap(), None);
        std::fs::write(d.path().join("cirquora.db"), b"DB1").unwrap();
        std::fs::write(d.path().join("cirquora.db-wal"), b"WAL1").unwrap();
        let b1 = backup_db(d.path(), "1.1.0").unwrap().unwrap();
        assert_eq!(std::fs::read(&b1).unwrap(), b"DB1");
        assert_eq!(
            std::fs::read(d.path().join("cirquora.db.pre-update-1.1.0-wal")).unwrap(),
            b"WAL1"
        );
        std::fs::write(d.path().join("cirquora.db"), b"DB2").unwrap();
        std::fs::remove_file(d.path().join("cirquora.db-wal")).unwrap();
        let b2 = backup_db(d.path(), "../../evil/1.2.0").unwrap().unwrap();
        assert!(b2.starts_with(d.path()), "version is sanitised: {b2:?}");
        assert_eq!(std::fs::read(&b2).unwrap(), b"DB2");
        assert!(!b1.exists(), "older backup removed");
        assert!(!d.path().join("cirquora.db.pre-update-1.1.0-wal").exists());
        // The live database is never touched.
        assert_eq!(std::fs::read(d.path().join("cirquora.db")).unwrap(), b"DB2");
    }
}
