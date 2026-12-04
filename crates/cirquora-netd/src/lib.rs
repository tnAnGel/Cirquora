//! `cirquora-netd`: the privileged network helper of whole-system mode.
//!
//! * [`proto`]: wire protocol and plan/report types. [`validate`]: strict field validation.
//! * [`backend`]: the `NetBackend` contract (+ ORDER INVARIANT docs); [`engine`] enforces it.
//! * [`linux`], [`macos`], [`windows`]: OS backends (see `BACKENDS.md`); [`mock`]: test backend.
//! * [`server`], [`transport`], [`peer`], [`audit`], [`ratelimit`]: the privileged process.
//! * [`client`]: orchestrator-side client (itself a `NetBackend`). [`restore`]: daemonless restore.
//! * [`tunfd`] + [`datapipe`]: hand the TUN to the daemon (unix fd over `SCM_RIGHTS`; Windows packet channel over an
//!   authenticated data pipe). [`helper`]: the binary's logic (FAIL-CLOSED boot re-arm, exit codes, listeners).
//! * [`store`]: persisted plan with format/epoch/helper-version integrity (rollback and downgrade refusal).
//!
//! Safety rule of the whole project: nothing here may change routes/firewall/DNS of a developer machine
//! except through an explicit real run of a backend; tests use [`mock`] and `--dry-run`.

// `unsafe` is denied crate-wide and allowed only in narrowly scoped, documented modules:
// `transport::windows` + `windows::ffi` (SDDL/WFP/Wintun FFI), `tunfd` (Linux TUNSETIFF ioctl) and
// `macos::utun_sys` (utun control socket). SCM_RIGHTS itself uses rustix's safe API (no `unsafe`).
#![deny(unsafe_code)]

pub mod audit;
pub mod backend;
pub mod cidr;
pub mod client;
pub mod config;
pub mod datapipe;
pub mod engine;
pub mod error;
pub mod exec;
pub mod frame;
pub mod helper;
pub mod linux;
pub mod macos;
pub mod mock;
pub mod peer;
pub mod proto;
pub mod ratelimit;
pub mod restore;
pub mod server;
pub mod store;
pub mod transport;
pub mod tunfd;
pub mod validate;
pub mod windows;

pub use backend::{
    backend_for, backend_for_policy, backend_for_state, platform_backend,
    platform_backend_with_policy, platform_backend_with_state, BackendPolicy, NetBackend,
    OpOutcome, Platform, SharedBackend, UnsupportedBackend,
};
pub use cidr::{default_lan_ranges, Cidr};
pub use client::{ClientConfig, NetdClient};
pub use engine::{ConnectOutcome, DisconnectOptions, Engine, FlowError};
pub use error::{ErrorCode, NetdError, WireError};
pub use exec::{Cmd, CmdOutput, CommandRunner, OpCtx, ScriptedRunner};
pub use mock::MockBackend;
pub use proto::*;
pub use server::{NetdServer, ServerConfig};
pub use tunfd::{TunEndpoint, TunHandoff};
