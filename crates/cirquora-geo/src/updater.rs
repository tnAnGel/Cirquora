//! One update pass: conditional GET, bounded download, validation, atomic replace.

use crate::db::{current_path, load_edition, prev_path, validate, Edition, GeoDb};
use crate::error::{GeoError, Result};
use crate::http::{fetch_to_file, Dial, FetchLimits, Fetched, Url};
use crate::lock::{UpdateLock, LOCK_NAME};
use crate::meta::{EditionMeta, Meta};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a superseded database file is kept (see `prune_old_previous`).
const PREV_MAX_AGE_SECS: i64 = 7 * 86_400;

/// Where the databases come from (the P3TERX mirror of MaxMind GeoLite2).
pub const DEFAULT_BASE_URL: &str = "https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download";

/// Verified 2026-12-03: the same repository and branch through jsDelivr serves byte-identical
/// Country and ASN files (City answers 403: jsDelivr refuses files over 50 MB).
pub const JSDELIVR_BASE_URL: &str = "https://cdn.jsdelivr.net/gh/P3TERX/GeoLite.mmdb@download";

/// A fallback location for (some of) the databases.
#[derive(Clone, Debug)]
pub struct Source {
    pub base_url: String,
    /// Editions this source is known to serve (empty = all).
    pub editions: Vec<Edition>,
}

#[derive(Clone, Debug)]
pub struct UpdaterConfig {
    /// `<base_url>/<file name>`; the primary source.
    pub base_url: String,
    /// Tried in order, per edition, when the primary fails.
    pub mirrors: Vec<Source>,
    /// File-name overrides (default: [`Edition::file_name`]); lets the file set follow upstream
    /// renames without a release.
    pub files: BTreeMap<Edition, String>,
    pub idle_timeout: Duration,
    pub total_timeout: Duration,
    /// Test hook: lower the per-edition size cap.
    pub max_bytes_override: Option<u64>,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            mirrors: vec![Source {
                base_url: JSDELIVR_BASE_URL.to_string(),
                editions: vec![Edition::Country, Edition::Asn],
            }],
            files: BTreeMap::new(),
            idle_timeout: Duration::from_secs(60),
            // 50 MB through Tor at a pessimistic ~100 KB/s.
            total_timeout: Duration::from_secs(20 * 60),
            max_bytes_override: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct CheckReport {
    /// Editions that were replaced by a newer database: `(edition, build_epoch)`.
    pub updated: Vec<(Edition, u64)>,
    pub unchanged: Vec<Edition>,
    pub errors: Vec<(Edition, GeoError)>,
}

impl CheckReport {
    /// The server answered at least once (even if only "not modified").
    pub fn contacted(&self) -> bool {
        !self.updated.is_empty() || !self.unchanged.is_empty()
    }
}

impl UpdaterConfig {
    fn file_for(&self, e: Edition) -> &str {
        self.files
            .get(&e)
            .map(String::as_str)
            .unwrap_or_else(|| e.file_name())
    }
    /// `(base_url, is_primary)` in trial order for `e`.
    fn sources_for(&self, e: Edition) -> Vec<(&str, bool)> {
        let mut v = vec![(self.base_url.as_str(), true)];
        for m in &self.mirrors {
            if m.editions.is_empty() || m.editions.contains(&e) {
                v.push((m.base_url.as_str(), false));
            }
        }
        v
    }
}

pub struct Updater {
    dir: PathBuf,
    db: GeoDb,
    cfg: UpdaterConfig,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Updater {
    pub fn new(dir: impl Into<PathBuf>, db: GeoDb, cfg: UpdaterConfig) -> Self {
        Self {
            dir: dir.into(),
            db,
            cfg,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Remove leftovers of interrupted downloads. Called before every pass; a `.part` file is never
    /// promoted, so a crash at any point leaves the installed databases untouched.
    /// Skipped while another instance holds the update lock (it may be mid-download).
    pub fn cleanup_partials(&self) {
        if let Ok(_g) = UpdateLock::try_acquire(&self.dir, self.lock_stale()) {
            remove_partials(&self.dir);
        }
    }

    /// The GeoLite EULA asks users to destroy superseded versions within 30 days of a newer
    /// release. `.prev` only exists to survive a crash between the two renames of an install and
    /// as a fallback for a damaged current file, so it is dropped a week after the install that
    /// superseded it.
    fn prune_old_previous(&self) {
        let meta = Meta::load(&self.dir);
        let now = now_secs();
        for e in Edition::ALL {
            let prev = prev_path(&self.dir, e);
            if !prev.exists() {
                continue;
            }
            let installed = meta.edition(e).map(|m| m.updated_at).filter(|t| *t > 0);
            let age = match installed {
                Some(t) => now - t,
                // unknown: age of the file itself
                None => std::fs::metadata(&prev)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0),
            };
            if age > PREV_MAX_AGE_SECS {
                let _ = std::fs::remove_file(&prev);
            }
        }
    }

    fn lock_stale(&self) -> Duration {
        self.cfg.total_timeout + Duration::from_secs(10 * 60)
    }

    /// Delete one edition from disk and memory (user turned it off).
    pub fn remove_edition(&self, e: Edition) {
        self.db.remove(e);
        let _ = std::fs::remove_file(current_path(&self.dir, e));
        let _ = std::fs::remove_file(prev_path(&self.dir, e));
        let mut m = Meta::load(&self.dir);
        if m.editions.remove(e.name()).is_some() {
            let _ = m.save(&self.dir);
        }
    }

    /// Check (and, if newer, download + install) each edition in order. `on_download` is called
    /// when the server starts sending a new file. `source` is recorded in `meta.json`.
    pub async fn check(
        &self,
        dial: &dyn Dial,
        editions: &[Edition],
        source: &str,
        on_download: &(dyn Fn(Edition) + Sync),
    ) -> CheckReport {
        let mut rep = CheckReport::default();
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            rep.errors.push((Edition::Country, e.into()));
            return rep;
        }
        // One updater per data directory, across processes.
        let _lock = match UpdateLock::try_acquire(&self.dir, self.lock_stale()) {
            Ok(l) => l,
            Err(e) => {
                rep.errors.push((Edition::Country, e));
                return rep;
            }
        };
        remove_partials(&self.dir);
        self.prune_old_previous();
        for &e in editions {
            match self.check_edition(dial, e, on_download).await {
                Ok(Some(build)) => rep.updated.push((e, build)),
                Ok(None) => rep.unchanged.push(e),
                Err(err) => {
                    let transport = matches!(
                        err,
                        GeoError::Network(_)
                            | GeoError::Timeout
                            | GeoError::NotReady
                            | GeoError::Throttled { .. }
                    );
                    rep.errors.push((e, err));
                    if transport {
                        break; // the remaining editions would fail the same way
                    }
                }
            }
        }
        if rep.contacted() {
            let mut m = Meta::load(&self.dir);
            let now = now_secs();
            m.last_checked = Some(now);
            if !rep.updated.is_empty() {
                m.last_updated = Some(now);
            }
            m.source = Some(source.to_string());
            if let Err(e) = m.save(&self.dir) {
                tracing::warn!("cannot write geoip meta: {e}");
            }
        }
        rep
    }

    /// Another instance may have installed a newer file since we loaded ours: adopt it.
    fn adopt_disk_copy(&self, e: Edition) {
        let meta = Meta::load(&self.dir);
        let on_disk = meta.edition(e).map(|m| m.build_epoch);
        let loaded = self.db.edition_info(e).map(|i| i.build_epoch);
        if on_disk > loaded {
            if let Some(l) = load_edition(&self.dir, e) {
                let newer = match self.db.edition_info(e) {
                    Some(c) => l.info().build_epoch > c.build_epoch,
                    None => true,
                };
                if newer {
                    self.db.install(l);
                }
            }
        }
    }

    async fn check_edition(
        &self,
        dial: &dyn Dial,
        e: Edition,
        on_download: &(dyn Fn(Edition) + Sync),
    ) -> Result<Option<u64>> {
        self.adopt_disk_copy(e);
        let mut first_err = None;
        for (base, primary) in self.cfg.sources_for(e) {
            match self.try_source(dial, e, base, on_download).await {
                Ok(r) => return Ok(r),
                // A mirror can lag behind what we already have: that is "nothing new".
                Err(GeoError::Stale) if !primary => return Ok(None),
                Err(err @ (GeoError::NotReady | GeoError::Io(_))) => return Err(err),
                Err(err) => {
                    tracing::debug!(%base, "geoip source failed: {err}");
                    first_err.get_or_insert(err);
                }
            }
        }
        Err(first_err.unwrap_or(GeoError::Network("no source configured".into())))
    }

    async fn try_source(
        &self,
        dial: &dyn Dial,
        e: Edition,
        base: &str,
        on_download: &(dyn Fn(Edition) + Sync),
    ) -> Result<Option<u64>> {
        let url = Url::parse(&format!(
            "{}/{}",
            base.trim_end_matches('/'),
            self.cfg.file_for(e)
        ))?;
        let meta = Meta::load(&self.dir);
        // Only a database we actually hold (and could load) may be revalidated with its tag, and
        // only against the server that issued the tag.
        let etag = if self.db.has(e) {
            meta.edition(e)
                .filter(|m| match m.origin.as_deref() {
                    Some(o) => o == base,
                    None => true,
                })
                .and_then(|m| m.etag.clone())
        } else {
            None
        };
        let part = self.dir.join(format!("{}.part", e.file_name()));
        let limits = FetchLimits {
            max_bytes: self.cfg.max_bytes_override.unwrap_or(e.max_bytes()),
            idle: self.cfg.idle_timeout,
            total: self.cfg.total_timeout,
        };
        let fetched = fetch_to_file(dial, &url, etag.as_deref(), &part, &limits).await;
        let (new_etag, size) = match fetched {
            Ok(Fetched::NotModified) => return Ok(None),
            Ok(Fetched::Body { etag, bytes }) => (etag, bytes),
            Err(err) => {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(err);
            }
        };
        on_download(e);
        // Validate off the async threads: reading + walking up to ~50 MB.
        let part2 = part.clone();
        let current = self.db.edition_info(e);
        let loaded = tokio::task::spawn_blocking(move || -> Result<_> {
            let bytes = std::fs::read(&part2)?;
            validate(bytes, e, true)
        })
        .await
        .map_err(|e| GeoError::Io(e.to_string()))
        .and_then(|r| r);
        let loaded = match loaded {
            Ok(l) => l,
            Err(err) => {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(err);
            }
        };
        if let Some(cur) = &current {
            let b = loaded.info().build_epoch;
            if b < cur.build_epoch {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(GeoError::Stale);
            }
            // A server without ETags (or a mirror) hands us the file we already run: that is not
            // an update (no swap, no "updated" notice).
            if b == cur.build_epoch && loaded.info().size == cur.size {
                let _ = tokio::fs::remove_file(&part).await;
                return Ok(None);
            }
        }
        let build = loaded.info().build_epoch;
        let dir = self.dir.clone();
        let part3 = part.clone();
        tokio::task::spawn_blocking(move || install_files(&dir, e, &part3))
            .await
            .map_err(|e| GeoError::Io(e.to_string()))??;
        self.db.install(loaded);
        let mut m = Meta::load(&self.dir);
        m.editions.insert(
            e.name().to_string(),
            EditionMeta {
                etag: new_etag,
                origin: Some(base.to_string()),
                build_epoch: build,
                size,
                updated_at: now_secs(),
            },
        );
        let _ = m.save(&self.dir);
        Ok(Some(build))
    }
}

fn remove_partials(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name();
            let n = n.to_string_lossy();
            // `.part` = interrupted download / meta write; the lock file is handled by its owner.
            if n.ends_with(".part") && n != LOCK_NAME {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// `current -> .prev`, `.part -> current`. If the second rename fails the previous file is put
/// back; if the process dies between the two, the loader falls back to `.prev`.
fn install_files(dir: &Path, e: Edition, part: &Path) -> Result<()> {
    let cur = current_path(dir, e);
    let prev = prev_path(dir, e);
    let had = cur.exists();
    if had {
        std::fs::rename(&cur, &prev)?;
    }
    if let Err(err) = std::fs::rename(part, &cur) {
        if had {
            let _ = std::fs::rename(&prev, &cur);
        }
        return Err(err.into());
    }
    Ok(())
}
