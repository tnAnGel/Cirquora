//! C Tor backend for the Cirquora [`TorEngine`](cirquora_engine::TorEngine) contract.
//!
//! One [`CTorEngine`] owns ONE managed `tor` child process (never one per endpoint) that is
//! driven through its control port. See `docs/ctor-backend-notes.md` for the capability matrix
//! and honest limits.
//!
//! # Design
//!
//! * **Process**: generated torrc (`ClientOnly 1`, `SocksPort 127.0.0.1:0 IsolateSOCKSAuth`,
//!   `ControlPort 127.0.0.1:0` with cookie auth, no `ExitPolicy`/relay options). Spawned without a
//!   shell from a validated binary (config -> `CIRQUORA_TOR_BIN` -> `PATH`), empty environment,
//!   `TAKEOWNERSHIP` so tor dies with us. Shutdown is `SIGNAL SHUTDOWN`, then kill after a
//!   deadline, always reaped. A crash flips the engine to `Failed` (restart = call `start`).
//! * **Control**: SAFECOOKIE (authenticates tor to us as well). Bootstrap progress comes from
//!   `GETINFO status/bootstrap-phase` and `STATUS_CLIENT` events; `Ready` only at 100 %.
//! * **Per-endpoint exit selection** (the interesting decision): C Tor's `ExitNodes` /
//!   `StrictNodes` are process-global and SocksPorts have no per-port exit option. Options
//!   considered:
//!   1. *Global SETCONF per stream*: racy, would give concurrent endpoints each other's policy.
//!   2. *One tor per policy*: ruled out (no process per endpoint).
//!   3. *`__LeaveStreamsUnattached` + control-port attach* (**chosen**): streams carry a
//!      per-identity SOCKS username; [`attach`] builds one circuit per identity under a build
//!      lock (`SETCONF` + `EXTENDCIRCUIT 0`, Tor still chooses the path), verifies the real exit
//!      country of strict policies, and `ATTACHSTREAM`s. Identities never share circuits.
//!      Foreign local clients of the SocksPort are rejected (unknown username).
//! * **Isolation / rotation**: identity = `IsolationKey::seed(generation)` + canonical policy,
//!   hashed with a per-engine salt. `rotate_isolation` bumps the generation (new identity, new
//!   circuit, old circuit retired if unused). `refresh_circuits` = `SIGNAL NEWNYM` + dropping all
//!   cached circuits.
//! * **DNS**: domains go out as SOCKS5 ATYP 3 (socks5h): the exit resolves them.
#![forbid(unsafe_code)]

pub mod attach;
pub mod auth;
pub mod bootstrap;
mod config;
pub mod control;
pub mod discover;
mod engine;
pub mod netinfo;
pub use cirquora_engine::probe::{ProbeConfig, ProbeUrl};
pub mod process;
pub mod proto;
pub mod relays;
pub mod socks;
pub mod torrc;

#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod testkit;

pub use config::CTorConfig;
pub use engine::{map_socks_error, CTorEngine};
