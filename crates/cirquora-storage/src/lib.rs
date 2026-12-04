//! Cirquora storage: SQLite persistence (config, groups, geo profiles, settings,
//! bounded activity log, aggregated traffic stats) plus versioned profile import/export.
//!
//! Guarantees: no traffic contents or secrets are ever stored or exported (only `secret_ref`
//! names); every write path validates through `cirquora_core::validate`; imports are atomic.
#![forbid(unsafe_code)]

mod activity;
mod db;
mod ids_fix;
mod paths;
mod profile;
mod redact;
mod repo;
mod stats_repo;
mod traffic;

#[cfg(test)]
mod tests;

pub use activity::{ActivityEntry, ActivityQuery};
pub use db::{RecoveryReport, Storage};
pub use ids_fix::IdRename;
pub use paths::{
    default_data_dir, default_db_path, ensure_data_dir, prepare_data_dir, resolve_user_path,
};
pub use profile::{
    migrate_profile, parse_profile, render_profile, ConflictKind, ImportConflict, ImportMode,
    ImportOptions, ImportReport, ProfileFormat,
};
pub use redact::redact;
pub use stats_repo::{
    EndpointHourlyDelta, ExitHourlyDelta, ExitUpsert, HourlyDelta, HourlyRow, PruneReport,
    SeriesBucket, SeriesRow, StatsBatch, StatsCaps, LATENCY_BOUNDS_MS, MAX_EXIT_HOURLY_ROWS,
    MAX_EXIT_IP_ROWS,
};
pub use traffic::{TrafficBucket, TrafficDelta};

use cirquora_core::CirquoraError;

pub(crate) fn se(e: sqlx::Error) -> CirquoraError {
    CirquoraError::Storage(e.to_string())
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
