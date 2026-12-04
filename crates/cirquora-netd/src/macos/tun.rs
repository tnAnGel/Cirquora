//! The utun seam.
//!
//! A macOS `utun` device is created by connecting a `PF_SYSTEM`/`SYSPROTO_CONTROL` socket to the kernel control
//! `com.apple.net.utun_control` and it exists only while that file descriptor is open. That needs `unsafe`
//! (`ioctl(CTLIOCGINFO)`, `connect` with a `sockaddr_ctl`), which `cirquora-netd`'s library forbids
//! (`#![forbid(unsafe_code)]` in `lib.rs`). So the backend only depends on this trait; the helper BINARY
//! (not subject to the library's lint) registers an implementation with
//! [`MacosBackend::with_tun_provider`](super::MacosBackend::with_tun_provider). A reviewed draft of that
//! implementation is `src/macos/utun_sys.rs` (NOT compiled into the library; see docs/system-mode-macos.md).

use crate::error::{NetdError, Result};
use std::any::Any;

/// A created device. `keepalive` owns the control-socket file descriptor: dropping it destroys the
/// interface (and the kernel then removes its routes). The helper hands the descriptor to the unprivileged
/// daemon (SCM_RIGHTS) via `MacosBackend::take_tun_handle`.
pub struct TunHandle {
    pub name: String,
    pub keepalive: Box<dyn Any + Send>,
}

pub trait TunProvider: Send + Sync {
    /// Can this provider create devices?
    fn available(&self) -> bool;
    /// Create `utun<unit>` (kernel control unit `unit + 1`) and return it. Fails if the unit is taken.
    fn create(&self, unit: u32) -> Result<TunHandle>;
}

/// Default: no creation possible (adopting an existing device still works).
pub struct NoTunProvider;

impl TunProvider for NoTunProvider {
    fn available(&self) -> bool {
        false
    }
    fn create(&self, unit: u32) -> Result<TunHandle> {
        Err(NetdError::Unsupported(format!(
            "cannot create utun{unit}: no TunProvider is registered (the helper binary must provide one, \
             see docs/system-mode-macos.md)"
        )))
    }
}

/// `utun<N>` -> N.
pub fn utun_unit(name: &str) -> Option<u32> {
    let n = name.strip_prefix("utun")?;
    (!n.is_empty() && n.len() <= 5 && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| n.parse().ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unit_parse() {
        assert_eq!(utun_unit("utun9"), Some(9));
        assert_eq!(utun_unit("utun"), None);
        assert_eq!(utun_unit("utun1x"), None);
        assert_eq!(utun_unit("cirquora0"), None);
        assert!(NoTunProvider.create(9).is_err());
    }
}
