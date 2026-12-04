//! Statistics persistence (`0004_stats.sql`): batched aggregate writes and bounded, prepared read queries.
//!
//! This module is the only place with statistics SQL. All values are bound parameters; the only
//! text that varies between queries are fixed `&'static str` fragments chosen by an enum.
//! Nothing here can store a destination or client address: there is no such column (see the
//! privacy test in `cirquora-stats`).

use crate::{db::Storage, se};
use cirquora_core::{
    AsnStat, CountryCode, CountryStat, EndpointStat, ExitIpStat, ExitSort, Histogram, NetworkInfo,
    Result, StatsTotals,
};
use sqlx::Row;
use std::collections::HashMap;
use std::net::IpAddr;

/// Hard caps independent of retention (defence against unbounded growth).
pub const MAX_EXIT_IP_ROWS: u64 = 2_000_000;
pub const MAX_EXIT_HOURLY_ROWS: u64 = 5_000_000;
/// Latency tier upper bounds in milliseconds (bins: <=350, <=800, slower).
pub const LATENCY_BOUNDS_MS: [u32; 2] = [350, 800];

/// Meta keys.
pub const META_SINCE: &str = "since";
pub const META_SESSIONS: &str = "sessions";
pub const META_UPTIME: &str = "engine_uptime_secs";
pub const META_NETWORK: &str = "last_network_info";
pub const META_EXIT_COUNT: &str = "exit_ip_count";
pub const META_UNATTR_IN: &str = "unattributed_bytes_in";
pub const META_UNATTR_OUT: &str = "unattributed_bytes_out";
pub const META_UNATTR_CONN: &str = "unattributed_connections";

fn c(v: u64) -> i64 {
    v.min(i64::MAX as u64) as i64
}
fn u(v: i64) -> u64 {
    v.max(0) as u64
}

/// Per-IP increment (merged with the stored row).
#[derive(Clone, Debug, Default)]
pub struct ExitUpsert {
    pub ip: Option<IpAddr>,
    pub country: Option<String>,
    pub asn: Option<u32>,
    pub asn_org: Option<String>,
    pub city: Option<String>,
    pub first_seen: i64,
    pub last_seen: i64,
    pub times_used: u64,
    pub seconds_used: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub latency_ms: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct ExitHourlyDelta {
    pub ip: IpAddr,
    pub bucket_hour: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub times_used: u64,
    pub seconds_used: u64,
}

#[derive(Clone, Debug, Default)]
pub struct HourlyDelta {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub identity_changes: u64,
    pub new_exit_ips: u64,
    pub probes_ok: u64,
    pub probes_failed: u64,
    pub duplicate_unresolved: u64,
}

#[derive(Clone, Debug, Default)]
pub struct EndpointHourlyDelta {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub identity_changes: u64,
}

/// One flush worth of pre-aggregated increments, applied in a single transaction.
#[derive(Clone, Debug, Default)]
pub struct StatsBatch {
    pub exits: Vec<ExitUpsert>,
    pub exit_hourly: Vec<ExitHourlyDelta>,
    pub hourly: Vec<(i64, HourlyDelta)>,
    pub endpoint_hourly: Vec<(String, i64, EndpointHourlyDelta)>,
    /// (unix day, bin 0..=2, count)
    pub latency: Vec<(i64, u8, u64)>,
    pub unattributed_in: u64,
    pub unattributed_out: u64,
    pub unattributed_connections: u64,
    pub sessions: u64,
    pub uptime_secs: u64,
    pub network: Option<NetworkInfo>,
    /// Earliest event timestamp in the batch (sets `since` once).
    pub min_ts: Option<i64>,
}

impl StatsBatch {
    pub fn is_empty(&self) -> bool {
        self.exits.is_empty()
            && self.exit_hourly.is_empty()
            && self.hourly.is_empty()
            && self.endpoint_hourly.is_empty()
            && self.latency.is_empty()
            && self.unattributed_in == 0
            && self.unattributed_out == 0
            && self.unattributed_connections == 0
            && self.sessions == 0
            && self.uptime_secs == 0
            && self.network.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub exit_ips: u64,
    pub hourly_rows: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct StatsCaps {
    pub max_exit_ips: u64,
    pub max_exit_hourly: u64,
}

impl Default for StatsCaps {
    fn default() -> Self {
        Self {
            max_exit_ips: MAX_EXIT_IP_ROWS,
            max_exit_hourly: MAX_EXIT_HOURLY_ROWS,
        }
    }
}

/// Series bucketing (fixed set, selected by the caller from the range).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeriesBucket {
    /// `hours` long buckets, `shift_hours` aligns them (week buckets start on Monday: shift 72).
    Fixed { hours: i64, shift_hours: i64 },
    /// Calendar months (UTC).
    Month,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesRow {
    pub ts: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub identity_changes: u64,
    pub new_exit_ips: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HourlyRow {
    pub bucket_hour: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub identity_changes: u64,
    pub new_exit_ips: u64,
    pub probes_ok: u64,
    pub probes_failed: u64,
    pub duplicate_unresolved: u64,
}

macro_rules! exit_cols {
    () => {
        "ip, country, asn, asn_org, city, first_seen, last_seen, times_used, seconds_used, bytes_in, bytes_out, connections"
    };
}

/// Pick fixed SQL fragments per sort order: (all-time ORDER BY, range inner ORDER BY, range outer ORDER BY).
/// All `&'static str`; no input reaches SQL text.
macro_rules! by_sort {
    ($sort:expr, $mk:ident) => {
        match $sort {
            ExitSort::Traffic => $mk!(
                "(bytes_in + bytes_out) DESC, ip",
                "SUM(bytes_in + bytes_out) DESC, ip",
                "x.bytes_in + x.bytes_out DESC, x.ip"
            ),
            ExitSort::TimesUsed => $mk!(
                "times_used DESC, ip",
                "SUM(times_used) DESC, ip",
                "x.times_used DESC, x.ip"
            ),
            ExitSort::SecondsUsed => $mk!(
                "seconds_used DESC, ip",
                "SUM(seconds_used) DESC, ip",
                "x.seconds_used DESC, x.ip"
            ),
            ExitSort::LastSeen => $mk!(
                "last_seen DESC, ip",
                "MAX(bucket_hour) DESC, ip",
                "s.last_seen DESC, x.ip"
            ),
        }
    };
}

fn exit_from_row(r: &sqlx::sqlite::SqliteRow) -> Option<ExitIpStat> {
    Some(ExitIpStat {
        ip: r.get::<String, _>("ip").parse().ok()?,
        country: r
            .get::<Option<String>, _>("country")
            .and_then(|c| CountryCode::new(&c)),
        asn: r.get::<Option<i64>, _>("asn").map(|a| a as u32),
        asn_org: r.get("asn_org"),
        city: r.get("city"),
        first_seen: r.get("first_seen"),
        last_seen: r.get("last_seen"),
        times_used: u(r.get("times_used")),
        seconds_used: u(r.get("seconds_used")),
        bytes_in: u(r.get("bytes_in")),
        bytes_out: u(r.get("bytes_out")),
        connections: u(r.get("connections")),
    })
}

/// Escape `%`, `_` and `\` for `LIKE ... ESCAPE '\'`.
fn like_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            o.push('\\');
        }
        o.push(ch);
    }
    o
}

/// Search term split into the (index-backed) alternatives the table query understands.
struct Search {
    active: bool,
    ip_lo: String,
    ip_hi: String,
    country: Option<String>,
    asn: Option<i64>,
    org_like: String,
}

impl Search {
    fn new(term: &str) -> Self {
        let t: String = term.trim().chars().take(64).collect();
        if t.is_empty() {
            return Self {
                active: false,
                ip_lo: String::new(),
                ip_hi: String::new(),
                country: None,
                asn: None,
                org_like: String::new(),
            };
        }
        let ipish = t
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':');
        // Upper bound of the prefix range: last char incremented.
        let (ip_lo, ip_hi) = if ipish {
            let mut hi = t.clone();
            let last = hi.pop().unwrap_or('\0');
            hi.push(char::from_u32(last as u32 + 1).unwrap_or(last));
            (t.clone(), hi)
        } else {
            // Empty range: matches nothing.
            ("\u{1}".to_string(), "\u{1}".to_string())
        };
        let country = if t.len() == 2 && t.chars().all(|c| c.is_ascii_alphabetic()) {
            Some(t.to_ascii_uppercase())
        } else {
            None
        };
        let digits = t
            .strip_prefix("AS")
            .or_else(|| t.strip_prefix("as"))
            .unwrap_or(&t);
        let asn = if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            digits.parse().ok()
        } else {
            None
        };
        Self {
            active: true,
            ip_lo,
            ip_hi,
            country,
            asn,
            org_like: format!("%{}%", like_escape(&t)),
        }
    }
}

impl Storage {
    /// Apply one flush of pre-aggregated increments atomically.
    pub async fn stats_apply(&self, b: &StatsBatch) -> Result<()> {
        if b.is_empty() {
            return Ok(());
        }
        let (_g, mut tx) = self.write_tx().await?;
        let mut new_by_hour: HashMap<i64, u64> = HashMap::new();
        let mut new_total = 0u64;
        let mut geo: HashMap<IpAddr, (Option<String>, Option<i64>)> = HashMap::new();
        let mut countries: HashMap<String, RollDelta> = HashMap::new();
        let mut asns: HashMap<i64, (Option<String>, RollDelta)> = HashMap::new();

        for e in &b.exits {
            let Some(ip) = e.ip else { continue };
            let ips = ip.to_string();
            let before = roll_state(&mut tx, &ips).await?;
            if before.is_none() {
                *new_by_hour
                    .entry(e.first_seen.div_euclid(3600))
                    .or_default() += 1;
                new_total += 1;
            }
            sqlx::query(
                "INSERT INTO exit_ip_stats(ip,country,asn,asn_org,city,first_seen,last_seen,times_used,\
                 seconds_used,bytes_in,bytes_out,connections,last_latency_ms)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(ip) DO UPDATE SET
                   country = COALESCE(excluded.country, country),
                   asn = COALESCE(excluded.asn, asn),
                   asn_org = COALESCE(excluded.asn_org, asn_org),
                   city = COALESCE(excluded.city, city),
                   first_seen = MIN(first_seen, excluded.first_seen),
                   last_seen = MAX(last_seen, excluded.last_seen),
                   times_used = MIN(times_used + excluded.times_used, 9223372036854775807),
                   seconds_used = MIN(seconds_used + excluded.seconds_used, 9223372036854775807),
                   bytes_in = MIN(bytes_in + excluded.bytes_in, 9223372036854775807),
                   bytes_out = MIN(bytes_out + excluded.bytes_out, 9223372036854775807),
                   connections = MIN(connections + excluded.connections, 9223372036854775807),
                   last_latency_ms = COALESCE(excluded.last_latency_ms, last_latency_ms)",
            )
            .bind(&ips)
            .bind(e.country.as_deref())
            .bind(e.asn.map(i64::from))
            .bind(e.asn_org.as_deref())
            .bind(e.city.as_deref())
            .bind(e.first_seen)
            .bind(e.last_seen)
            .bind(c(e.times_used))
            .bind(c(e.seconds_used))
            .bind(c(e.bytes_in))
            .bind(c(e.bytes_out))
            .bind(c(e.connections))
            .bind(e.latency_ms.map(i64::from))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
            let after = roll_state(&mut tx, &ips).await?;
            if let Some(b) = &before {
                roll_add(&mut countries, &mut asns, b, -1);
            }
            if let Some(a) = &after {
                roll_add(&mut countries, &mut asns, a, 1);
                geo.insert(ip, (a.country.clone(), a.asn));
            }
        }
        for (country, d) in &countries {
            sqlx::query(
                "INSERT INTO stats_country_totals(country,exit_ips,times_used,bytes_in,bytes_out) VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(country) DO UPDATE SET exit_ips = exit_ips + ?2, times_used = times_used + ?3,
                   bytes_in = bytes_in + ?4, bytes_out = bytes_out + ?5",
            )
            .bind(country)
            .bind(d.ips)
            .bind(d.times)
            .bind(d.bin)
            .bind(d.bout)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
            sqlx::query("DELETE FROM stats_country_totals WHERE country = ? AND exit_ips <= 0")
                .bind(country)
                .execute(&mut *tx)
                .await
                .map_err(se)?;
        }
        for (asn, (org, d)) in &asns {
            sqlx::query(
                "INSERT INTO stats_asn_totals(asn,org,exit_ips,times_used,bytes_in,bytes_out) VALUES(?1,?6,?2,?3,?4,?5)
                 ON CONFLICT(asn) DO UPDATE SET org = COALESCE(?6, org), exit_ips = exit_ips + ?2,
                   times_used = times_used + ?3, bytes_in = bytes_in + ?4, bytes_out = bytes_out + ?5",
            )
            .bind(asn)
            .bind(d.ips)
            .bind(d.times)
            .bind(d.bin)
            .bind(d.bout)
            .bind(org.as_deref())
            .execute(&mut *tx)
            .await
            .map_err(se)?;
            sqlx::query("DELETE FROM stats_asn_totals WHERE asn = ? AND exit_ips <= 0")
                .bind(asn)
                .execute(&mut *tx)
                .await
                .map_err(se)?;
        }

        for h in &b.exit_hourly {
            sqlx::query(
                "INSERT INTO exit_ip_hourly(ip,bucket_hour,bytes_in,bytes_out,connections,times_used,seconds_used,country,asn)
                 VALUES(?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(ip,bucket_hour) DO UPDATE SET
                   country = COALESCE(excluded.country, country),
                   asn = COALESCE(excluded.asn, asn),
                   bytes_in = MIN(bytes_in + excluded.bytes_in, 9223372036854775807),
                   bytes_out = MIN(bytes_out + excluded.bytes_out, 9223372036854775807),
                   connections = MIN(connections + excluded.connections, 9223372036854775807),
                   times_used = MIN(times_used + excluded.times_used, 9223372036854775807),
                   seconds_used = MIN(seconds_used + excluded.seconds_used, 9223372036854775807)",
            )
            .bind(h.ip.to_string())
            .bind(h.bucket_hour)
            .bind(c(h.bytes_in))
            .bind(c(h.bytes_out))
            .bind(c(h.connections))
            .bind(c(h.times_used))
            .bind(c(h.seconds_used))
            .bind(geo.get(&h.ip).and_then(|g| g.0.as_deref()))
            .bind(geo.get(&h.ip).and_then(|g| g.1))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        }

        // Fold "new exit IP" counts (detected above) into the hourly deltas.
        let mut hourly: HashMap<i64, HourlyDelta> = HashMap::new();
        for (hour, d) in &b.hourly {
            let t = hourly.entry(*hour).or_default();
            t.bytes_in += d.bytes_in;
            t.bytes_out += d.bytes_out;
            t.connections += d.connections;
            t.identity_changes += d.identity_changes;
            t.new_exit_ips += d.new_exit_ips;
            t.probes_ok += d.probes_ok;
            t.probes_failed += d.probes_failed;
            t.duplicate_unresolved += d.duplicate_unresolved;
        }
        for (hour, n) in new_by_hour {
            hourly.entry(hour).or_default().new_exit_ips += n;
        }
        for (hour, d) in &hourly {
            sqlx::query(
                "INSERT INTO stats_hourly(bucket_hour,bytes_in,bytes_out,connections,identity_changes,\
                 new_exit_ips,probes_ok,probes_failed,duplicate_unresolved)
                 VALUES(?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(bucket_hour) DO UPDATE SET
                   bytes_in = MIN(bytes_in + excluded.bytes_in, 9223372036854775807),
                   bytes_out = MIN(bytes_out + excluded.bytes_out, 9223372036854775807),
                   connections = MIN(connections + excluded.connections, 9223372036854775807),
                   identity_changes = MIN(identity_changes + excluded.identity_changes, 9223372036854775807),
                   new_exit_ips = MIN(new_exit_ips + excluded.new_exit_ips, 9223372036854775807),
                   probes_ok = MIN(probes_ok + excluded.probes_ok, 9223372036854775807),
                   probes_failed = MIN(probes_failed + excluded.probes_failed, 9223372036854775807),
                   duplicate_unresolved = MIN(duplicate_unresolved + excluded.duplicate_unresolved, 9223372036854775807)",
            )
            .bind(hour)
            .bind(c(d.bytes_in))
            .bind(c(d.bytes_out))
            .bind(c(d.connections))
            .bind(c(d.identity_changes))
            .bind(c(d.new_exit_ips))
            .bind(c(d.probes_ok))
            .bind(c(d.probes_failed))
            .bind(c(d.duplicate_unresolved))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        }

        let now = crate::now_ms() / 1000;
        for (id, hour, d) in &b.endpoint_hourly {
            sqlx::query(
                "INSERT INTO stats_endpoint_hourly(endpoint_id,bucket_hour,bytes_in,bytes_out,connections,identity_changes)
                 VALUES(?,?,?,?,?,?)
                 ON CONFLICT(endpoint_id,bucket_hour) DO UPDATE SET
                   bytes_in = MIN(bytes_in + excluded.bytes_in, 9223372036854775807),
                   bytes_out = MIN(bytes_out + excluded.bytes_out, 9223372036854775807),
                   connections = MIN(connections + excluded.connections, 9223372036854775807),
                   identity_changes = MIN(identity_changes + excluded.identity_changes, 9223372036854775807)",
            )
            .bind(id)
            .bind(hour)
            .bind(c(d.bytes_in))
            .bind(c(d.bytes_out))
            .bind(c(d.connections))
            .bind(c(d.identity_changes))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
            // Name snapshot for endpoints that may be deleted later (no row when the id is a lane).
            sqlx::query(
                "INSERT INTO stats_endpoint_names(endpoint_id,name,updated)
                 SELECT id, name, ? FROM proxies WHERE id = ?
                 ON CONFLICT(endpoint_id) DO UPDATE SET name = excluded.name, updated = excluded.updated",
            )
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        }

        for (day, bin, n) in &b.latency {
            sqlx::query(
                "INSERT INTO stats_latency_bins(bucket_day,bin,count) VALUES(?,?,?)
                 ON CONFLICT(bucket_day,bin) DO UPDATE SET count = MIN(count + excluded.count, 9223372036854775807)",
            )
            .bind(day)
            .bind(i64::from(*bin))
            .bind(c(*n))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        }

        for (k, v) in [
            (META_UNATTR_IN, b.unattributed_in),
            (META_UNATTR_OUT, b.unattributed_out),
            (META_UNATTR_CONN, b.unattributed_connections),
            (META_SESSIONS, b.sessions),
            (META_UPTIME, b.uptime_secs),
            (META_EXIT_COUNT, new_total),
        ] {
            if v > 0 {
                meta_add(&mut tx, k, v).await?;
            }
        }
        if let Some(ts) = b.min_ts {
            sqlx::query("INSERT OR IGNORE INTO stats_meta(key,value) VALUES(?,?)")
                .bind(META_SINCE)
                .bind(ts.to_string())
                .execute(&mut *tx)
                .await
                .map_err(se)?;
        }
        if let Some(n) = &b.network {
            let json = serde_json::to_string(&serde_json::json!({
                "relays_known": n.relays_known, "exit_relays_known": n.exit_relays_known,
                "exit_countries_known": n.exit_countries_known, "taken_at": n.taken_at,
            }))
            .unwrap_or_default();
            sqlx::query(
                "INSERT INTO stats_meta(key,value) VALUES(?,?)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )
            .bind(META_NETWORK)
            .bind(json)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        }
        tx.commit().await.map_err(se)
    }

    /// Delete everything older than `retention_days` and enforce the row caps.
    pub async fn stats_prune(
        &self,
        retention_days: u32,
        now_secs: i64,
        caps: StatsCaps,
    ) -> Result<PruneReport> {
        let cutoff_secs = now_secs - i64::from(retention_days) * 86_400;
        let cutoff_hour = cutoff_secs.div_euclid(3600);
        let (_g, mut tx) = self.write_tx().await?;
        let mut rep = PruneReport::default();
        for sql in [
            "DELETE FROM exit_ip_hourly WHERE bucket_hour < ?",
            "DELETE FROM stats_hourly WHERE bucket_hour < ?",
            "DELETE FROM stats_endpoint_hourly WHERE bucket_hour < ?",
        ] {
            let r = sqlx::query(sql)
                .bind(cutoff_hour)
                .execute(&mut *tx)
                .await
                .map_err(se)?;
            rep.hourly_rows += r.rows_affected();
        }
        sqlx::query("DELETE FROM stats_latency_bins WHERE bucket_day < ?")
            .bind(cutoff_hour.div_euclid(24))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        let r = sqlx::query("DELETE FROM exit_ip_stats WHERE last_seen < ?")
            .bind(cutoff_secs)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        rep.exit_ips += r.rows_affected();

        // Row caps (oldest first).
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM exit_ip_stats")
            .fetch_one(&mut *tx)
            .await
            .map_err(se)?;
        if u(n) > caps.max_exit_ips {
            let r = sqlx::query(
                "DELETE FROM exit_ip_stats WHERE ip IN \
                 (SELECT ip FROM exit_ip_stats ORDER BY last_seen ASC, ip LIMIT ?)",
            )
            .bind(n - c(caps.max_exit_ips))
            .execute(&mut *tx)
            .await
            .map_err(se)?;
            rep.exit_ips += r.rows_affected();
        }
        let hn: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM exit_ip_hourly")
            .fetch_one(&mut *tx)
            .await
            .map_err(se)?;
        if u(hn) > caps.max_exit_hourly {
            let r = sqlx::query(
                "DELETE FROM exit_ip_hourly WHERE bucket_hour <= \
                 (SELECT bucket_hour FROM exit_ip_hourly ORDER BY bucket_hour ASC LIMIT 1 OFFSET ?)",
            )
            .bind(hn - c(caps.max_exit_hourly) - 1)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
            rep.hourly_rows += r.rows_affected();
        }
        sqlx::query(
            "DELETE FROM stats_endpoint_names WHERE endpoint_id NOT IN \
             (SELECT DISTINCT endpoint_id FROM stats_endpoint_hourly)",
        )
        .execute(&mut *tx)
        .await
        .map_err(se)?;

        if rep.exit_ips > 0 {
            rebuild_rollups(&mut tx).await?;
        }
        // Re-derive the cached IP count and move `since` forward if data was removed.
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM exit_ip_stats")
            .fetch_one(&mut *tx)
            .await
            .map_err(se)?;
        sqlx::query(
            "INSERT INTO stats_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(META_EXIT_COUNT)
        .bind(left.to_string())
        .execute(&mut *tx)
        .await
        .map_err(se)?;
        if rep.hourly_rows + rep.exit_ips > 0 {
            sqlx::query(
                "UPDATE stats_meta SET value = CAST(MAX(CAST(value AS INTEGER), ?) AS TEXT) WHERE key = ?",
            )
            .bind(cutoff_secs)
            .bind(META_SINCE)
            .execute(&mut *tx)
            .await
            .map_err(se)?;
        }
        tx.commit().await.map_err(se)?;
        Ok(rep)
    }

    /// Delete all statistics (not settings, not endpoints).
    pub async fn stats_reset(&self) -> Result<()> {
        let (_g, mut tx) = self.write_tx().await?;
        for sql in [
            "DELETE FROM exit_ip_stats",
            "DELETE FROM exit_ip_hourly",
            "DELETE FROM stats_hourly",
            "DELETE FROM stats_endpoint_hourly",
            "DELETE FROM stats_endpoint_names",
            "DELETE FROM stats_latency_bins",
            "DELETE FROM stats_meta",
            "DELETE FROM stats_country_totals",
            "DELETE FROM stats_asn_totals",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.map_err(se)?;
        }
        tx.commit().await.map_err(se)?;
        let _ = sqlx::query("PRAGMA wal_checkpoint(PASSIVE)")
            .execute(&self.pool)
            .await;
        Ok(())
    }

    /// Bytes used by the statistics tables (via `dbstat` when available, else a row-count estimate).
    pub async fn stats_db_bytes(&self) -> Result<u64> {
        let r: std::result::Result<Option<i64>, _> = sqlx::query_scalar(
            "SELECT SUM(pgsize) FROM dbstat WHERE name IN ('exit_ip_stats','exit_ip_hourly','stats_hourly',\
             'stats_endpoint_hourly','stats_endpoint_names','stats_latency_bins','stats_meta','stats_country_totals','stats_asn_totals') \
             OR name LIKE 'idx_exit_%' OR name LIKE 'idx_stats_%' OR name LIKE 'sqlite_autoindex_exit_%' \
             OR name LIKE 'sqlite_autoindex_stats_%'",
        )
        .fetch_one(&self.pool)
        .await;
        if let Ok(Some(n)) = r {
            return Ok(u(n));
        }
        let ips: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM exit_ip_stats")
            .fetch_one(&self.pool)
            .await
            .map_err(se)?;
        let hr: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM exit_ip_hourly")
            .fetch_one(&self.pool)
            .await
            .map_err(se)?;
        // ~ 260 B per IP row with its six indexes, ~ 70 B per hourly row.
        Ok(u(ips) * 260 + u(hr) * 70)
    }

    pub async fn stats_meta(&self) -> Result<HashMap<String, String>> {
        let rows = sqlx::query("SELECT key, value FROM stats_meta")
            .fetch_all(&self.pool)
            .await
            .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| (r.get("key"), r.get("value")))
            .collect())
    }

    /// Sums over `stats_hourly` since `from_hour` (None = everything) plus lifetime scalars.
    /// `exit_ips_seen`, `countries_seen`, `asns_seen` are filled by [`Storage::stats_distinct`].
    pub async fn stats_totals(&self, from_hour: Option<i64>) -> Result<StatsTotals> {
        let r = sqlx::query(
            "SELECT COALESCE(SUM(bytes_in),0) bi, COALESCE(SUM(bytes_out),0) bo, COALESCE(SUM(connections),0) cn,
                    COALESCE(SUM(identity_changes),0) ic, COALESCE(SUM(probes_ok),0) po,
                    COALESCE(SUM(probes_failed),0) pf, COALESCE(SUM(duplicate_unresolved),0) du
             FROM stats_hourly WHERE bucket_hour >= ?",
        )
        .bind(from_hour.unwrap_or(i64::MIN))
        .fetch_one(&self.pool)
        .await
        .map_err(se)?;
        let meta = self.stats_meta().await?;
        let m = |k: &str| meta.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        Ok(StatsTotals {
            bytes_in: u(r.get("bi")),
            bytes_out: u(r.get("bo")),
            connections: u(r.get("cn")),
            sessions: m(META_SESSIONS),
            engine_uptime_secs: m(META_UPTIME),
            identity_changes: u(r.get("ic")),
            probes_ok: u(r.get("po")),
            probes_failed: u(r.get("pf")),
            exit_ips_seen: 0,
            countries_seen: 0,
            asns_seen: 0,
            duplicate_unresolved: u(r.get("du")),
        })
    }

    /// (distinct exit IPs, distinct countries, distinct ASNs) since `from_hour` (None = lifetime).
    pub async fn stats_distinct(&self, from_hour: Option<i64>) -> Result<(u64, u64, u64)> {
        match from_hour {
            None => {
                let r = sqlx::query(
                    "SELECT (SELECT COUNT(*) FROM stats_country_totals) c, (SELECT COUNT(*) FROM stats_asn_totals) a",
                )
                .fetch_one(&self.pool)
                .await
                .map_err(se)?;
                let meta = self.stats_meta().await?;
                let ips = meta
                    .get(META_EXIT_COUNT)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                Ok((ips, u(r.get("c")), u(r.get("a"))))
            }
            Some(from) => {
                let r = sqlx::query(
                    "SELECT COUNT(DISTINCT ip) i, COUNT(DISTINCT country) c, COUNT(DISTINCT asn) a
                     FROM exit_ip_hourly WHERE bucket_hour >= ?",
                )
                .bind(from)
                .fetch_one(&self.pool)
                .await
                .map_err(se)?;
                Ok((u(r.get("i")), u(r.get("c")), u(r.get("a"))))
            }
        }
    }

    pub async fn stats_unattributed(&self) -> Result<(u64, u64, u64)> {
        let m = self.stats_meta().await?;
        let g = |k: &str| m.get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
        Ok((g(META_UNATTR_IN), g(META_UNATTR_OUT), g(META_UNATTR_CONN)))
    }

    pub async fn stats_network_info(&self) -> Result<NetworkInfo> {
        let v: Option<String> = sqlx::query_scalar("SELECT value FROM stats_meta WHERE key = ?")
            .bind(META_NETWORK)
            .fetch_optional(&self.pool)
            .await
            .map_err(se)?;
        let Some(v) = v.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) else {
            return Ok(NetworkInfo::default());
        };
        let g = |k: &str| v.get(k).and_then(|x| x.as_u64());
        Ok(NetworkInfo {
            relays_known: g("relays_known"),
            exit_relays_known: g("exit_relays_known"),
            exit_countries_known: g("exit_countries_known"),
            taken_at: v.get("taken_at").and_then(|x| x.as_i64()),
        })
    }

    pub async fn stats_since(&self) -> Result<Option<i64>> {
        let v: Option<String> = sqlx::query_scalar("SELECT value FROM stats_meta WHERE key = ?")
            .bind(META_SINCE)
            .fetch_optional(&self.pool)
            .await
            .map_err(se)?;
        Ok(v.and_then(|s| s.parse().ok()))
    }

    /// Time series since `from_hour`, oldest first (only buckets that have data).
    pub async fn stats_series(&self, from_hour: i64, b: SeriesBucket) -> Result<Vec<SeriesRow>> {
        let sql = match b {
            SeriesBucket::Fixed { .. } => {
                "SELECT (bucket_hour + ?1) / ?2 * ?2 - ?1 AS hr, SUM(bytes_in) bi, SUM(bytes_out) bo,
                        SUM(connections) cn, SUM(identity_changes) ic, SUM(new_exit_ips) ne
                 FROM stats_hourly WHERE bucket_hour >= ?3 GROUP BY hr ORDER BY hr LIMIT 5000"
            }
            SeriesBucket::Month => {
                "SELECT CAST(strftime('%s', strftime('%Y-%m-01', bucket_hour * 3600, 'unixepoch')) AS INTEGER) / 3600 AS hr,
                        SUM(bytes_in) bi, SUM(bytes_out) bo, SUM(connections) cn, SUM(identity_changes) ic,
                        SUM(new_exit_ips) ne
                 FROM stats_hourly WHERE bucket_hour >= ?3 + 0 * ?1 + 0 * ?2 GROUP BY hr ORDER BY hr LIMIT 5000"
            }
        };
        let (shift, hours) = match b {
            SeriesBucket::Fixed { hours, shift_hours } => (shift_hours, hours.max(1)),
            SeriesBucket::Month => (0, 1),
        };
        let rows = sqlx::query(sql)
            .bind(shift)
            .bind(hours)
            .bind(from_hour)
            .fetch_all(&self.pool)
            .await
            .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| SeriesRow {
                ts: r.get::<i64, _>("hr") * 3600,
                bytes_in: u(r.get("bi")),
                bytes_out: u(r.get("bo")),
                connections: u(r.get("cn")),
                identity_changes: u(r.get("ic")),
                new_exit_ips: u(r.get("ne")),
            })
            .collect())
    }

    /// Top exit IPs; with `from_hour` the traffic/uses are those within the range.
    pub async fn stats_top_exits(
        &self,
        from_hour: Option<i64>,
        sort: ExitSort,
        limit: u32,
    ) -> Result<Vec<ExitIpStat>> {
        let limit = i64::from(limit.clamp(1, 1000));
        let rows = match from_hour {
            None => {
                macro_rules! mk {
                    ($all:literal, $rng:literal, $out:literal) => {
                        sqlx::query(concat!(
                            "SELECT ",
                            exit_cols!(),
                            " FROM exit_ip_stats ORDER BY ",
                            $all,
                            " LIMIT ?"
                        ))
                    };
                }
                by_sort!(sort, mk)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(se)?
            }
            Some(from) => {
                macro_rules! mk {
                    ($all:literal, $rng:literal, $out:literal) => {
                        sqlx::query(concat!(
                            "SELECT x.ip AS ip, s.country AS country, s.asn AS asn, s.asn_org AS asn_org,
                                    s.city AS city, s.first_seen AS first_seen, s.last_seen AS last_seen,
                                    x.times_used AS times_used, x.seconds_used AS seconds_used,
                                    x.bytes_in AS bytes_in, x.bytes_out AS bytes_out, x.connections AS connections
                             FROM (SELECT ip, SUM(times_used) AS times_used, SUM(seconds_used) AS seconds_used,
                                          SUM(bytes_in) AS bytes_in, SUM(bytes_out) AS bytes_out,
                                          SUM(connections) AS connections
                                   FROM exit_ip_hourly WHERE bucket_hour >= ? GROUP BY ip ORDER BY ",
                            $rng,
                            " LIMIT ?) x JOIN exit_ip_stats s ON s.ip = x.ip ORDER BY ",
                            $out
                        ))
                    };
                }
                by_sort!(sort, mk)
                    .bind(from)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(se)?
            }
        };
        Ok(rows.iter().filter_map(exit_from_row).collect())
    }

    /// Paginated table of all exit IPs. Returns (page, total matching).
    pub async fn stats_exit_page(
        &self,
        sort: ExitSort,
        limit: u32,
        offset: u32,
        search: Option<&str>,
    ) -> Result<(Vec<ExitIpStat>, u64)> {
        let limit = i64::from(limit.clamp(1, 1000));
        let s = Search::new(search.unwrap_or(""));
        if !s.active {
            macro_rules! mk {
                ($all:literal, $rng:literal, $out:literal) => {
                    sqlx::query(concat!(
                        "SELECT ",
                        exit_cols!(),
                        " FROM exit_ip_stats ORDER BY ",
                        $all,
                        " LIMIT ? OFFSET ?"
                    ))
                };
            }
            let rows = by_sort!(sort, mk)
                .bind(limit)
                .bind(i64::from(offset))
                .fetch_all(&self.pool)
                .await
                .map_err(se)?;
            let meta = self.stats_meta().await?;
            let total = meta
                .get(META_EXIT_COUNT)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            return Ok((rows.iter().filter_map(exit_from_row).collect(), total));
        }
        macro_rules! where_clause {
            () => {
                "WHERE ((ip >= ?1 AND ip < ?2) OR country = ?3 OR asn = ?4 OR asn_org LIKE ?5 ESCAPE '\\')"
            };
        }
        macro_rules! mk {
            ($all:literal, $rng:literal, $out:literal) => {
                sqlx::query(concat!(
                    "SELECT ",
                    exit_cols!(),
                    " FROM exit_ip_stats ",
                    where_clause!(),
                    " ORDER BY ",
                    $all,
                    " LIMIT ?6 OFFSET ?7"
                ))
            };
        }
        let rows = by_sort!(sort, mk)
            .bind(&s.ip_lo)
            .bind(&s.ip_hi)
            .bind(&s.country)
            .bind(s.asn)
            .bind(&s.org_like)
            .bind(limit)
            .bind(i64::from(offset))
            .fetch_all(&self.pool)
            .await
            .map_err(se)?;
        let total: i64 = sqlx::query_scalar(concat!(
            "SELECT COUNT(*) FROM exit_ip_stats ",
            where_clause!()
        ))
        .bind(&s.ip_lo)
        .bind(&s.ip_hi)
        .bind(&s.country)
        .bind(s.asn)
        .bind(&s.org_like)
        .fetch_one(&self.pool)
        .await
        .map_err(se)?;
        Ok((rows.iter().filter_map(exit_from_row).collect(), u(total)))
    }

    /// Keyset-paginated scan for exports (ordered by ip text).
    pub async fn stats_exit_chunk(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ExitIpStat>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            exit_cols!(),
            " FROM exit_ip_stats WHERE ip > ? ORDER BY ip LIMIT ?"
        ))
        .bind(after.unwrap_or(""))
        .bind(i64::from(limit.clamp(1, 10_000)))
        .fetch_all(&self.pool)
        .await
        .map_err(se)?;
        Ok(rows.iter().filter_map(exit_from_row).collect())
    }

    pub async fn stats_countries(&self, from_hour: Option<i64>) -> Result<Vec<CountryStat>> {
        let rows =
            match from_hour {
                None => {
                    sqlx::query(
                        "SELECT country, exit_ips ips, times_used tu, bytes_in bi, bytes_out bo
                 FROM stats_country_totals ORDER BY bytes_in + bytes_out DESC, country LIMIT 300",
                    )
                    .fetch_all(&self.pool)
                    .await
                }
                Some(from) => sqlx::query(
                    "SELECT country, COUNT(DISTINCT ip) ips, SUM(times_used) tu, SUM(bytes_in) bi, SUM(bytes_out) bo
                 FROM exit_ip_hourly WHERE bucket_hour >= ? AND country IS NOT NULL GROUP BY country
                 ORDER BY SUM(bytes_in + bytes_out) DESC, country LIMIT 300",
                )
                .bind(from)
                .fetch_all(&self.pool)
                .await,
            }
            .map_err(se)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                Some(CountryStat {
                    country: CountryCode::new(&r.get::<String, _>("country"))?,
                    exit_ips: u(r.get("ips")),
                    times_used: u(r.get("tu")),
                    bytes_in: u(r.get("bi")),
                    bytes_out: u(r.get("bo")),
                })
            })
            .collect())
    }

    pub async fn stats_asns(&self, from_hour: Option<i64>, limit: u32) -> Result<Vec<AsnStat>> {
        let limit = i64::from(limit.clamp(1, 500));
        let rows = match from_hour {
            None => sqlx::query(
                "SELECT asn, org, exit_ips ips, times_used tu, bytes_in bi, bytes_out bo
                 FROM stats_asn_totals ORDER BY bytes_in + bytes_out DESC, asn LIMIT ?",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await,
            Some(from) => sqlx::query(
                "SELECT g.asn AS asn, t.org AS org, g.ips AS ips, g.tu AS tu, g.bi AS bi, g.bo AS bo
                 FROM (SELECT asn, COUNT(DISTINCT ip) ips, SUM(times_used) tu, SUM(bytes_in) bi, SUM(bytes_out) bo
                       FROM exit_ip_hourly WHERE bucket_hour >= ? AND asn IS NOT NULL GROUP BY asn
                       ORDER BY SUM(bytes_in + bytes_out) DESC, asn LIMIT ?) g
                 LEFT JOIN stats_asn_totals t ON t.asn = g.asn
                 ORDER BY g.bi + g.bo DESC, g.asn",
            )
            .bind(from)
            .bind(limit)
            .fetch_all(&self.pool)
            .await,
        }
        .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| AsnStat {
                asn: r.get::<i64, _>("asn") as u32,
                org: r.get("org"),
                exit_ips: u(r.get("ips")),
                times_used: u(r.get("tu")),
                bytes_in: u(r.get("bi")),
                bytes_out: u(r.get("bo")),
            })
            .collect())
    }

    /// Latency histogram (bounds 350/800 ms) since unix day `from_day`.
    pub async fn stats_latency(&self, from_day: Option<i64>) -> Result<Histogram> {
        let rows = sqlx::query(
            "SELECT bin, SUM(count) n FROM stats_latency_bins WHERE bucket_day >= ? GROUP BY bin",
        )
        .bind(from_day.unwrap_or(i64::MIN))
        .fetch_all(&self.pool)
        .await
        .map_err(se)?;
        let mut counts = vec![0u64; 3];
        for r in &rows {
            let b = r.get::<i64, _>("bin");
            if (0..3).contains(&b) {
                counts[b as usize] = u(r.get("n"));
            }
        }
        Ok(Histogram {
            bounds: LATENCY_BOUNDS_MS.to_vec(),
            counts,
        })
    }

    /// 7 x 24 bytes (in+out), Monday = 0, in local time = UTC + `tz_offset_secs`.
    pub async fn stats_heatmap(
        &self,
        from_hour: Option<i64>,
        tz_offset_secs: i64,
    ) -> Result<Vec<Vec<u64>>> {
        let tz = tz_offset_secs.clamp(-14 * 3600, 14 * 3600);
        let rows = sqlx::query(
            "SELECT (((bucket_hour * 3600 + ?1 + 6048000000) / 86400) + 3) % 7 AS wd,
                    (((bucket_hour * 3600 + ?1 + 6048000000) % 86400) / 3600) AS hr,
                    SUM(bytes_in + bytes_out) AS b
             FROM stats_hourly WHERE bucket_hour >= ?2 GROUP BY wd, hr",
        )
        .bind(tz)
        .bind(from_hour.unwrap_or(i64::MIN / 2))
        .fetch_all(&self.pool)
        .await
        .map_err(se)?;
        let mut grid = vec![vec![0u64; 24]; 7];
        for r in &rows {
            let (wd, hr) = (r.get::<i64, _>("wd"), r.get::<i64, _>("hr"));
            if (0..7).contains(&wd) && (0..24).contains(&hr) {
                grid[wd as usize][hr as usize] = u(r.get("b"));
            }
        }
        Ok(grid)
    }

    pub async fn stats_top_endpoints(
        &self,
        from_hour: Option<i64>,
        limit: u32,
    ) -> Result<Vec<EndpointStat>> {
        let rows = sqlx::query(
            "SELECT e.id AS id, COALESCE(p.name, n.name, e.id) AS name, e.bi, e.bo, e.cn, e.ic FROM (
                SELECT endpoint_id AS id, SUM(bytes_in) bi, SUM(bytes_out) bo, SUM(connections) cn,
                       SUM(identity_changes) ic
                FROM stats_endpoint_hourly WHERE bucket_hour >= ? GROUP BY endpoint_id
                ORDER BY SUM(bytes_in + bytes_out) DESC, endpoint_id LIMIT ?) e
             LEFT JOIN proxies p ON p.id = e.id
             LEFT JOIN stats_endpoint_names n ON n.endpoint_id = e.id
             ORDER BY e.bi + e.bo DESC, e.id",
        )
        .bind(from_hour.unwrap_or(i64::MIN))
        .bind(i64::from(limit.clamp(1, 500)))
        .fetch_all(&self.pool)
        .await
        .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| EndpointStat {
                id: r.get("id"),
                name: r.get("name"),
                bytes_in: u(r.get("bi")),
                bytes_out: u(r.get("bo")),
                connections: u(r.get("cn")),
                identity_changes: u(r.get("ic")),
            })
            .collect())
    }

    /// All hourly rows (bounded by retention) for exports.
    pub async fn stats_hourly_rows(&self) -> Result<Vec<HourlyRow>> {
        let rows = sqlx::query("SELECT * FROM stats_hourly ORDER BY bucket_hour LIMIT 100000")
            .fetch_all(&self.pool)
            .await
            .map_err(se)?;
        Ok(rows
            .iter()
            .map(|r| HourlyRow {
                bucket_hour: r.get("bucket_hour"),
                bytes_in: u(r.get("bytes_in")),
                bytes_out: u(r.get("bytes_out")),
                connections: u(r.get("connections")),
                identity_changes: u(r.get("identity_changes")),
                new_exit_ips: u(r.get("new_exit_ips")),
                probes_ok: u(r.get("probes_ok")),
                probes_failed: u(r.get("probes_failed")),
                duplicate_unresolved: u(r.get("duplicate_unresolved")),
            })
            .collect())
    }
}

async fn meta_add(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    key: &str,
    n: u64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO stats_meta(key,value) VALUES(?1, CAST(?2 AS TEXT))
         ON CONFLICT(key) DO UPDATE SET value = CAST(CAST(value AS INTEGER) + ?2 AS TEXT)",
    )
    .bind(key)
    .bind(c(n))
    .execute(&mut **tx)
    .await
    .map_err(se)?;
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct RollDelta {
    ips: i64,
    times: i64,
    bin: i64,
    bout: i64,
}

struct RollState {
    country: Option<String>,
    asn: Option<i64>,
    asn_org: Option<String>,
    times: i64,
    bin: i64,
    bout: i64,
}

async fn roll_state(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    ip: &str,
) -> Result<Option<RollState>> {
    let r = sqlx::query(
        "SELECT country, asn, asn_org, times_used, bytes_in, bytes_out FROM exit_ip_stats WHERE ip = ?",
    )
    .bind(ip)
    .fetch_optional(&mut **tx)
    .await
    .map_err(se)?;
    Ok(r.map(|r| RollState {
        country: r.get("country"),
        asn: r.get("asn"),
        asn_org: r.get("asn_org"),
        times: r.get("times_used"),
        bin: r.get("bytes_in"),
        bout: r.get("bytes_out"),
    }))
}

fn roll_add(
    countries: &mut HashMap<String, RollDelta>,
    asns: &mut HashMap<i64, (Option<String>, RollDelta)>,
    st: &RollState,
    sign: i64,
) {
    let apply = |d: &mut RollDelta| {
        d.ips += sign;
        d.times += sign * st.times;
        d.bin += sign * st.bin;
        d.bout += sign * st.bout;
    };
    if let Some(c) = &st.country {
        apply(countries.entry(c.clone()).or_default());
    }
    if let Some(a) = st.asn {
        let e = asns.entry(a).or_default();
        if sign > 0 && st.asn_org.is_some() {
            e.0 = st.asn_org.clone();
        }
        apply(&mut e.1);
    }
}

async fn rebuild_rollups(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>) -> Result<()> {
    for sql in [
        "DELETE FROM stats_country_totals",
        "DELETE FROM stats_asn_totals",
        "INSERT INTO stats_country_totals(country,exit_ips,times_used,bytes_in,bytes_out)
         SELECT country, COUNT(*), SUM(times_used), SUM(bytes_in), SUM(bytes_out)
         FROM exit_ip_stats WHERE country IS NOT NULL GROUP BY country",
        "INSERT INTO stats_asn_totals(asn,org,exit_ips,times_used,bytes_in,bytes_out)
         SELECT asn, MAX(asn_org), COUNT(*), SUM(times_used), SUM(bytes_in), SUM(bytes_out)
         FROM exit_ip_stats WHERE asn IS NOT NULL GROUP BY asn",
    ] {
        sqlx::query(sql).execute(&mut **tx).await.map_err(se)?;
    }
    Ok(())
}
