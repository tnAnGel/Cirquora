//! Statistics wiring: the daemon's single [`StatsFeed`] (a thin, clone-able wrapper over the
//! [`cirquora_stats::StatsRecorder`]) and the manager-level statistics API.
//!
//! Everything fed here is a MEASURED fact: exit IPs seen by probes
//! with their GeoIP fields, byte/connection deltas of the metrics aggregator, identity changes,
//! probe results, engine sessions and ready time. Destinations and client addresses never reach this
//! module: no method takes one.
//!
//! # Attribution rule
//! Traffic deltas are sampled from the endpoint counters (at most once per
//! `ManagerConfig::stats_traffic_interval`, and always right before the endpoint's exit changes or its
//! listener stops) and attributed by the recorder to the exit IP the endpoint had after its last
//! successful probe. Bytes of an endpoint that has no measured exit yet are counted in the totals and
//! reported as *unattributed* ([`cirquora_stats::StatsStore::unattributed`]); per-IP sums therefore
//! equal the global total minus exactly that amount.

use crate::manager::Manager;
use cirquora_core::{
    CirquoraError, ExitIpStat, ExitSort, NetworkInfo, Result, StatsOverview, StatsRange,
    StatsReport,
};
use cirquora_ipc::StatsExportFormat;
use cirquora_stats::{ExportFormat, StatsRecorder};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Largest export the daemon will build in memory (it must fit one IPC frame; the client accepts 64 MiB).
pub const MAX_EXPORT_BYTES: usize = 48 * 1024 * 1024;

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Clone-able, non-blocking recorder handle for everything that produces statistics: endpoints,
/// the engine watcher and (later) system-mode lanes, which use the source id `lane:N`.
///
/// Every method is a no-op while collection is disabled. Sources are endpoint ids or `lane:N`.
#[derive(Clone)]
pub struct StatsFeed {
    rec: StatsRecorder,
    dirty: Arc<AtomicBool>,
}

impl StatsFeed {
    pub(crate) fn new(rec: StatsRecorder) -> Self {
        Self {
            rec,
            dirty: Arc::new(AtomicBool::new(false)),
        }
    }

    fn touch(&self) {
        if self.rec.is_enabled() {
            self.dirty.store(true, Ordering::Relaxed);
        }
    }

    /// True (once) if anything was recorded since the last call.
    pub(crate) fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::Relaxed)
    }

    /// The underlying recorder (for [`cirquora_stats`] queries and tests).
    pub fn recorder(&self) -> &StatsRecorder {
        &self.rec
    }

    pub fn is_enabled(&self) -> bool {
        self.rec.is_enabled()
    }

    /// A probe measured `ip` as the current exit of `source`.
    #[allow(clippy::too_many_arguments)]
    pub fn exit_observed(
        &self,
        source: &str,
        ip: IpAddr,
        country: Option<&str>,
        asn: Option<u32>,
        asn_org: Option<&str>,
        city: Option<&str>,
        latency_ms: Option<u32>,
    ) {
        self.touch();
        self.rec.exit_observed(
            source,
            ip,
            country,
            asn,
            asn_org,
            city,
            latency_ms,
            now_secs(),
        );
    }

    /// The exit of `source` changed (rotation, "New IP", auto-rotation, unique-exit replacement or a
    /// natural circuit change seen by a probe).
    pub fn identity_changed(&self, source: &str, old_ip: Option<IpAddr>, new_ip: Option<IpAddr>) {
        self.touch();
        self.rec
            .identity_changed(source, old_ip, new_ip, now_secs());
    }

    /// Bytes/connections moved by `source` since the previous delta.
    pub fn traffic_delta(&self, source: &str, bytes_in: u64, bytes_out: u64, connections: u64) {
        self.touch();
        self.rec
            .traffic_delta(source, bytes_in, bytes_out, connections, now_secs());
    }

    pub fn probe(&self, ok: bool, latency_ms: Option<u32>) {
        self.touch();
        self.rec.probe(ok, latency_ms);
    }
    pub fn session_started(&self) {
        self.touch();
        self.rec.session_started();
    }
    pub fn engine_ready_secs(&self, secs: u64) {
        self.touch();
        self.rec.engine_ready_secs(secs);
    }
    pub fn duplicate_unresolved(&self) {
        self.touch();
        self.rec.duplicate_unresolved();
    }
    pub fn network_info(&self, info: NetworkInfo) {
        self.touch();
        self.rec.network_info(info);
    }
}

/// Clamp of the viewer's UTC offset (minutes): UTC-12:00 .. UTC+14:00.
pub fn tz_offset_secs(minutes: Option<i32>) -> Result<i64> {
    let m = minutes.unwrap_or(0);
    if !(-720..=840).contains(&m) {
        return Err(CirquoraError::InvalidConfig(
            "tz_offset_minutes must be -720..840".into(),
        ));
    }
    Ok(m as i64 * 60)
}

impl Manager {
    /// The recorder every source of statistics feeds (endpoints, engine, system-mode lanes with
    /// `lane:N` source ids). Cheap to clone; non-blocking; a no-op while collection is disabled.
    pub fn stats_recorder(&self) -> StatsFeed {
        self.inner.feed.clone()
    }

    /// Bring the recorder up to date: fold the endpoints' counters in (so bytes are attributed to the
    /// exit they were moved through) and write everything queued.
    pub async fn stats_sync(&self) {
        self.inner.stats_sync_now();
        self.inner.feed.rec.flush().await;
    }

    /// Everything the Statistics screen needs for `range` (`limit` top exit IPs, default 20).
    pub async fn stats_report(
        &self,
        range: StatsRange,
        sort: ExitSort,
        limit: Option<u32>,
        tz_offset_secs: i64,
    ) -> Result<StatsReport> {
        self.stats_sync().await;
        let mut r = self
            .inner
            .stats
            .store()
            .report_at(
                now_secs(),
                range,
                sort,
                limit.unwrap_or(20).clamp(1, 1000),
                tz_offset_secs,
            )
            .await?;
        r.overview.live_exit_ips = self.live_exit_ips();
        Ok(r)
    }

    pub async fn stats_overview(&self) -> Result<StatsOverview> {
        self.stats_sync().await;
        let mut o = self.inner.stats.store().overview().await?;
        o.live_exit_ips = self.live_exit_ips();
        Ok(o)
    }

    /// Distinct exit IPs held right now by serving endpoints (measured; the daemon's exit pool).
    fn live_exit_ips(&self) -> u32 {
        self.exit_pool_summary().0 as u32
    }

    /// One page of the exit-IP table and the number of rows matching `search`.
    pub async fn stats_exit_ips(
        &self,
        sort: ExitSort,
        limit: u32,
        offset: u32,
        search: Option<&str>,
    ) -> Result<(Vec<ExitIpStat>, u64)> {
        if search.is_some_and(|s| s.chars().count() > 128) {
            return Err(CirquoraError::InvalidConfig(
                "search text is limited to 128 characters".into(),
            ));
        }
        self.stats_sync().await;
        let search = search.map(str::trim).filter(|s| !s.is_empty());
        self.inner
            .stats
            .store()
            .exit_ips(sort, limit.clamp(1, 1000), offset, search)
            .await
    }

    /// Export the exit-IP statistics as JSON or CSV text.
    pub async fn stats_export(&self, format: StatsExportFormat) -> Result<String> {
        self.stats_sync().await;
        let fmt = match format {
            StatsExportFormat::Json => ExportFormat::Json,
            StatsExportFormat::Csv => ExportFormat::Csv,
        };
        let mut out: Vec<u8> = Vec::new();
        self.inner
            .stats
            .store()
            .export_with(fmt, |b| {
                if out.len() + b.len() > MAX_EXPORT_BYTES {
                    return Err(CirquoraError::LimitExceeded(
                        "the statistics export is too large for one response (48 MiB); \
                         use `stats exits --limit/--offset` to page through it"
                            .into(),
                    ));
                }
                out.extend_from_slice(b);
                Ok(())
            })
            .await?;
        String::from_utf8(out).map_err(|e| CirquoraError::Io(e.to_string()))
    }

    /// Bytes/connections that were counted but could not be attributed to any exit IP.
    pub async fn stats_unattributed(&self) -> Result<cirquora_stats::Unattributed> {
        self.stats_sync().await;
        self.inner.stats.store().unattributed().await
    }

    /// Delete all statistics (collection continues if enabled).
    pub async fn stats_reset(&self) -> Result<()> {
        self.stats_sync().await;
        self.inner.stats.store().reset().await?;
        self.inner.feed.touch();
        Ok(())
    }
}
