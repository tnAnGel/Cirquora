//! One-time, deterministic repair of rows whose ids predate id validation.
//!
//! Ids that fail `cirquora_core::ids::check_id` are renamed to `<sanitized-prefix>-<fnv1a64>`
//! (stable for a given original id; `-2`, `-3`... on the unlikely clash). Everything that refers to
//! the id is rewritten in one transaction (group membership, config JSON, activity log, traffic
//! stats), a `<db>.ids.bak` snapshot is taken first, and every rename is reported.

use crate::{se, RecoveryReport};
use cirquora_core::ids::check_id;
use cirquora_core::Result;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdRename {
    /// `proxy`, `group` or `geo_profile`.
    pub kind: String,
    pub old: String,
    pub new: String,
}

fn fnv1a64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Deterministic replacement for an invalid id (pure; clash handling is the caller's).
pub(crate) fn sanitized(old: &str) -> String {
    let mut prefix: String = old
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if prefix.is_empty() {
        prefix.push_str("id");
    }
    format!("{prefix}-{:016x}", fnv1a64(old))
}

fn fresh(old: &str, taken: &HashSet<String>) -> String {
    let base = sanitized(old);
    let mut cand = base.clone();
    let mut n = 2;
    while taken.contains(&cand) {
        cand = format!("{base}-{n}");
        n += 1;
    }
    cand
}

fn rewrite_json(
    raw: &str,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> String {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Object(mut m)) => {
            edit(&mut m);
            serde_json::Value::Object(m).to_string()
        }
        _ => raw.to_string(),
    }
}

async fn ids(pool: &SqlitePool, sql: &'static str) -> Result<Vec<String>> {
    sqlx::query(sql)
        .fetch_all(pool)
        .await
        .map_err(se)
        .map(|r| r.iter().map(|x| x.get::<String, _>("id")).collect())
}

pub(crate) async fn sanitize_ids(
    pool: &SqlitePool,
    db_path: &Path,
    report: &mut RecoveryReport,
) -> Result<()> {
    let groups = ids(pool, "SELECT id FROM groups ORDER BY id").await?;
    let proxies = ids(pool, "SELECT id FROM proxies ORDER BY id").await?;
    let geos = ids(pool, "SELECT id FROM geo_profiles ORDER BY id").await?;
    let bad = |v: &[String]| v.iter().any(|i| check_id(i).is_err());
    if !(bad(&groups) || bad(&proxies) || bad(&geos)) {
        return Ok(());
    }

    let mut bak = db_path.as_os_str().to_os_string();
    bak.push(".ids.bak");
    let bak = std::path::PathBuf::from(bak);
    let _ = std::fs::remove_file(&bak);
    sqlx::query("VACUUM INTO ?")
        .bind(bak.to_string_lossy().to_string())
        .execute(pool)
        .await
        .map_err(se)?;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(se)?;
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await
        .map_err(se)?;
    let mut renames: Vec<IdRename> = vec![];

    // groups first: proxies reference them
    let mut taken: HashSet<String> = groups.iter().cloned().collect();
    let mut gmap = std::collections::HashMap::new();
    for old in groups.iter().filter(|i| check_id(i).is_err()) {
        let new = fresh(old, &taken);
        taken.insert(new.clone());
        let raw: String = sqlx::query_scalar("SELECT config_json FROM groups WHERE id=?")
            .bind(old)
            .fetch_one(&mut *tx)
            .await
            .map_err(se)?;
        let cfg = rewrite_json(&raw, |m| {
            m.insert("id".into(), new.clone().into());
        });
        sqlx::query("UPDATE groups SET id=?, config_json=? WHERE id=?")
            .bind(&new)
            .bind(cfg)
            .bind(old)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        gmap.insert(old.clone(), new.clone());
        renames.push(IdRename {
            kind: "group".into(),
            old: old.clone(),
            new,
        });
    }
    for (old, new) in &gmap {
        sqlx::query("UPDATE proxies SET group_id=? WHERE group_id=?")
            .bind(new)
            .bind(old)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
    }
    // proxy config JSON carries `group` too (and group ids may be invalid there only)
    let rows = sqlx::query("SELECT id, group_id, config_json FROM proxies")
        .fetch_all(&mut *tx)
        .await
        .map_err(se)?;
    for r in &rows {
        let id: String = r.get("id");
        let gid: Option<String> = r.get("group_id");
        let raw: String = r.get("config_json");
        if !gid.as_ref().is_some_and(|g| gmap.values().any(|n| n == g)) {
            continue;
        }
        let fixed = rewrite_json(&raw, |m| {
            m.insert(
                "group".into(),
                gid.map(serde_json::Value::from)
                    .unwrap_or(serde_json::Value::Null),
            );
        });
        if fixed != raw {
            sqlx::query("UPDATE proxies SET config_json=? WHERE id=?")
                .bind(fixed)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(se)?;
        }
    }

    let mut taken: HashSet<String> = proxies.iter().cloned().collect();
    for old in proxies.iter().filter(|i| check_id(i).is_err()) {
        let new = fresh(old, &taken);
        taken.insert(new.clone());
        let raw: String = sqlx::query_scalar("SELECT config_json FROM proxies WHERE id=?")
            .bind(old)
            .fetch_one(&mut *tx)
            .await
            .map_err(se)?;
        let cfg = rewrite_json(&raw, |m| {
            m.insert("id".into(), new.clone().into());
        });
        sqlx::query("UPDATE proxies SET id=?, config_json=? WHERE id=?")
            .bind(&new)
            .bind(cfg)
            .bind(old)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        sqlx::query("UPDATE activity_log SET proxy_id=? WHERE proxy_id=?")
            .bind(&new)
            .bind(old)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        sqlx::query("UPDATE traffic_stats SET proxy_id=? WHERE proxy_id=?")
            .bind(&new)
            .bind(old)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        renames.push(IdRename {
            kind: "proxy".into(),
            old: old.clone(),
            new,
        });
    }

    let mut taken: HashSet<String> = geos.iter().cloned().collect();
    for old in geos.iter().filter(|i| check_id(i).is_err()) {
        let new = fresh(old, &taken);
        taken.insert(new.clone());
        let raw: String = sqlx::query_scalar("SELECT config_json FROM geo_profiles WHERE id=?")
            .bind(old)
            .fetch_one(&mut *tx)
            .await
            .map_err(se)?;
        let cfg = rewrite_json(&raw, |m| {
            m.insert("id".into(), new.clone().into());
        });
        sqlx::query("UPDATE geo_profiles SET id=?, config_json=? WHERE id=?")
            .bind(&new)
            .bind(cfg)
            .bind(old)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        renames.push(IdRename {
            kind: "geo_profile".into(),
            old: old.clone(),
            new,
        });
    }
    tx.commit().await.map_err(se)?;
    tracing::warn!(count = renames.len(), "renamed ids that failed validation");
    report.sanitized_ids = renames;
    report.ids_backup_path = Some(bak);
    Ok(())
}
