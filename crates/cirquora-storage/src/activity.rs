//! Bounded, redacted activity log.

use crate::{db::Storage, redact::redact, se};
use cirquora_core::{ActivityEvent, LogLevel, ProxyId, Result};
use sqlx::Row;
use std::sync::atomic::Ordering;

/// Trim at most every this many appends (plus on open and on demand).
const TRIM_EVERY: u64 = 128;
const MAX_QUERY_LIMIT: u32 = 1000;

fn level_to_i(l: LogLevel) -> i64 {
    match l {
        LogLevel::Debug => 0,
        LogLevel::Info => 1,
        LogLevel::Warn => 2,
        LogLevel::Error => 3,
    }
}

fn level_from_i(i: i64) -> LogLevel {
    match i {
        0 => LogLevel::Debug,
        1 => LogLevel::Info,
        2 => LogLevel::Warn,
        _ => LogLevel::Error,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityEntry {
    pub id: i64,
    pub event: ActivityEvent,
}

/// Filter for [`Storage::query_activity`]; newest entries first.
#[derive(Clone, Debug, Default)]
pub struct ActivityQuery {
    /// Exactly this level.
    pub level: Option<LogLevel>,
    /// This level or more severe.
    pub min_level: Option<LogLevel>,
    pub component: Option<String>,
    pub proxy: Option<ProxyId>,
    /// Case-insensitive substring match on the message.
    pub text: Option<String>,
    /// Only entries with `id < before_id` (pagination).
    pub before_id: Option<i64>,
    /// Max rows; 0 means the default of 100. Capped at 1000.
    pub limit: u32,
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

impl Storage {
    /// Append an event. Message and component are passed through [`redact`]. The log is
    /// trimmed to `log_retention_rows` periodically (every 128 appends), so it is bounded by
    /// `retention + 128` rows at any time.
    pub async fn append_activity(&self, ev: &ActivityEvent) -> Result<()> {
        self.append_activity_batch(std::slice::from_ref(ev)).await
    }

    pub async fn append_activity_batch(&self, evs: &[ActivityEvent]) -> Result<()> {
        if evs.is_empty() {
            return Ok(());
        }
        {
            let (_g, mut tx) = self.write_tx().await?;
            for ev in evs {
                sqlx::query(
                    "INSERT INTO activity_log(ts_ms, level, component, proxy_id, message) VALUES(?,?,?,?,?)",
                )
                .bind(ev.ts_ms)
                .bind(level_to_i(ev.level))
                .bind(redact(&ev.component).chars().take(64).collect::<String>())
                .bind(ev.proxy.as_ref().map(|p| p.as_str()))
                .bind(redact(&ev.message))
                .execute(&mut *tx)
                .await
                .map_err(se)?;
            }
            tx.commit().await.map_err(se)?;
        }
        let n = self
            .appends_since_trim
            .fetch_add(evs.len() as u64, Ordering::Relaxed)
            + evs.len() as u64;
        if n >= TRIM_EVERY {
            self.trim_activity().await?;
        }
        Ok(())
    }

    /// Delete the oldest rows beyond `log_retention_rows`. Returns rows removed.
    pub async fn trim_activity(&self) -> Result<u64> {
        self.appends_since_trim.store(0, Ordering::Relaxed);
        let keep = self.log_retention.load(Ordering::Relaxed).max(1) as i64;
        let (_g, mut tx) = self.write_tx().await?;
        let r = sqlx::query(
            "DELETE FROM activity_log WHERE id <= (SELECT id FROM activity_log ORDER BY id DESC LIMIT 1 OFFSET ?)",
        )
        .bind(keep)
        .execute(&mut *tx)
        .await
        .map_err(se)?;
        tx.commit().await.map_err(se)?;
        Ok(r.rows_affected())
    }

    pub async fn activity_count(&self) -> Result<u64> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM activity_log")
            .fetch_one(&self.pool)
            .await
            .map_err(se)?;
        Ok(n as u64)
    }

    pub async fn query_activity(&self, q: &ActivityQuery) -> Result<Vec<ActivityEntry>> {
        let mut sql = String::from(
            "SELECT id, ts_ms, level, component, proxy_id, message FROM activity_log WHERE 1=1",
        );
        if q.level.is_some() {
            sql.push_str(" AND level = ?");
        }
        if q.min_level.is_some() {
            sql.push_str(" AND level >= ?");
        }
        if q.component.is_some() {
            sql.push_str(" AND component = ?");
        }
        if q.proxy.is_some() {
            sql.push_str(" AND proxy_id = ?");
        }
        if q.text.is_some() {
            sql.push_str(" AND message LIKE ? ESCAPE '\\'");
        }
        if q.before_id.is_some() {
            sql.push_str(" AND id < ?");
        }
        sql.push_str(" ORDER BY id DESC LIMIT ?");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)); // constant fragments only; values are bound
        if let Some(l) = q.level {
            query = query.bind(level_to_i(l));
        }
        if let Some(l) = q.min_level {
            query = query.bind(level_to_i(l));
        }
        if let Some(c) = &q.component {
            query = query.bind(c.clone());
        }
        if let Some(p) = &q.proxy {
            query = query.bind(p.as_str().to_string());
        }
        if let Some(t) = &q.text {
            query = query.bind(format!("%{}%", like_escape(t)));
        }
        if let Some(b) = q.before_id {
            query = query.bind(b);
        }
        let limit = if q.limit == 0 {
            100
        } else {
            q.limit.min(MAX_QUERY_LIMIT)
        };
        let rows = query
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| ActivityEntry {
                id: r.get("id"),
                event: ActivityEvent {
                    ts_ms: r.get("ts_ms"),
                    level: level_from_i(r.get("level")),
                    component: r.get("component"),
                    proxy: r.get::<Option<String>, _>("proxy_id").map(ProxyId),
                    message: r.get("message"),
                },
            })
            .collect())
    }
}
