//! Cirquora daemon library: the endpoint-pool [`Manager`] (embedded in-process by the desktop
//! shell, hosted by the `cirquora-daemon` binary in background mode) and its IPC adapter.
//!
//! Guarantees: the engine is shared (one Tor client); endpoints never connect directly (fail
//! closed when the engine is not Ready); all limits come from `AppSettings.limits`; shutdown is
//! ordered and bounded and releases every listening port.

#![forbid(unsafe_code)]

mod endpoint;
mod engine_factory;
pub mod fdlimit;
mod geoip;
mod handler;
#[cfg(feature = "http-api")]
pub mod http_api;
mod manager;
mod pool;
mod ports;
mod rotation;
mod secrets;
mod stats;
pub mod system;

pub use cirquora_stats::Unattributed as StatsUnattributed;
pub use engine_factory::{engine_compiled_in, make_engine, make_engine_with, EngineOptions};
pub use geoip::{GeoipConfig, GEOIP_ISOLATION_KEY};
pub use handler::IpcHandler;
pub use manager::{EnvSecrets, Manager, ManagerConfig, RecoveryOutcome, SecretResolver};
pub use ports::{port_free, suggest as suggest_port};
pub use rotation::{RotationTuning, NO_UNIQUE_EXIT};
#[cfg(feature = "keychain")]
pub use secrets::KeychainSecrets;
pub use secrets::{default_secrets, ChainSecrets, KEYCHAIN_SERVICE};
pub use stats::{StatsFeed, MAX_EXPORT_BYTES as STATS_MAX_EXPORT_BYTES};
pub use system::{SystemConnectOptions, SystemOptions};

pub use cirquora_ipc as ipc;
