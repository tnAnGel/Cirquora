//! Read side: report, overview, exit table, reset, size.

use cirquora_core::{
    ExitIpStat, ExitSort, Result, StatsOverview, StatsRange, StatsReport, StatsTotals, TimePoint,
    TimeSeries,
};
use cirquora_storage::{SeriesBucket, SeriesRow, Storage};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Shared between the recorder (writer) and the store (reader).
#[derive(Default)]
pub(crate) struct Shared {
    pub enabled: AtomicBool,
    pub live_ips: AtomicU32,
}

#[derive(Clone)]
pub struct StatsStore {
    storage: Storage,
    shared: Arc<Shared>,
}

const WEEK_SHIFT_HOURS: i64 = 72; // epoch day 0 is a Thursday; weeks start on Monday

/// Bucketing and first hour for a range at `now_hour`. `None` start = everything.
fn plan(range: StatsRange, now_hour: i64) -> (Option<i64>, SeriesBucket) {
    match range {
        StatsRange::Day => (
            Some(now_hour - 23),
            SeriesBucket::Fixed {
                hours: 1,
                shift_hours: 0,
            },
        ),
        StatsRange::Week => (
            Some(now_hour - 167),
            SeriesBucket::Fixed {
                hours: 6,
                shift_hours: 0,
            },
        ),
        StatsRange::Month => (
            Some(now_hour.div_euclid(24) * 24 - 29 * 24),
            SeriesBucket::Fixed {
                hours: 24,
                shift_hours: 0,
            },
        ),
        StatsRange::Year => {
            let ws = (now_hour + WEEK_SHIFT_HOURS).div_euclid(168) * 168 - WEEK_SHIFT_HOURS;
            (
                Some(ws - 51 * 168),
                SeriesBucket::Fixed {
                    hours: 168,
                    shift_hours: WEEK_SHIFT_HOURS,
                },
            )
        }
        StatsRange::All => (None, SeriesBucket::Month),
    }
}

fn point(r: &SeriesRow) -> TimePoint {
    TimePoint {
        ts: r.ts,
        bytes_in: r.bytes_in,
        bytes_out: r.bytes_out,
        connections: r.connections,
        identity_changes: r.identity_changes,
        distinct_exits: r.new_exit_ips.min(u64::from(u32::MAX)) as u32,
    }
}

impl StatsStore {
    /// A store over `storage` with no recorder attached (reads only; "live" is 0).
    pub fn new(storage: Storage) -> Self {
        Self::with_shared(storage, Arc::new(Shared::default()))
    }

    pub(crate) fn with_shared(storage: Storage, shared: Arc<Shared>) -> Self {
        Self { storage, shared }
    }

    pub(crate) fn storage(&self) -> &Storage {
        &self.storage
    }

    /// Lifetime overview ("since collection started").
    pub async fn overview(&self) -> Result<StatsOverview> {
        self.overview_scoped(None).await
    }

    async fn overview_scoped(&self, from_hour: Option<i64>) -> Result<StatsOverview> {
        let s = &self.storage;
        let (totals, distinct, since, network) = tokio::try_join!(
            s.stats_totals(from_hour),
            s.stats_distinct(from_hour),
            s.stats_since(),
            s.stats_network_info(),
        )?;
        let (ips, countries, asns) = distinct;
        let mut totals: StatsTotals = totals;
        if from_hour.is_some() {
            // sessions / uptime stay lifetime scalars (already filled by stats_totals).
        }
        totals.exit_ips_seen = ips;
        totals.countries_seen = countries;
        totals.asns_seen = asns;
        Ok(StatsOverview {
            collecting: self.shared.enabled.load(Ordering::Relaxed),
            since,
            totals,
            network,
            live_exit_ips: self.shared.live_ips.load(Ordering::Relaxed),
        })
    }

    /// Everything the screen needs (UTC heatmap).
    pub async fn report(
        &self,
        range: StatsRange,
        sort: ExitSort,
        limit: u32,
    ) -> Result<StatsReport> {
        self.report_at(now_secs(), range, sort, limit, 0).await
    }

    /// `report` with an explicit clock and the viewer's UTC offset (seconds) for the heatmap.
    pub async fn report_at(
        &self,
        now: i64,
        range: StatsRange,
        sort: ExitSort,
        limit: u32,
        tz_offset_secs: i64,
    ) -> Result<StatsReport> {
        let now_hour = now.div_euclid(3600);
        let (from, bucket) = plan(range, now_hour);
        let s = &self.storage;
        let limit = limit.clamp(1, 1000);
        let (overview, rows, top_exits, countries, asns, latency, heat, endpoints) = tokio::try_join!(
            self.overview_scoped(from),
            s.stats_series(from.unwrap_or(i64::MIN / 4), bucket),
            s.stats_top_exits(from, sort, limit),
            s.stats_countries(from),
            s.stats_asns(from, 100),
            s.stats_latency(from.map(|h| h.div_euclid(24))),
            s.stats_heatmap(from, tz_offset_secs),
            s.stats_top_endpoints(from, 20),
        )?;

        let (bucket_secs, points) = match bucket {
            SeriesBucket::Fixed { hours, shift_hours } => {
                let step = hours;
                let start_of = |h: i64| (h + shift_hours).div_euclid(step) * step - shift_hours;
                let by_ts: HashMap<i64, &SeriesRow> = rows.iter().map(|r| (r.ts, r)).collect();
                let mut pts = Vec::new();
                let mut h = start_of(from.unwrap_or(now_hour));
                let last = start_of(now_hour);
                while h <= last {
                    pts.push(match by_ts.get(&(h * 3600)) {
                        Some(r) => point(r),
                        None => TimePoint {
                            ts: h * 3600,
                            ..Default::default()
                        },
                    });
                    h += step;
                }
                ((step * 3600) as u64, pts)
            }
            SeriesBucket::Month => (30 * 86_400, rows.iter().map(point).collect()),
        };

        let t = &overview.totals;
        let uniq = (t.identity_changes > 0).then(|| {
            (1.0 - t.duplicate_unresolved as f64 / t.identity_changes as f64).clamp(0.0, 1.0) as f32
        });
        Ok(StatsReport {
            range,
            overview,
            series: TimeSeries {
                range,
                bucket_secs,
                points,
            },
            top_exits,
            countries,
            asns,
            latency,
            heatmap: cirquora_core::Heatmap { bytes: heat },
            top_endpoints: endpoints,
            uniqueness_success_rate: uniq,
        })
    }

    /// Paginated exit-IP table. Returns (rows, total matching `search`).
    pub async fn exit_ips(
        &self,
        sort: ExitSort,
        limit: u32,
        offset: u32,
        search: Option<&str>,
    ) -> Result<(Vec<ExitIpStat>, u64)> {
        self.storage
            .stats_exit_page(sort, limit, offset, search)
            .await
    }

    /// Bytes/connections that could not be attributed to any exit IP (reported honestly).
    pub async fn unattributed(&self) -> Result<Unattributed> {
        let (bytes_in, bytes_out, connections) = self.storage.stats_unattributed().await?;
        Ok(Unattributed {
            bytes_in,
            bytes_out,
            connections,
        })
    }

    /// Delete all statistics.
    pub async fn reset(&self) -> Result<()> {
        self.storage.stats_reset().await
    }

    /// Approximate on-disk size of the statistics tables, bytes.
    pub async fn db_size(&self) -> Result<u64> {
        self.storage.stats_db_bytes().await
    }
}

/// Traffic that was observed while the source had no known exit IP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Unattributed {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub connections: u64,
}
