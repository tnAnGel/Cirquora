//! CRUD for proxies, groups, geo profiles and settings. Every write validates through
//! `cirquora_core::validate`; multi-row operations are transactional.

use crate::{db::Storage, now_ms, se};
use cirquora_core::validate::{
    check_port_conflicts, validate_group, validate_name, validate_proxy,
};
use cirquora_core::{
    AppSettings, CirquoraError, GeoProfile, GroupConfig, GroupId, ProfileId, ProxyConfig, ProxyId,
    Result,
};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};
use std::sync::atomic::Ordering;

pub(crate) const SETTINGS_KEY: &str = "app_settings";
const MAX_KV_BYTES: usize = 64 * 1024;

fn json<T: serde::Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| CirquoraError::Storage(format!("serialize: {e}")))
}

fn from_json<T: serde::de::DeserializeOwned>(s: &str, what: &str) -> Result<T> {
    serde_json::from_str(s).map_err(|e| CirquoraError::Storage(format!("corrupt {what} row: {e}")))
}

fn proxy_from_row(r: &SqliteRow) -> Result<ProxyConfig> {
    let mut p: ProxyConfig = from_json(&r.get::<String, _>("config_json"), "proxy")?;
    // Columns are the source of truth for identity and membership.
    p.id = ProxyId(r.get("id"));
    p.group = r.get::<Option<String>, _>("group_id").map(GroupId);
    Ok(p)
}

// ---------------------------------------------------------------- connection-level helpers

pub(crate) async fn all_proxies(c: &mut SqliteConnection) -> Result<Vec<ProxyConfig>> {
    let rows = sqlx::query("SELECT * FROM proxies ORDER BY position, name, id")
        .fetch_all(c)
        .await
        .map_err(se)?;
    rows.iter().map(proxy_from_row).collect()
}

pub(crate) async fn all_groups(c: &mut SqliteConnection) -> Result<Vec<GroupConfig>> {
    let rows = sqlx::query("SELECT id, config_json FROM groups ORDER BY position, name, id")
        .fetch_all(c)
        .await
        .map_err(se)?;
    rows.iter()
        .map(|r| {
            let mut g: GroupConfig = from_json(&r.get::<String, _>("config_json"), "group")?;
            g.id = GroupId(r.get("id"));
            Ok(g)
        })
        .collect()
}

pub(crate) async fn all_geo(c: &mut SqliteConnection) -> Result<Vec<GeoProfile>> {
    let rows = sqlx::query("SELECT id, config_json FROM geo_profiles ORDER BY position, name, id")
        .fetch_all(c)
        .await
        .map_err(se)?;
    rows.iter()
        .map(|r| {
            let mut g: GeoProfile = from_json(&r.get::<String, _>("config_json"), "geo profile")?;
            g.id = ProfileId(r.get("id"));
            Ok(g)
        })
        .collect()
}

async fn group_exists(c: &mut SqliteConnection, id: &GroupId) -> Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM groups WHERE id = ?")
        .bind(id.as_str())
        .fetch_one(c)
        .await
        .map_err(se)?;
    Ok(n > 0)
}

fn map_unique(e: sqlx::Error, what: &str) -> CirquoraError {
    if let sqlx::Error::Database(d) = &e {
        if d.is_unique_violation() {
            let m = d.message();
            return if m.contains("listen_port") {
                CirquoraError::PortInUse(format!("{what}: listen endpoint already in use"))
            } else {
                CirquoraError::InvalidConfig(format!("{what}: duplicate id"))
            };
        }
        if d.is_foreign_key_violation() {
            return CirquoraError::InvalidConfig(format!("{what}: unknown group"));
        }
    }
    se(e)
}

/// Full validation of a proxy against the stored set (excluding itself).
pub(crate) async fn check_proxy_in_db(
    c: &mut SqliteConnection,
    p: &ProxyConfig,
    existing: &[ProxyConfig],
) -> Result<()> {
    validate_proxy(p)?;
    if let Some(g) = &p.group {
        if !group_exists(c, g).await? {
            return Err(CirquoraError::InvalidConfig(format!(
                "proxy {}: unknown group {g}",
                p.name
            )));
        }
    }
    let mut set: Vec<ProxyConfig> = existing.iter().filter(|e| e.id != p.id).cloned().collect();
    set.push(p.clone());
    check_port_conflicts(&set)
}

pub(crate) async fn insert_proxy(c: &mut SqliteConnection, p: &ProxyConfig) -> Result<()> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO proxies(id,name,group_id,listen_ip,listen_port,config_json,position,created_ms,updated_ms)
         VALUES(?,?,?,?,?,?,(SELECT COALESCE(MAX(position),0)+1 FROM proxies),?,?)",
    )
    .bind(p.id.as_str())
    .bind(&p.name)
    .bind(p.group.as_ref().map(|g| g.as_str()))
    .bind(p.listen_ip.to_string())
    .bind(p.listen_port as i64)
    .bind(json(p)?)
    .bind(now)
    .bind(now)
    .execute(c)
    .await
    .map_err(|e| map_unique(e, &p.name))?;
    Ok(())
}

pub(crate) async fn update_proxy_row(c: &mut SqliteConnection, p: &ProxyConfig) -> Result<bool> {
    let r = sqlx::query(
        "UPDATE proxies SET name=?, group_id=?, listen_ip=?, listen_port=?, config_json=?, updated_ms=? WHERE id=?",
    )
    .bind(&p.name)
    .bind(p.group.as_ref().map(|g| g.as_str()))
    .bind(p.listen_ip.to_string())
    .bind(p.listen_port as i64)
    .bind(json(p)?)
    .bind(now_ms())
    .bind(p.id.as_str())
    .execute(c)
    .await
    .map_err(|e| map_unique(e, &p.name))?;
    Ok(r.rows_affected() > 0)
}

pub(crate) async fn upsert_group(c: &mut SqliteConnection, g: &GroupConfig) -> Result<()> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO groups(id,name,config_json,position,created_ms,updated_ms)
         VALUES(?,?,?,(SELECT COALESCE(MAX(position),0)+1 FROM groups),?,?)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, config_json=excluded.config_json, updated_ms=excluded.updated_ms",
    )
    .bind(g.id.as_str())
    .bind(&g.name)
    .bind(json(g)?)
    .bind(now)
    .bind(now)
    .execute(c)
    .await
    .map_err(|e| map_unique(e, &g.name))?;
    Ok(())
}

pub(crate) fn validate_geo(g: &GeoProfile) -> Result<()> {
    validate_name(&g.name)?;
    cirquora_core::validate::validate_id("geo profile", g.id.as_str())?;
    if let Some(c) = g.policy.allow.iter().find(|c| g.policy.exclude.contains(c)) {
        return Err(CirquoraError::InvalidConfig(format!(
            "geo profile {}: country {c} is both allowed and excluded",
            g.name
        )));
    }
    Ok(())
}

pub(crate) async fn upsert_geo(c: &mut SqliteConnection, g: &GeoProfile) -> Result<()> {
    sqlx::query(
        "INSERT INTO geo_profiles(id,name,config_json,position)
         VALUES(?,?,?,(SELECT COALESCE(MAX(position),0)+1 FROM geo_profiles))
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, config_json=excluded.config_json",
    )
    .bind(g.id.as_str())
    .bind(&g.name)
    .bind(json(g)?)
    .execute(c)
    .await
    .map_err(|e| map_unique(e, &g.name))?;
    Ok(())
}

pub(crate) fn validate_settings(s: &AppSettings) -> Result<()> {
    let bad = |m: &str| Err(CirquoraError::InvalidConfig(format!("settings: {m}")));
    if !matches!(s.language.as_str(), "en" | "ru") {
        return bad("language must be \"en\" or \"ru\"");
    }
    if !(5..=86_400).contains(&s.health_interval_secs) {
        return bad("health_interval_secs must be 5-86400");
    }
    if s.api_port < 1024 {
        return bad("api_port must be >= 1024");
    }
    if s.telemetry {
        return bad("telemetry is not supported and cannot be enabled");
    }
    s.system.validate()?;
    s.stats.validate()?;
    let l = &s.limits;
    if !(1..=10_000).contains(&l.max_endpoints)
        || l.max_connections_total == 0
        || l.max_connections_per_endpoint == 0
        || l.max_parallel_health_checks == 0
        || l.max_parallel_starts == 0
        || !(16..=1_000_000).contains(&l.event_queue_capacity)
        || !(100..=1_000_000).contains(&l.log_retention_rows)
    {
        return bad("limits out of range");
    }
    Ok(())
}

pub(crate) async fn read_setting_conn(
    c: &mut SqliteConnection,
    key: &str,
) -> Result<Option<serde_json::Value>> {
    let row: Option<String> = sqlx::query_scalar("SELECT value_json FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(c)
        .await
        .map_err(se)?;
    row.map(|t| from_json(&t, "setting")).transpose()
}

pub(crate) async fn put_setting(
    c: &mut SqliteConnection,
    key: &str,
    value: &serde_json::Value,
) -> Result<()> {
    let text = json(value)?;
    if text.len() > MAX_KV_BYTES {
        return Err(CirquoraError::LimitExceeded(
            "setting value too large".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO settings(key,value_json,updated_ms) VALUES(?,?,?)
         ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json, updated_ms=excluded.updated_ms",
    )
    .bind(key)
    .bind(text)
    .bind(now_ms())
    .execute(c)
    .await
    .map_err(se)?;
    Ok(())
}

// ---------------------------------------------------------------- public API

impl Storage {
    // ---- proxies

    pub async fn get_proxy(&self, id: &ProxyId) -> Result<Option<ProxyConfig>> {
        let row = sqlx::query("SELECT * FROM proxies WHERE id = ?")
            .bind(id.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(se)?;
        row.as_ref().map(proxy_from_row).transpose()
    }

    pub async fn list_proxies(&self) -> Result<Vec<ProxyConfig>> {
        let mut c = self.pool.acquire().await.map_err(se)?;
        all_proxies(&mut c).await
    }

    pub async fn list_proxies_in_group(&self, group: &GroupId) -> Result<Vec<ProxyConfig>> {
        let rows =
            sqlx::query("SELECT * FROM proxies WHERE group_id = ? ORDER BY position, name, id")
                .bind(group.as_str())
                .fetch_all(&self.pool)
                .await
                .map_err(se)?;
        rows.iter().map(proxy_from_row).collect()
    }

    pub async fn create_proxy(&self, p: &ProxyConfig) -> Result<()> {
        self.create_proxies(std::slice::from_ref(p)).await
    }

    /// Transactional bulk create: all proxies are stored or none.
    pub async fn create_proxies(&self, ps: &[ProxyConfig]) -> Result<()> {
        let (_g, mut tx) = self.write_tx().await?;
        let mut existing = all_proxies(&mut tx).await?;
        for p in ps {
            if existing.iter().any(|e| e.id == p.id) {
                return Err(CirquoraError::InvalidConfig(format!(
                    "duplicate proxy id {}",
                    p.id
                )));
            }
            check_proxy_in_db(&mut tx, p, &existing).await?;
            insert_proxy(&mut tx, p).await?;
            existing.push(p.clone());
        }
        tx.commit().await.map_err(se)
    }

    pub async fn update_proxy(&self, p: &ProxyConfig) -> Result<()> {
        let (_g, mut tx) = self.write_tx().await?;
        let existing = all_proxies(&mut tx).await?;
        if !existing.iter().any(|e| e.id == p.id) {
            return Err(CirquoraError::NotFound(format!("proxy {}", p.id)));
        }
        check_proxy_in_db(&mut tx, p, &existing).await?;
        update_proxy_row(&mut tx, p).await?;
        tx.commit().await.map_err(se)
    }

    pub async fn delete_proxy(&self, id: &ProxyId) -> Result<()> {
        self.delete_proxies(std::slice::from_ref(id))
            .await
            .map(|_| ())
    }

    /// Transactional bulk delete; errors with `NotFound` (deleting nothing) if any id is unknown.
    pub async fn delete_proxies(&self, ids: &[ProxyId]) -> Result<usize> {
        let (_g, mut tx) = self.write_tx().await?;
        for id in ids {
            let r = sqlx::query("DELETE FROM proxies WHERE id = ?")
                .bind(id.as_str())
                .execute(&mut *tx)
                .await
                .map_err(se)?;
            if r.rows_affected() == 0 {
                return Err(CirquoraError::NotFound(format!("proxy {id}")));
            }
            sqlx::query("DELETE FROM traffic_stats WHERE proxy_id = ?")
                .bind(id.as_str())
                .execute(&mut *tx)
                .await
                .map_err(se)?;
        }
        tx.commit().await.map_err(se)?;
        Ok(ids.len())
    }

    /// Move proxies into `group` (or ungroup with `None`) atomically.
    pub async fn set_proxies_group(&self, ids: &[ProxyId], group: Option<&GroupId>) -> Result<()> {
        let (_g, mut tx) = self.write_tx().await?;
        if let Some(g) = group {
            if !group_exists(&mut tx, g).await? {
                return Err(CirquoraError::NotFound(format!("group {g}")));
            }
        }
        for id in ids {
            let r = sqlx::query("UPDATE proxies SET group_id = ?, updated_ms = ? WHERE id = ?")
                .bind(group.map(|g| g.as_str()))
                .bind(now_ms())
                .bind(id.as_str())
                .execute(&mut *tx)
                .await
                .map_err(se)?;
            if r.rows_affected() == 0 {
                return Err(CirquoraError::NotFound(format!("proxy {id}")));
            }
        }
        tx.commit().await.map_err(se)
    }

    // ---- groups

    pub async fn list_groups(&self) -> Result<Vec<GroupConfig>> {
        let mut c = self.pool.acquire().await.map_err(se)?;
        all_groups(&mut c).await
    }

    pub async fn get_group(&self, id: &GroupId) -> Result<Option<GroupConfig>> {
        Ok(self.list_groups().await?.into_iter().find(|g| &g.id == id))
    }

    pub async fn create_group(&self, g: &GroupConfig) -> Result<()> {
        validate_group(g)?;
        let (_g, mut tx) = self.write_tx().await?;
        if all_groups(&mut tx).await?.iter().any(|e| e.id == g.id) {
            return Err(CirquoraError::InvalidConfig(format!(
                "duplicate group id {}",
                g.id
            )));
        }
        upsert_group(&mut tx, g).await?;
        tx.commit().await.map_err(se)
    }

    pub async fn update_group(&self, g: &GroupConfig) -> Result<()> {
        validate_group(g)?;
        let (_g, mut tx) = self.write_tx().await?;
        if !group_exists(&mut tx, &g.id).await? {
            return Err(CirquoraError::NotFound(format!("group {}", g.id)));
        }
        upsert_group(&mut tx, g).await?;
        tx.commit().await.map_err(se)
    }

    /// Delete a group; member proxies are ungrouped, never deleted. Returns ungrouped count.
    pub async fn delete_group(&self, id: &GroupId) -> Result<usize> {
        let (_g, mut tx) = self.write_tx().await?;
        let ungrouped =
            sqlx::query("UPDATE proxies SET group_id = NULL, updated_ms = ? WHERE group_id = ?")
                .bind(now_ms())
                .bind(id.as_str())
                .execute(&mut *tx)
                .await
                .map_err(se)?
                .rows_affected() as usize;
        let r = sqlx::query("DELETE FROM groups WHERE id = ?")
            .bind(id.as_str())
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        if r.rows_affected() == 0 {
            return Err(CirquoraError::NotFound(format!("group {id}")));
        }
        tx.commit().await.map_err(se)?;
        Ok(ungrouped)
    }

    // ---- geo profiles

    pub async fn list_geo_profiles(&self) -> Result<Vec<GeoProfile>> {
        let mut c = self.pool.acquire().await.map_err(se)?;
        all_geo(&mut c).await
    }

    pub async fn get_geo_profile(&self, id: &ProfileId) -> Result<Option<GeoProfile>> {
        Ok(self
            .list_geo_profiles()
            .await?
            .into_iter()
            .find(|g| &g.id == id))
    }

    pub async fn create_geo_profile(&self, g: &GeoProfile) -> Result<()> {
        validate_geo(g)?;
        let (_g, mut tx) = self.write_tx().await?;
        if all_geo(&mut tx).await?.iter().any(|e| e.id == g.id) {
            return Err(CirquoraError::InvalidConfig(format!(
                "duplicate geo profile id {}",
                g.id
            )));
        }
        upsert_geo(&mut tx, g).await?;
        tx.commit().await.map_err(se)
    }

    pub async fn update_geo_profile(&self, g: &GeoProfile) -> Result<()> {
        validate_geo(g)?;
        let (_g, mut tx) = self.write_tx().await?;
        if !all_geo(&mut tx).await?.iter().any(|e| e.id == g.id) {
            return Err(CirquoraError::NotFound(format!("geo profile {}", g.id)));
        }
        upsert_geo(&mut tx, g).await?;
        tx.commit().await.map_err(se)
    }

    pub async fn delete_geo_profile(&self, id: &ProfileId) -> Result<()> {
        let (_g, mut tx) = self.write_tx().await?;
        let r = sqlx::query("DELETE FROM geo_profiles WHERE id = ?")
            .bind(id.as_str())
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        if r.rows_affected() == 0 {
            return Err(CirquoraError::NotFound(format!("geo profile {id}")));
        }
        tx.commit().await.map_err(se)
    }

    // ---- settings

    /// Application settings (defaults when never saved).
    pub async fn settings(&self) -> Result<AppSettings> {
        match self.get_setting(SETTINGS_KEY).await? {
            Some(v) => serde_json::from_value(v)
                .map_err(|e| CirquoraError::Storage(format!("corrupt settings: {e}"))),
            None => Ok(AppSettings::default()),
        }
    }

    pub async fn set_settings(&self, s: &AppSettings) -> Result<()> {
        validate_settings(s)?;
        let v = serde_json::to_value(s).map_err(|e| CirquoraError::Storage(e.to_string()))?;
        let (_g, mut tx) = self.write_tx().await?;
        put_setting(&mut tx, SETTINGS_KEY, &v).await?;
        tx.commit().await.map_err(se)?;
        self.log_retention
            .store(s.limits.log_retention_rows, Ordering::Relaxed);
        Ok(())
    }

    /// Generic JSON key/value setting (key: `[a-z0-9_.-]{1,64}`; `app_settings` is reserved).
    pub async fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>> {
        let row: Option<String> =
            sqlx::query_scalar("SELECT value_json FROM settings WHERE key = ?")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .map_err(se)?;
        row.map(|t| from_json(&t, "setting")).transpose()
    }

    pub async fn set_setting(&self, key: &str, value: &serde_json::Value) -> Result<()> {
        let ok = !key.is_empty()
            && key.len() <= 64
            && key.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
            });
        if !ok || key == SETTINGS_KEY {
            return Err(CirquoraError::InvalidConfig(format!(
                "invalid or reserved setting key: {key}"
            )));
        }
        let (_g, mut tx) = self.write_tx().await?;
        put_setting(&mut tx, key, value).await?;
        tx.commit().await.map_err(se)
    }
}
