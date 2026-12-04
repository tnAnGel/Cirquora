//! Local proxy server (SOCKS5 + HTTP CONNECT) on top of a `dyn TorEngine`.
//!
//! Security properties:
//! * Domain names are NEVER resolved locally; they are handed to the engine verbatim.
//! * No direct-connection fallback: every outbound stream comes from `TorEngine::connect`.
//! * Every buffer, queue, timeout and connection count is bounded.
//! * Non-loopback listeners require authentication.
#![forbid(unsafe_code)]

mod ctx;
mod http;
mod relay;
mod server;
mod socks5;
mod stats;
mod target;
mod throttle;

pub use server::{ConnLimits, ProxyServer};
pub use stats::ProxyStats;
pub use throttle::AuthThrottleConfig;
