//! Versioned profile import/export (JSON / TOML) with a migration chain.
//!
//! Exports never contain secrets: `ProxyConfig` only carries `secret_ref` names, and unknown
//! (possibly secret-bearing) fields in imported files are dropped, never stored or re-exported.

use crate::{
    db::Storage,
    paths::resolve_user_path,
    repo::{self, validate_geo, validate_settings},
    se,
};
use cirquora_core::validate::{validate_group, validate_proxy};
use cirquora_core::{
    ActivityEvent, CirquoraError, GroupId, LogLevel, Profile, ProxyConfig, Result, SCHEMA_VERSION,
};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;

/// Maximum accepted profile file size.
pub const MAX_PROFILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileFormat {
    Json,
    Toml,
}

impl ProfileFormat {
    pub fn from_path(p: &Path) -> Result<Self> {
        match p
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("json") => Ok(Self::Json),
            Some("toml") => Ok(Self::Toml),
            _ => Err(CirquoraError::InvalidConfig(
                "profile files must end in .json or .toml".into(),
            )),
        }
    }
}

// ---------------------------------------------------------------- migrations

pub(crate) type Step = fn(Value) -> Result<Value>;

/// `STEPS[n]` migrates a profile from version `n` to `n + 1`. Append a step when bumping
/// `SCHEMA_VERSION`.
const STEPS: &[Step] = &[v0_to_v1];

fn obj(v: &mut Value) -> Result<&mut Map<String, Value>> {
    v.as_object_mut()
        .ok_or_else(|| CirquoraError::InvalidConfig("profile must be an object/table".into()))
}

fn rename(m: &mut Map<String, Value>, from: &str, to: &str) {
    if !m.contains_key(to) {
        if let Some(x) = m.remove(from) {
            m.insert(to.to_string(), x);
        }
    }
}

/// v0 (pre-release prototype): `endpoints[]` with `port`/`host`/short protocol names and
/// groups with `title`.
fn v0_to_v1(mut v: Value) -> Result<Value> {
    let root = obj(&mut v)?;
    rename(root, "endpoints", "proxies");
    if let Some(Value::Array(ps)) = root.get_mut("proxies") {
        for p in ps {
            let m = obj(p)?;
            rename(m, "port", "listen_port");
            rename(m, "host", "listen_ip");
            m.entry("listen_ip").or_insert(Value::from("127.0.0.1"));
            if let Some(Value::String(s)) = m.get_mut("protocol") {
                *s = match s.as_str() {
                    "socks" | "socks5h" => "socks5".into(),
                    "http" => "http_connect".into(),
                    other => other.to_string(),
                };
            }
        }
    }
    if let Some(Value::Array(gs)) = root.get_mut("groups") {
        for g in gs {
            rename(obj(g)?, "title", "name");
        }
    }
    Ok(v)
}

pub(crate) fn migrate_with(mut v: Value, from: u32, steps: &[Step]) -> Result<Value> {
    let target = steps.len() as u32;
    if from > target {
        return Err(CirquoraError::InvalidConfig(format!(
            "profile schema_version {from} is newer than this build supports ({target}); \
             upgrade Cirquora to import it"
        )));
    }
    for ver in from..target {
        v = steps[ver as usize](v)?;
        obj(&mut v)?.insert("schema_version".into(), Value::from(ver + 1));
    }
    Ok(v)
}

/// Migrate a raw profile document from `from_version` to [`SCHEMA_VERSION`]. Newer unknown
/// versions are rejected with a clear error.
pub fn migrate_profile(value: Value, from_version: u32) -> Result<Value> {
    debug_assert_eq!(STEPS.len() as u32, SCHEMA_VERSION);
    migrate_with(value, from_version, STEPS)
}

// ---------------------------------------------------------------- (de)serialization

fn strip_nulls(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.retain(|_, x| !x.is_null());
            m.values_mut().for_each(strip_nulls);
        }
        Value::Array(a) => a.iter_mut().for_each(strip_nulls),
        _ => {}
    }
}

/// Serialize a profile (pretty). TOML omits `None` values; they default on import.
pub fn render_profile(p: &Profile, fmt: ProfileFormat) -> Result<String> {
    let mut v = serde_json::to_value(p).map_err(|e| CirquoraError::Storage(e.to_string()))?;
    match fmt {
        ProfileFormat::Json => {
            serde_json::to_string_pretty(&v).map_err(|e| CirquoraError::Storage(e.to_string()))
        }
        ProfileFormat::Toml => {
            strip_nulls(&mut v);
            toml::to_string_pretty(&v).map_err(|e| CirquoraError::Storage(e.to_string()))
        }
    }
}

/// Parse, version-check, migrate and type-check a profile document.
pub fn parse_profile(text: &str, fmt: ProfileFormat) -> Result<Profile> {
    if text.len() as u64 > MAX_PROFILE_BYTES {
        return Err(CirquoraError::LimitExceeded(
            "profile file too large".into(),
        ));
    }
    let value: Value = match fmt {
        ProfileFormat::Json => serde_json::from_str(text)
            .map_err(|e| CirquoraError::InvalidConfig(format!("invalid JSON profile: {e}")))?,
        ProfileFormat::Toml => toml::from_str(text)
            .map_err(|e| CirquoraError::InvalidConfig(format!("invalid TOML profile: {e}")))?,
    };
    let from = match value.get("schema_version") {
        None => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                CirquoraError::InvalidConfig("schema_version must be a non-negative integer".into())
            })?,
    };
    let migrated = migrate_profile(value, from)?;
    serde_json::from_value(migrated)
        .map_err(|e| CirquoraError::InvalidConfig(format!("invalid profile contents: {e}")))
}

// ---------------------------------------------------------------- import

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ImportMode {
    /// Add to existing data; clashes are reported as conflicts (see `overwrite_existing`).
    #[default]
    Merge,
    /// Replace all proxies, groups and geo profiles with the profile contents.
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    pub mode: ImportMode,
    /// Merge only: entries whose id already exists overwrite the stored entry instead of
    /// being reported as `DuplicateId`.
    pub overwrite_existing: bool,
    /// Apply the *safe* subset of `settings` from the profile when present (language, theme,
    /// default exit country, unique-exit default, auto-reconnect, health interval,
    /// notifications, start-minimized). Security-relevant settings (`engine`, `api_enabled`,
    /// `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `geoip_update_via`) are NEVER taken from an
    /// imported file; they are listed in [`ImportReport::ignored_settings`] when they differ.
    pub import_settings: bool,
    /// Validate and report without writing.
    pub dry_run: bool,
}
impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            mode: ImportMode::Merge,
            overwrite_existing: false,
            import_settings: true,
            dry_run: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    DuplicateId,
    PortClash,
    UnknownGroup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportConflict {
    pub kind: ConflictKind,
    /// "proxy", "group" or "geo_profile".
    pub entity: &'static str,
    pub id: String,
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// True only if data was written (false on conflicts and on dry runs).
    pub applied: bool,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub conflicts: Vec<ImportConflict>,
    /// Names of imported settings that were deliberately NOT applied because they are
    /// security-relevant and differ from the current value.
    pub ignored_settings: Vec<String>,
    /// Human-readable notes about imported entries the user should look at (external bindings,
    /// auto-start, authentication secrets that must exist locally).
    pub warnings: Vec<String>,
}

/// Overlay the safe fields of `imported` onto `current`; returns the result and the names of
/// security-relevant fields in `imported` that differ from `current` (and were not applied).
pub fn merge_imported_settings(
    current: &cirquora_core::AppSettings,
    imported: &cirquora_core::AppSettings,
) -> (cirquora_core::AppSettings, Vec<String>) {
    let mut out = current.clone();
    out.language = imported.language.clone();
    out.theme = imported.theme;
    out.default_exit_country = imported.default_exit_country.clone();
    out.unique_exit_default = imported.unique_exit_default;
    out.auto_reconnect = imported.auto_reconnect;
    out.health_interval_secs = imported.health_interval_secs;
    out.notifications = imported.notifications;
    out.start_minimized = imported.start_minimized;
    let mut ignored = vec![];
    macro_rules! deny {
        ($f:ident) => {
            if imported.$f != current.$f {
                ignored.push(stringify!($f).to_string());
            }
        };
    }
    deny!(engine);
    deny!(api_enabled);
    deny!(api_port);
    deny!(run_mode);
    deny!(limits);
    deny!(dns_via_tor);
    deny!(telemetry);
    // Privacy-relevant: an imported file must never switch the GeoIP download to a direct path.
    deny!(geoip_update_via);
    // Whole-system mode and the kill switch are security-relevant: never taken from an imported file.
    deny!(system);
    (out, ignored)
}

fn import_warnings(p: &Profile) -> Vec<String> {
    let mut w = vec![];
    let ext = p
        .proxies
        .iter()
        .filter(|x| !x.listen_ip.is_loopback())
        .count();
    if ext > 0 {
        w.push(format!(
            "{ext} imported endpoint(s) listen on a non-loopback address and will be reachable from the network"
        ));
    }
    let auto = p.proxies.iter().filter(|x| x.auto_start).count();
    if auto > 0 {
        w.push(format!(
            "{auto} imported endpoint(s) are set to start automatically"
        ));
    }
    let auth = p.proxies.iter().filter(|x| x.auth.is_some()).count();
    if auth > 0 {
        w.push(format!(
            "{auth} imported endpoint(s) require listener authentication: the password is read from the local secret store under the imported secret_ref"
        ));
    }
    w
}

fn clash(a: &ProxyConfig, b: &ProxyConfig) -> bool {
    a.listen_port == b.listen_port
        && (a.listen_ip == b.listen_ip
            || a.listen_ip.is_unspecified()
            || b.listen_ip.is_unspecified())
}

fn validate_profile(p: &Profile) -> Result<()> {
    if p.schema_version != SCHEMA_VERSION {
        return Err(CirquoraError::InvalidConfig(format!(
            "profile schema_version {} does not match {SCHEMA_VERSION}; parse via parse_profile to migrate",
            p.schema_version
        )));
    }
    if p.proxies.len() > MAX_ENTRIES
        || p.groups.len() > MAX_ENTRIES
        || p.geo_profiles.len() > MAX_ENTRIES
    {
        return Err(CirquoraError::LimitExceeded(
            "too many entries in profile".into(),
        ));
    }
    let mut errs: Vec<String> = vec![];
    for x in &p.proxies {
        if let Err(e) = validate_proxy(x) {
            errs.push(format!("proxy '{}': {e}", x.name));
        }
    }
    for x in &p.groups {
        if let Err(e) = validate_group(x) {
            errs.push(format!("group '{}': {e}", x.name));
        }
    }
    for x in &p.geo_profiles {
        if let Err(e) = validate_geo(x) {
            errs.push(e.to_string());
        }
    }
    if let Some(s) = &p.settings {
        if let Err(e) = validate_settings(s) {
            errs.push(e.to_string());
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        errs.truncate(10);
        Err(CirquoraError::InvalidConfig(errs.join("; ")))
    }
}

impl Storage {
    /// Snapshot of everything exportable. Contains no secrets, only `secret_ref` names.
    pub async fn export_profile(&self) -> Result<Profile> {
        let mut tx = self.pool.begin().await.map_err(se)?;
        let p = Profile {
            schema_version: SCHEMA_VERSION,
            settings: Some(match self.get_setting(repo::SETTINGS_KEY).await? {
                Some(v) => serde_json::from_value(v)
                    .map_err(|e| CirquoraError::Storage(format!("corrupt settings: {e}")))?,
                None => Default::default(),
            }),
            groups: repo::all_groups(&mut tx).await?,
            proxies: repo::all_proxies(&mut tx).await?,
            geo_profiles: repo::all_geo(&mut tx).await?,
        };
        tx.rollback().await.map_err(se)?;
        Ok(p)
    }

    pub async fn export_string(&self, fmt: ProfileFormat) -> Result<String> {
        render_profile(&self.export_profile().await?, fmt)
    }

    /// Write an export to `rel` (relative path, format from the `.json`/`.toml` extension)
    /// inside `base_dir`. Path traversal and symlink escapes are rejected. The write is
    /// atomic (temp file + rename) and owner-only on Unix.
    pub async fn export_to_file(&self, base_dir: &Path, rel: &str) -> Result<std::path::PathBuf> {
        let dest = resolve_user_path(base_dir, rel)?;
        let fmt = ProfileFormat::from_path(&dest)?;
        if let Ok(md) = std::fs::symlink_metadata(&dest) {
            if !md.is_file() {
                return Err(CirquoraError::InvalidConfig(
                    "export target is not a regular file".into(),
                ));
            }
        }
        let text = self.export_string(fmt).await?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
            // Re-validate after creating directories (guards against races via symlinks).
            resolve_user_path(base_dir, rel)?;
        }
        let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&tmp, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &dest).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        Ok(dest)
    }

    /// Read and import `rel` under `base_dir` (same path rules as export; size-capped).
    pub async fn import_from_file(
        &self,
        base_dir: &Path,
        rel: &str,
        opts: &ImportOptions,
    ) -> Result<ImportReport> {
        let src = resolve_user_path(base_dir, rel)?;
        let fmt = ProfileFormat::from_path(&src)?;
        let md = std::fs::metadata(&src)?;
        if !md.is_file() {
            return Err(CirquoraError::InvalidConfig(
                "import source is not a regular file".into(),
            ));
        }
        if md.len() > MAX_PROFILE_BYTES {
            return Err(CirquoraError::LimitExceeded(
                "profile file too large".into(),
            ));
        }
        let text = std::fs::read_to_string(&src)?;
        self.import_str(&text, fmt, opts).await
    }

    pub async fn import_str(
        &self,
        text: &str,
        fmt: ProfileFormat,
        opts: &ImportOptions,
    ) -> Result<ImportReport> {
        let profile = parse_profile(text, fmt)?;
        self.import_profile(&profile, opts).await
    }

    /// Validate every entry (invalid data is an `Err`, nothing written), detect conflicts
    /// (returned in the report, nothing written) and otherwise apply atomically.
    pub async fn import_profile(&self, p: &Profile, opts: &ImportOptions) -> Result<ImportReport> {
        validate_profile(p)?;
        let (_g, mut tx) = self.write_tx().await?;
        let replace = opts.mode == ImportMode::Replace;
        let (ex_proxies, ex_groups, ex_geo) = if replace {
            (vec![], vec![], vec![])
        } else {
            (
                repo::all_proxies(&mut tx).await?,
                repo::all_groups(&mut tx).await?,
                repo::all_geo(&mut tx).await?,
            )
        };
        let mut conflicts: Vec<ImportConflict> = vec![];
        let mut report = ImportReport::default();

        // ids: within-profile duplicates, and collisions with stored entries
        let mut check_ids = |entity: &'static str,
                             items: Vec<(&str, &str)>,
                             existing: HashSet<&str>,
                             report: &mut ImportReport| {
            let mut seen = HashSet::new();
            for (id, name) in items {
                if !seen.insert(id) {
                    conflicts.push(ImportConflict {
                        kind: ConflictKind::DuplicateId,
                        entity,
                        id: id.into(),
                        name: name.into(),
                        detail: "duplicate id within the profile".into(),
                    });
                } else if existing.contains(id) {
                    if opts.overwrite_existing {
                        report.updated += 1;
                    } else {
                        conflicts.push(ImportConflict {
                            kind: ConflictKind::DuplicateId,
                            entity,
                            id: id.into(),
                            name: name.into(),
                            detail: "id already exists".into(),
                        });
                    }
                } else {
                    report.added += 1;
                }
            }
        };
        check_ids(
            "group",
            p.groups
                .iter()
                .map(|g| (g.id.as_str(), g.name.as_str()))
                .collect(),
            ex_groups.iter().map(|g| g.id.as_str()).collect(),
            &mut report,
        );
        check_ids(
            "geo_profile",
            p.geo_profiles
                .iter()
                .map(|g| (g.id.as_str(), g.name.as_str()))
                .collect(),
            ex_geo.iter().map(|g| g.id.as_str()).collect(),
            &mut report,
        );
        check_ids(
            "proxy",
            p.proxies
                .iter()
                .map(|x| (x.id.as_str(), x.name.as_str()))
                .collect(),
            ex_proxies.iter().map(|x| x.id.as_str()).collect(),
            &mut report,
        );

        // port clashes: incoming vs incoming, incoming vs kept stored proxies
        let incoming_ids: HashSet<&str> = p.proxies.iter().map(|x| x.id.as_str()).collect();
        let kept: Vec<&ProxyConfig> = ex_proxies
            .iter()
            .filter(|e| !(opts.overwrite_existing && incoming_ids.contains(e.id.as_str())))
            .collect();
        for (i, a) in p.proxies.iter().enumerate() {
            let others = p.proxies[..i].iter().chain(kept.iter().copied());
            for b in others {
                if a.id != b.id && clash(a, b) {
                    conflicts.push(ImportConflict {
                        kind: ConflictKind::PortClash,
                        entity: "proxy",
                        id: a.id.to_string(),
                        name: a.name.clone(),
                        detail: format!(
                            "{} clashes with '{}' ({})",
                            a.endpoint(),
                            b.name,
                            b.endpoint()
                        ),
                    });
                    break;
                }
            }
        }

        // group references
        let group_ids: HashSet<&GroupId> = if replace {
            p.groups.iter().map(|g| &g.id).collect()
        } else {
            p.groups
                .iter()
                .map(|g| &g.id)
                .chain(ex_groups.iter().map(|g| &g.id))
                .collect()
        };
        for x in &p.proxies {
            if let Some(g) = &x.group {
                if !group_ids.contains(g) {
                    conflicts.push(ImportConflict {
                        kind: ConflictKind::UnknownGroup,
                        entity: "proxy",
                        id: x.id.to_string(),
                        name: x.name.clone(),
                        detail: format!("references unknown group {g}"),
                    });
                }
            }
        }

        report.warnings = import_warnings(p);
        let mut merged_settings = None;
        if let (true, Some(imp)) = (opts.import_settings, &p.settings) {
            let cur: cirquora_core::AppSettings =
                match repo::read_setting_conn(&mut tx, repo::SETTINGS_KEY).await? {
                    Some(v) => serde_json::from_value(v)
                        .map_err(|e| CirquoraError::Storage(format!("corrupt settings: {e}")))?,
                    None => cirquora_core::AppSettings::default(),
                };
            let (m, ignored) = merge_imported_settings(&cur, imp);
            report.ignored_settings = ignored;
            merged_settings = Some(m);
        }

        if replace {
            report.removed = repo::all_proxies(&mut tx).await?.len()
                + repo::all_groups(&mut tx).await?.len()
                + repo::all_geo(&mut tx).await?.len();
        }
        if !conflicts.is_empty() {
            report.added = 0;
            report.updated = 0;
            report.removed = 0;
            report.conflicts = conflicts;
            return Ok(report); // tx dropped -> rolled back
        }
        if opts.dry_run {
            return Ok(report);
        }

        if replace {
            for q in [
                "DELETE FROM proxies",
                "DELETE FROM groups",
                "DELETE FROM geo_profiles",
            ] {
                sqlx::query(q).execute(&mut *tx).await.map_err(se)?;
            }
        } else if opts.overwrite_existing {
            for x in p
                .proxies
                .iter()
                .filter(|x| ex_proxies.iter().any(|e| e.id == x.id))
            {
                sqlx::query("DELETE FROM proxies WHERE id = ?")
                    .bind(x.id.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(se)?;
            }
        }
        for g in &p.groups {
            repo::upsert_group(&mut tx, g).await?;
        }
        for g in &p.geo_profiles {
            repo::upsert_geo(&mut tx, g).await?;
        }
        for x in &p.proxies {
            repo::insert_proxy(&mut tx, x).await?;
        }
        if replace {
            sqlx::query("DELETE FROM traffic_stats WHERE proxy_id NOT IN (SELECT id FROM proxies)")
                .execute(&mut *tx)
                .await
                .map_err(se)?;
        }
        let mut retention = None;
        if let Some(s) = &merged_settings {
            let v = serde_json::to_value(s).map_err(|e| CirquoraError::Storage(e.to_string()))?;
            repo::put_setting(&mut tx, repo::SETTINGS_KEY, &v).await?;
            retention = Some(s.limits.log_retention_rows);
        }
        tx.commit().await.map_err(se)?;
        if let Some(r) = retention {
            self.log_retention.store(r, Ordering::Relaxed);
        }
        report.applied = true;
        drop(_g);
        let _ = self
            .append_activity(&ActivityEvent {
                ts_ms: crate::now_ms(),
                level: LogLevel::Info,
                component: "storage".into(),
                proxy: None,
                message: format!(
                    "profile imported: {} added, {} updated, {} removed",
                    report.added, report.updated, report.removed
                ),
            })
            .await;
        Ok(report)
    }
}
