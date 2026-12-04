//! Arti (pure-Rust Tor) backend for the Cirquora [`TorEngine`](cirquora_engine::TorEngine) contract.
//!
//! One [`ArtiEngine`] owns one `arti_client::TorClient`. Endpoints are separated by
//! per-[`IsolationKey`](cirquora_engine::IsolationKey) `IsolationToken`s (bounded map), never by
//! separate clients. See `docs/arti-backend-notes.md` for the researched capability matrix and
//! the (honest) geo limitations.
#![forbid(unsafe_code)]

mod config;
mod engine;
mod gate;
mod isolation;
mod policy;
mod status;

pub use cirquora_engine::probe::{parse_exit_ip, ProbeConfig, ProbeUrl};
pub use config::ArtiConfig;
pub use engine::ArtiEngine;
pub use isolation::IsolationMap;
pub use policy::{select_exit_country, ExitSelection};
pub use status::map_bootstrap;
