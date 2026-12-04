//! Small TTL cache for [`cirquora_core::NetworkInfo`] snapshots, shared by the engines.
//! Computing a snapshot walks the whole relay list, so it is done at most once per TTL and
//! all-`None` results (no consensus yet) are never cached.

use cirquora_core::NetworkInfo;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Minimum time a successful snapshot is reused.
pub const NETINFO_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct NetInfoCache {
    slot: Mutex<Option<(Instant, NetworkInfo)>>,
}

impl NetInfoCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The cached snapshot, if it is younger than `ttl`.
    pub fn fresh(&self, ttl: Duration) -> Option<NetworkInfo> {
        let g = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        g.as_ref()
            .filter(|(at, _)| at.elapsed() < ttl)
            .map(|(_, v)| v.clone())
    }

    /// Store a snapshot (unless it carries no facts) and hand it back.
    pub fn put(&self, info: NetworkInfo) -> NetworkInfo {
        if info.relays_known.is_some() {
            *self.slot.lock().unwrap_or_else(|p| p.into_inner()) =
                Some((Instant::now(), info.clone()));
        }
        info
    }

    pub fn clear(&self) {
        *self.slot.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

/// Current unix time in seconds for `taken_at`.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(n: u64) -> NetworkInfo {
        NetworkInfo {
            relays_known: Some(n),
            ..Default::default()
        }
    }

    #[test]
    fn caches_within_ttl_and_expires() {
        let c = NetInfoCache::new();
        assert!(c.fresh(NETINFO_TTL).is_none());
        c.put(info(5));
        assert_eq!(c.fresh(NETINFO_TTL).unwrap().relays_known, Some(5));
        assert!(c.fresh(Duration::ZERO).is_none());
        c.clear();
        assert!(c.fresh(NETINFO_TTL).is_none());
    }

    #[test]
    fn empty_snapshots_are_not_cached() {
        let c = NetInfoCache::new();
        c.put(NetworkInfo::default());
        assert!(c.fresh(NETINFO_TTL).is_none());
    }
}
