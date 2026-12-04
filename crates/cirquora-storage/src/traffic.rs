//! Aggregated traffic statistics: one row per endpoint per hour, never per network event.

use crate::{db::Storage, se};
use cirquora_core::{ProxyId, Result};
use sqlx::Row;

pub(crate) const TRAFFIC_RETENTION_DAYS: i64 = 90;

/// Increment applied to the hour bucket containing the timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrafficDelta {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub errors: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrafficBucket {
    pub proxy_id: ProxyId,
    /// Unix hour (`unix_seconds / 3600`).
    pub bucket_hour: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub errors: u64,
}

fn clamp(v: u64) -> i64 {
    v.min(i64::MAX as u64) as i64
}

impl Storage {
    pub async fn record_traffic(
        &self,
        proxy: &ProxyId,
        ts_secs: i64,
        d: TrafficDelta,
    ) -> Result<()> {
        let (_g, mut tx) = self.write_tx().await?;
        sqlx::query(
            "INSERT INTO traffic_stats(proxy_id,bucket_hour,bytes_in,bytes_out,connections,errors)
             VALUES(?,?,?,?,?,?)
             ON CONFLICT(proxy_id,bucket_hour) DO UPDATE SET
               bytes_in = MIN(bytes_in + excluded.bytes_in, 9223372036854775807),
               bytes_out = MIN(bytes_out + excluded.bytes_out, 9223372036854775807),
               connections = MIN(connections + excluded.connections, 9223372036854775807),
               errors = MIN(errors + excluded.errors, 9223372036854775807)",
        )
        .bind(proxy.as_str())
        .bind(ts_secs.div_euclid(3600))
        .bind(clamp(d.bytes_in))
        .bind(clamp(d.bytes_out))
        .bind(clamp(d.connections))
        .bind(clamp(d.errors))
        .execute(&mut *tx)
        .await
        .map_err(se)?;
        tx.commit().await.map_err(se)
    }

    /// Buckets with `from_hour <= bucket_hour <= to_hour`, oldest first; optionally one proxy.
    pub async fn traffic_series(
        &self,
        proxy: Option<&ProxyId>,
        from_hour: i64,
        to_hour: i64,
    ) -> Result<Vec<TrafficBucket>> {
        let rows = sqlx::query(
            "SELECT * FROM traffic_stats WHERE bucket_hour BETWEEN ? AND ? AND (? IS NULL OR proxy_id = ?)
             ORDER BY bucket_hour, proxy_id LIMIT 100000",
        )
        .bind(from_hour)
        .bind(to_hour)
        .bind(proxy.map(|p| p.as_str()))
        .bind(proxy.map(|p| p.as_str()))
        .fetch_all(&self.pool)
        .await
        .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| TrafficBucket {
                proxy_id: ProxyId(r.get("proxy_id")),
                bucket_hour: r.get("bucket_hour"),
                bytes_in: r.get::<i64, _>("bytes_in") as u64,
                bytes_out: r.get::<i64, _>("bytes_out") as u64,
                connections: r.get::<i64, _>("connections") as u64,
                errors: r.get::<i64, _>("errors") as u64,
            })
            .collect())
    }

    /// Drop buckets older than `days`. Returns rows removed.
    pub async fn prune_traffic(&self, days: i64) -> Result<u64> {
        let cutoff = crate::now_ms() / 1000 / 3600 - days * 24;
        let (_g, mut tx) = self.write_tx().await?;
        let r = sqlx::query("DELETE FROM traffic_stats WHERE bucket_hour < ?")
            .bind(cutoff)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        tx.commit().await.map_err(se)?;
        Ok(r.rows_affected())
    }
}
