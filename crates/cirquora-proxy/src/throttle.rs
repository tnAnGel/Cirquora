//! Failed-authentication throttling for listeners that require credentials.
//!
//! Per peer IP: every failure adds an exponentially growing delay before the failure reply
//! (slows online guessing), and after `max_failures` failures inside `window` a non-loopback
//! peer is locked out for `lockout`. Loopback peers are only delayed, never locked out: every
//! local process shares `127.0.0.1`, so a lockout would let one process deny service to the owner.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Tunables, part of [`crate::ConnLimits`].
#[derive(Clone, Copy, Debug)]
pub struct AuthThrottleConfig {
    /// Failures inside `window` that trigger a lockout (non-loopback peers only). 0 disables.
    pub max_failures: u32,
    pub window: Duration,
    pub lockout: Duration,
    /// Delay after the first failure; doubles per further failure up to `max_delay`.
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for AuthThrottleConfig {
    fn default() -> Self {
        Self {
            max_failures: 10,
            window: Duration::from_secs(60),
            lockout: Duration::from_secs(60),
            base_delay: Duration::from_millis(50),
            max_delay: Duration::from_secs(2),
        }
    }
}

struct Entry {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

pub(crate) struct AuthThrottle {
    cfg: AuthThrottleConfig,
    map: Mutex<HashMap<IpAddr, Entry>>,
}

const MAX_TRACKED: usize = 4096;

/// Normalize a peer address into its throttle identity: IPv4-mapped IPv6 collapses to the IPv4
/// address, other IPv6 collapses to its /64 (one subscriber typically controls a whole /64, so a
/// per-address key is trivially bypassed). Loopback stays loopback.
pub(crate) fn client_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return IpAddr::V4(v4);
            }
            if v6.is_loopback() {
                return ip;
            }
            let mut o = v6.octets();
            o[8..].fill(0);
            IpAddr::V6(Ipv6Addr::from(o))
        }
    }
}

impl AuthThrottle {
    pub fn new(cfg: AuthThrottleConfig) -> Self {
        Self {
            cfg,
            map: Mutex::new(HashMap::new()),
        }
    }

    /// True when `ip` is currently locked out.
    pub fn is_locked(&self, ip: IpAddr) -> bool {
        let ip = client_key(ip);
        let now = Instant::now();
        let m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        m.get(&ip)
            .and_then(|e| e.locked_until)
            .is_some_and(|t| t > now)
    }

    /// Record a failure; returns the delay to apply before answering.
    pub fn record_failure(&self, ip: IpAddr) -> Duration {
        let ip = client_key(ip);
        let now = Instant::now();
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() >= MAX_TRACKED && !m.contains_key(&ip) {
            let win = self.cfg.window;
            m.retain(|_, e| {
                e.locked_until.is_some_and(|t| t > now) || now.duration_since(e.window_start) < win
            });
            if m.len() >= MAX_TRACKED {
                // Still full of live entries: shed the oldest windows.
                // Locked entries are never shed (a flood of fresh keys must not lift a lockout).
                let mut v: Vec<(IpAddr, Instant)> = m
                    .iter()
                    .filter(|(_, e)| !e.locked_until.is_some_and(|t| t > now))
                    .map(|(k, e)| (*k, e.window_start))
                    .collect();
                v.sort_by_key(|x| x.1);
                for (k, _) in v.into_iter().take(MAX_TRACKED / 4) {
                    m.remove(&k);
                }
            }
        }
        let e = m.entry(ip).or_insert(Entry {
            failures: 0,
            window_start: now,
            locked_until: None,
        });
        if now.duration_since(e.window_start) >= self.cfg.window {
            e.failures = 0;
            e.window_start = now;
        }
        e.failures = e.failures.saturating_add(1);
        if self.cfg.max_failures > 0 && e.failures >= self.cfg.max_failures && !ip.is_loopback() {
            e.locked_until = Some(now + self.cfg.lockout);
        }
        let shift = (e.failures - 1).min(16);
        self.cfg
            .base_delay
            .saturating_mul(1u32 << shift)
            .min(self.cfg.max_delay)
    }

    pub fn record_success(&self, ip: IpAddr) {
        let ip = client_key(ip);
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        m.remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AuthThrottleConfig {
        AuthThrottleConfig {
            max_failures: 3,
            window: Duration::from_secs(60),
            lockout: Duration::from_secs(60),
            base_delay: Duration::from_millis(10),
            max_delay: Duration::from_millis(100),
        }
    }

    #[test]
    fn delay_grows_and_caps() {
        let t = AuthThrottle::new(cfg());
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        assert_eq!(t.record_failure(ip), Duration::from_millis(10));
        assert_eq!(t.record_failure(ip), Duration::from_millis(20));
        assert_eq!(t.record_failure(ip), Duration::from_millis(40));
        for _ in 0..10 {
            t.record_failure(ip);
        }
        assert_eq!(t.record_failure(ip), Duration::from_millis(100));
        // Loopback is never locked out.
        assert!(!t.is_locked(ip));
    }

    #[test]
    fn ipv6_same_64_shares_lockout_and_mapped_v4_collapses() {
        let t = AuthThrottle::new(cfg());
        for i in 0..3u16 {
            let ip: IpAddr = format!("2001:db8:1:2::{:x}", i + 1).parse().unwrap();
            t.record_failure(ip);
        }
        let other_in_64: IpAddr = "2001:db8:1:2:dead:beef:0:1".parse().unwrap();
        assert!(t.is_locked(other_in_64));
        let other_64: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert!(!t.is_locked(other_64));
        // IPv4-mapped IPv6 shares the identity of the plain IPv4 peer.
        let v4: IpAddr = "203.0.113.50".parse().unwrap();
        let mapped: IpAddr = "::ffff:203.0.113.50".parse().unwrap();
        t.record_failure(v4);
        t.record_failure(mapped);
        t.record_failure(v4);
        assert!(t.is_locked(mapped));
        assert!(t.is_locked(v4));
        // IPv6 loopback is never locked out.
        let lo: IpAddr = "::1".parse().unwrap();
        for _ in 0..5 {
            t.record_failure(lo);
        }
        assert!(!t.is_locked(lo));
    }

    #[test]
    fn locked_entries_survive_table_flood() {
        let t = AuthThrottle::new(cfg());
        let victim: IpAddr = "198.51.100.1".parse().unwrap();
        for _ in 0..3 {
            t.record_failure(victim);
        }
        assert!(t.is_locked(victim));
        for i in 0..(MAX_TRACKED as u32 * 2) {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0b00_0000 + i));
            t.record_failure(ip);
        }
        assert!(t.is_locked(victim));
    }

    #[test]
    fn external_peer_locked_after_limit_and_success_resets() {
        let t = AuthThrottle::new(cfg());
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        t.record_failure(ip);
        t.record_failure(ip);
        assert!(!t.is_locked(ip));
        t.record_failure(ip);
        assert!(t.is_locked(ip));
        let other: IpAddr = "203.0.113.10".parse().unwrap();
        assert!(!t.is_locked(other));
        t.record_success(ip);
        assert!(!t.is_locked(ip));
    }
}
