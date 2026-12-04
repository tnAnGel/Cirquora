//! Statistics contract types.
//!
//! Everything here is a MEASURED, locally aggregated fact. Destinations (hosts, URLs, domains, client
//! addresses) are never recorded. "Used exit" attribution is documented in docs/statistics.md: bytes are
//! attributed to the exit IP an endpoint or lane had at the time of the last successful probe.

use crate::{CirquoraError, CountryCode, Result};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

pub const STATS_RETENTION_MIN_DAYS: u32 = 7;
pub const STATS_RETENTION_MAX_DAYS: u32 = 3650;
pub const STATS_RETENTION_DEFAULT_DAYS: u32 = 365;

/// User settings for statistics collection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsSettings {
    /// Collect statistics locally (default on; nothing ever leaves the machine).
    pub enabled: bool,
    pub retention_days: u32,
}

impl Default for StatsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_days: STATS_RETENTION_DEFAULT_DAYS,
        }
    }
}

impl StatsSettings {
    pub fn validate(&self) -> Result<()> {
        if !(STATS_RETENTION_MIN_DAYS..=STATS_RETENTION_MAX_DAYS).contains(&self.retention_days) {
            return Err(CirquoraError::InvalidConfig(format!(
                "stats retention_days must be {STATS_RETENTION_MIN_DAYS}-{STATS_RETENTION_MAX_DAYS}"
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsRange {
    Day,
    #[default]
    Week,
    Month,
    Year,
    All,
}

/// Overall counters since collection started (`since`), all measured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsTotals {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub sessions: u64,
    /// Seconds the Tor client was ready.
    pub engine_uptime_secs: u64,
    pub identity_changes: u64,
    pub probes_ok: u64,
    pub probes_failed: u64,
    /// Distinct exit IPs observed (by probes).
    pub exit_ips_seen: u64,
    pub countries_seen: u64,
    pub asns_seen: u64,
    /// Unique-exit rotations that ended with a duplicate left unresolved.
    pub duplicate_unresolved: u64,
}

/// Facts about the Tor network as seen by the engine's current consensus (not about our usage).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkInfo {
    pub relays_known: Option<u64>,
    pub exit_relays_known: Option<u64>,
    pub exit_countries_known: Option<u64>,
    /// Unix seconds when this snapshot was taken.
    pub taken_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsOverview {
    pub collecting: bool,
    /// Unix seconds when collection started (first record), if any.
    pub since: Option<i64>,
    pub totals: StatsTotals,
    pub network: NetworkInfo,
    /// Currently live exit IPs (endpoints + lanes), measured now.
    pub live_exit_ips: u32,
}

/// One Tor exit IP we have actually used (measured by probes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExitIpStat {
    pub ip: IpAddr,
    pub country: Option<CountryCode>,
    pub asn: Option<u32>,
    pub asn_org: Option<String>,
    pub city: Option<String>,
    pub first_seen: i64,
    pub last_seen: i64,
    /// How many times an endpoint/lane was assigned this exit (identity changes landing on it).
    pub times_used: u64,
    /// Seconds an endpoint/lane held this exit.
    pub seconds_used: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitSort {
    #[default]
    Traffic,
    TimesUsed,
    SecondsUsed,
    LastSeen,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CountryStat {
    pub country: CountryCode,
    pub exit_ips: u64,
    pub times_used: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AsnStat {
    pub asn: u32,
    pub org: Option<String>,
    pub exit_ips: u64,
    pub times_used: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// One bucket of the traffic time series.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimePoint {
    /// Bucket start, unix seconds.
    pub ts: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub identity_changes: u64,
    pub distinct_exits: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeSeries {
    pub range: StatsRange,
    /// Bucket size in seconds (hour or day or week depending on range).
    pub bucket_secs: u64,
    pub points: Vec<TimePoint>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Histogram {
    /// Upper bounds (inclusive) of each bin; the last bin is open-ended.
    pub bounds: Vec<u32>,
    pub counts: Vec<u64>,
}

/// Activity by weekday (0 = Monday) and hour of day (0..24), in the user's local time zone offset given by the UI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Heatmap {
    pub bytes: Vec<Vec<u64>>, // 7 x 24
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EndpointStat {
    pub id: String,
    pub name: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
    pub identity_changes: u64,
}

/// Everything the Statistics screen needs for a range, in one call (bounded sizes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsReport {
    pub range: StatsRange,
    pub overview: StatsOverview,
    pub series: TimeSeries,
    /// Top exit IPs (default 20) by the requested sort.
    pub top_exits: Vec<ExitIpStat>,
    pub countries: Vec<CountryStat>,
    pub asns: Vec<AsnStat>,
    pub latency: Histogram,
    pub heatmap: Heatmap,
    pub top_endpoints: Vec<EndpointStat>,
    /// Share of identity changes that ended on a UNIQUE exit (0..1) = 1 - duplicates/identity_changes, if measurable.
    pub uniqueness_success_rate: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_collect_with_one_year_retention() {
        let s = StatsSettings::default();
        assert!(s.enabled);
        assert_eq!(s.retention_days, 365);
        assert!(s.validate().is_ok());
    }

    #[test]
    fn retention_bounds() {
        for d in [0u32, 6, 3651] {
            assert!(StatsSettings {
                enabled: true,
                retention_days: d
            }
            .validate()
            .is_err());
        }
        assert!(StatsSettings {
            enabled: false,
            retention_days: 7
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn empty_json_gives_defaults() {
        let s: StatsSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, StatsSettings::default());
    }
}
