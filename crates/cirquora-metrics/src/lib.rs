//! Cirquora metrics: lock-free counters, snapshot builder, coalescing publisher, rate window,
//! bounded activity log and secret redaction.

#![forbid(unsafe_code)]

pub mod activity;
pub mod publisher;
pub mod rate;
pub mod redact;
pub mod registry;

pub use activity::{ActivityFilter, ActivityLog};
pub use publisher::{spawn_publisher, Coalescer, EndpointRate, PublisherConfig, StatusBatch};
pub use rate::{RateTracker, TrafficRate};
pub use redact::redact;
pub use registry::{
    ChangeStamp, ConnGuard, CounterSnapshot, EndpointMetrics, GlobalStats, MetricsRegistry,
    Snapshot,
};
