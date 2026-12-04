//! Cirquora local IPC: wire protocol, bounded framing, server and client.
//!
//! See [`proto`] for the full command/event surface. Transport is a Unix domain socket
//! (0600, private directory, peer-credential check) or a Windows named pipe.

// No `unsafe` anywhere except the Windows pipe security-descriptor code in `transport::windows`
// (narrow, documented); on Unix the whole crate is unsafe-free.
#![cfg_attr(not(windows), forbid(unsafe_code))]
#![cfg_attr(windows, deny(unsafe_code))]

mod client;
mod error;
mod frame;
pub mod proto;
mod server;
mod transport;

pub use client::{ClientConfig, IpcClient};
pub use error::{ClientError, IpcError};
pub use frame::{encode_line, read_frame, FrameRead};
pub use proto::*;
pub use server::{Handler, IpcServer, ServerConfig, ServerStats};
pub use transport::{BoxIo, Endpoint, IpcIo, ServicePolicy};

/// SID string of the current Windows user (used for the pipe name and ACL hardening).
#[cfg(windows)]
pub use transport::windows::{current_user_sid, restrict_to_current_user};
