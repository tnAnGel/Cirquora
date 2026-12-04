//! Cirquora statistics: batched, privacy-preserving recording plus bounded report queries
//!.
//!
//! # What is (and is not) recorded
//! Only MEASURED facts: Tor exit IPs seen by probes (with country/ASN/city from the local GeoIP
//! database), byte and connection counts, identity-change events, probe results and latency tiers,
//! session/uptime counters. **Destinations (hosts, URLs, domains, destination IPs), client addresses and
//! traffic contents are not accepted by any API here and have no column in the schema.**
//!
//! # Wiring (done by the daemon, not here)
//! ```ignore
//! let stats = Stats::start(storage, StatsSettings::default(), StatsConfig::default());
//! let rec = stats.recorder();            // cheap Clone, hand to the data plane / health / manager
//! rec.exit_observed("ep-1", ip, Some(country), Some(asn), Some(org), None, Some(420), ts);
//! rec.traffic_delta("ep-1", bytes_in, bytes_out, 1, ts);
//! let report = stats.store().report(StatsRange::Week, ExitSort::Traffic, 20).await?;
//! stats.set_settings(new_settings)?;     // live: toggles collection, changes retention
//! stats.shutdown().await;                // flushes pending events
//! ```
//!
//! # Recorder inputs (all non-blocking)
//! Every method is `&self`, synchronous and never blocks: events go through a bounded channel with
//! `try_send`; when it is full the event is dropped and counted ([`StatsRecorder::dropped`]).
//! When collection is disabled the inputs are discarded without being queued.
//!
//! * [`StatsRecorder::exit_observed`]: a successful probe identified `source`'s (endpoint or lane id)
//!   current exit. Upserts the exit IP row (geo fields, `last_seen`); if the source held a different exit
//!   before, `times_used += 1`; if it held the same one, `seconds_used` grows by the time since the previous
//!   observation (gaps over 1 h are capped). `latency_ms` is kept as the IP's last latency only; the
//!   latency histogram is fed by [`StatsRecorder::probe`].
//! * [`StatsRecorder::identity_changed`]: counts an identity change for the source (hourly + endpoint),
//!   and moves the source's attribution to `new_ip` (or to "unknown" when `None`). `old_ip` is
//!   informational. When `new_ip` is known and different, the landing counts as a use of that IP.
//! * [`StatsRecorder::traffic_delta`]: bytes/connections of `source`. Always counted globally and per
//!   source; additionally attributed to the source's CURRENT exit IP ("approximately the last
//!   measured exit"). With no known exit, the bytes go to the honest *unattributed* counters
//!   ([`StatsStore::unattributed`]), so per-IP sums can be lower than the total by exactly that amount.
//! * [`StatsRecorder::probe`], [`session_started`](StatsRecorder::session_started),
//!   [`engine_ready_secs`](StatsRecorder::engine_ready_secs),
//!   [`duplicate_unresolved`](StatsRecorder::duplicate_unresolved),
//!   [`network_info`](StatsRecorder::network_info): scalar counters.
//!
//! A background writer aggregates events in memory and writes one SQLite transaction per flush
//! (every 5 s or 500 events, configurable), flushes on [`Stats::shutdown`], and prunes by retention
//! at start and every 24 h. Hard row caps (2 M exit IPs, 5 M per-IP-hour rows) bound the database
//! regardless of retention.
//!
//! # Queries ([`StatsStore`])
//! * [`StatsStore::report`] / [`report_at`](StatsStore::report_at): everything for the screen in one call.
//!   Series buckets: Day = hourly (24), Week = 6 h (28), Month = daily (30), Year = weekly (52, Monday
//!   start), All = calendar months (UTC). Empty buckets are zero-filled except for All. `TimePoint.
//!   distinct_exits` is the number of exit IPs first seen in that bucket ("new IPs found"). The report's
//!   `overview.totals` are scoped to the range for traffic/probe/identity counters and distinct counts,
//!   lifetime for `sessions` and `engine_uptime_secs`. `uniqueness_success_rate` is
//!   `1 - duplicate_unresolved / identity_changes` within the range (`None` with no identity changes).
//!   Latency bins: `bounds = [350, 800]` and three counts (<=350, <=800, slower). The heatmap is derived
//!   from hourly rows with the caller's time-zone offset.
//! * [`StatsStore::overview`], [`StatsStore::exit_ips`] (index-backed, paginated, searchable by IP prefix,
//!   country code, ASN or organization), [`StatsStore::export`] (JSON/CSV, streamed in chunks),
//!   [`StatsStore::reset`], [`StatsStore::db_size`].
#![forbid(unsafe_code)]

mod export;
mod recorder;
mod store;

pub use export::ExportFormat;
pub use recorder::{Stats, StatsConfig, StatsRecorder};
pub use store::{StatsStore, Unattributed};

pub use cirquora_core::{
    AsnStat, CountryStat, EndpointStat, ExitIpStat, ExitSort, Histogram, NetworkInfo,
    StatsOverview, StatsRange, StatsReport, StatsSettings, StatsTotals, TimePoint, TimeSeries,
};

#[cfg(test)]
mod tests;
