//! The packet seam of the Windows TUN.
//!
//! Wintun's driver device is reachable only by SYSTEM/Administrators, so the helper (not the unprivileged
//! daemon) owns the adapter AND its ring-buffer session. The daemon's user-space stack therefore needs the helper
//! to hand it packets. `NetBackend` has no packet channel (contract gap, reported in
//! `docs/system-mode-windows.md`); this trait is the seam the server side plugs a transport into: a second
//! named pipe with the same DACL as the control pipe, frames = 2-byte little-endian length + one raw IP packet.

use crate::error::Result;
use std::time::Duration;

pub trait TunPort: Send + Sync {
    /// Receive one IP packet read from the TUN (an application sent it into the tunnel). `Ok(None)` on timeout.
    fn recv(&self, timeout: Duration) -> Result<Option<Vec<u8>>>;
    /// Inject one IP packet into the TUN (towards the applications).
    fn send(&self, packet: &[u8]) -> Result<()>;
}
