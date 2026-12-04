//! Cirquora core: shared domain models, configuration, validation and errors.
//!
//! Terminology (never interchange these in code, UI or docs):
//! * **Proxy endpoint** – a local listener (`ProxyConfig`) that speaks SOCKS5 / HTTP CONNECT.
//! * **Tor client** – the engine instance (`TorEngine`) shared by many endpoints.
//! * **Tor circuit / stream** – internal to the engine; an endpoint maps to an *isolation key*.
//! * **Exit relay / exit IP** – observed facts (`ExitInfo`), never promised unique per endpoint.

pub mod config;
pub mod error;
pub mod event;
pub mod geo;
pub mod ids;
pub mod proxy;
pub mod state;
pub mod stats;
pub mod system;
pub mod validate;

pub use config::*;
pub use error::{CirquoraError, Result};
pub use event::*;
pub use geo::*;
pub use ids::*;
pub use proxy::*;
pub use state::*;
pub use stats::*;
pub use system::*;

/// Current on-disk / export schema version for profiles and configuration.
pub const SCHEMA_VERSION: u32 = 1;
