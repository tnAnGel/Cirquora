use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Point-in-time snapshot for the metrics layer.
///
/// `bytes_out` = payload client -> Tor (upload); `bytes_in` = payload Tor -> client (download).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyStats {
    pub active_connections: u64,
    pub total_accepted: u64,
    pub rejected_over_limit: u64,
    pub handshake_failures: u64,
    pub connect_failures: u64,
    /// Requests refused because the target was loopback/private/local (defense in depth).
    pub blocked_targets: u64,
    /// Connections refused or delayed by listener-auth failure throttling.
    pub auth_throttled: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

#[derive(Default)]
pub(crate) struct Counters {
    pub active: AtomicU64,
    pub accepted: AtomicU64,
    pub rejected: AtomicU64,
    pub handshake_failures: AtomicU64,
    pub connect_failures: AtomicU64,
    pub blocked_targets: AtomicU64,
    pub auth_throttled: AtomicU64,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
}

impl Counters {
    pub fn snapshot(&self) -> ProxyStats {
        ProxyStats {
            active_connections: self.active.load(Relaxed),
            total_accepted: self.accepted.load(Relaxed),
            rejected_over_limit: self.rejected.load(Relaxed),
            handshake_failures: self.handshake_failures.load(Relaxed),
            connect_failures: self.connect_failures.load(Relaxed),
            blocked_targets: self.blocked_targets.load(Relaxed),
            auth_throttled: self.auth_throttled.load(Relaxed),
            bytes_in: self.bytes_in.load(Relaxed),
            bytes_out: self.bytes_out.load(Relaxed),
        }
    }
}
