//! Relay endpoints a Tor engine talks to, for the system-mode kill switch.
//!
//! The firewall may only permit TCP to Tor relays/bridges/directory sources that the Tor client
//! itself dials. [`RelayEndpoints`] is the engine's answer to "which `ip:port` may you dial?",
//! and [`RelayRegistry`] is the shared bounded, thread-safe implementation every engine uses:
//!
//! * a bounded set (LRU eviction by last use, never above [`MAX_RELAY_ENDPOINTS`])
//! * a `generation` that increments exactly when the set (or the `complete` flag) changes
//! * a `watch` of the generation (change notification)
//! * an acknowledgement channel: an engine that can intercept its own dials (Arti) calls
//!   [`RelayRegistry::announce`] BEFORE dialing a new address; when somebody subscribed to the
//!   changes, `announce` waits (bounded) until the subscriber acknowledged that generation, i.e.
//!   until the firewall permits the address. Engines that cannot intercept (C Tor) publish a
//!   bounded superset instead and never wait.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::watch;

/// Hard bound on the number of endpoints an engine reports (and the firewall is asked to hold).
/// Equals the netd helper's per-plan limit (`cirquora_netd::MAX_RELAYS`) so a snapshot always fits.
pub const MAX_RELAY_ENDPOINTS: usize = 2048;
/// How long [`RelayRegistry::announce`] waits for the firewall acknowledgement before it lets the
/// dial proceed (the firewall then drops it; nothing is ever dialed outside the permit set).
pub const DEFAULT_ACK_TIMEOUT: Duration = Duration::from_secs(3);

/// The set of relay addresses an engine currently dials or may dial.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayEndpoints {
    /// `ip:port` of guards, fallback/directory caches, authorities and bridges used now or
    /// recently. Sorted, deduplicated, at most [`MAX_RELAY_ENDPOINTS`].
    pub endpoints: Vec<SocketAddr>,
    /// Increments whenever `endpoints` or `complete` change. Starts at 0.
    pub generation: u64,
    /// `false` if the engine cannot guarantee that every address it may dial is listed (the
    /// caller must then not rely on the list alone). `true` means: every dial is covered, either
    /// because the engine announces each new address before dialing it (pre-dial gate) or
    /// because the list is a superset of everything the client may dial.
    pub complete: bool,
}

struct Inner {
    map: HashMap<SocketAddr, u64>,
    seq: u64,
    generation: u64,
    complete: bool,
}

/// Shared bounded relay-endpoint set with change notification. See the module docs.
pub struct RelayRegistry {
    inner: Mutex<Inner>,
    cap: usize,
    ack_timeout: Duration,
    gen_tx: watch::Sender<u64>,
    ack_tx: watch::Sender<u64>,
}

impl RelayRegistry {
    pub fn new(cap: usize) -> Self {
        Self::with_ack_timeout(cap, DEFAULT_ACK_TIMEOUT)
    }

    pub fn with_ack_timeout(cap: usize, ack_timeout: Duration) -> Self {
        let cap = cap.clamp(1, MAX_RELAY_ENDPOINTS);
        Self {
            inner: Mutex::new(Inner {
                map: HashMap::new(),
                seq: 0,
                generation: 0,
                complete: false,
            }),
            cap,
            ack_timeout,
            gen_tx: watch::channel(0).0,
            ack_tx: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn bump(&self, g: &mut Inner) {
        g.generation += 1;
        self.gen_tx.send_replace(g.generation);
    }

    /// Current set, sorted.
    pub fn snapshot(&self) -> RelayEndpoints {
        let g = self.lock();
        let mut endpoints: Vec<SocketAddr> = g.map.keys().copied().collect();
        endpoints.sort();
        RelayEndpoints {
            endpoints,
            generation: g.generation,
            complete: g.complete,
        }
    }

    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    pub fn len(&self) -> usize {
        self.lock().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Receiver of the generation; it changes exactly when [`RelayRegistry::snapshot`] would.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.gen_tx.subscribe()
    }

    /// Whether anybody listens for changes (and is therefore expected to acknowledge them).
    pub fn has_subscribers(&self) -> bool {
        self.gen_tx.receiver_count() > 0
    }

    /// The consumer applied every generation up to and including `generation` to the firewall.
    pub fn ack(&self, generation: u64) {
        self.ack_tx.send_if_modified(|c| {
            if generation > *c {
                *c = generation;
                true
            } else {
                false
            }
        });
    }

    /// Highest acknowledged generation.
    pub fn acked(&self) -> u64 {
        *self.ack_tx.borrow()
    }

    /// Declare whether the set is complete. Bumps the generation only on a change.
    pub fn set_complete(&self, complete: bool) {
        let mut g = self.lock();
        if g.complete != complete {
            g.complete = complete;
            self.bump(&mut g);
        }
    }

    /// Add one address. Returns the new generation when the set grew (an already known address
    /// only has its recency refreshed and returns `None`). At the cap the least recently used
    /// address is evicted.
    pub fn insert(&self, addr: SocketAddr) -> Option<u64> {
        let mut g = self.lock();
        g.seq += 1;
        let seq = g.seq;
        if let Some(s) = g.map.get_mut(&addr) {
            *s = seq;
            return None;
        }
        if g.map.len() >= self.cap {
            if let Some(oldest) = g.map.iter().min_by_key(|(_, s)| **s).map(|(a, _)| *a) {
                g.map.remove(&oldest);
            }
        }
        g.map.insert(addr, seq);
        self.bump(&mut g);
        Some(g.generation)
    }

    /// Replace the whole set (consensus-derived superset). More than the cap: the first
    /// `cap` (sorted) are kept and the set is marked incomplete. Bumps the generation only if
    /// the set or the flag actually changed. Returns whether it did.
    pub fn replace<I: IntoIterator<Item = SocketAddr>>(&self, addrs: I, complete: bool) -> bool {
        let mut v: Vec<SocketAddr> = addrs.into_iter().collect();
        v.sort();
        v.dedup();
        let mut complete = complete;
        if v.len() > self.cap {
            v.truncate(self.cap);
            complete = false;
        }
        let mut g = self.lock();
        let same = g.complete == complete
            && g.map.len() == v.len()
            && v.iter().all(|a| g.map.contains_key(a));
        if same {
            return false;
        }
        let mut seq = g.seq;
        let old = std::mem::take(&mut g.map);
        for a in v {
            seq += 1;
            // keep recency of addresses that stay
            g.map.insert(a, old.get(&a).copied().unwrap_or(seq));
        }
        g.seq = seq.max(g.seq);
        g.complete = complete;
        self.bump(&mut g);
        true
    }

    /// Forget everything (engine stopped): empty set, `complete = false`.
    pub fn clear(&self) {
        let mut g = self.lock();
        if !g.map.is_empty() || g.complete {
            g.map.clear();
            g.complete = false;
            self.bump(&mut g);
        }
    }

    /// Pre-dial announcement. Adds `addr` (if new) and, when somebody subscribed to changes,
    /// waits until that generation is acknowledged or the ack timeout passes. Returns `true`
    /// when no wait was needed or the ack arrived, `false` on timeout.
    pub async fn announce(&self, addr: SocketAddr) -> bool {
        let Some(generation) = self.insert(addr) else {
            return true;
        };
        if !self.has_subscribers() {
            return true;
        }
        let mut rx = self.ack_tx.subscribe();
        let wait = rx.wait_for(|a| *a >= generation);
        let ok = matches!(
            tokio::time::timeout(self.ack_timeout, wait).await,
            Ok(Ok(_))
        );
        ok
    }
}

/// A receiver that never changes (default of engines without relay tracking).
pub fn closed_receiver() -> watch::Receiver<u64> {
    watch::channel(0).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn a(n: u8) -> SocketAddr {
        SocketAddr::from(([203, 0, 113, n], 443))
    }

    #[test]
    fn generation_changes_only_with_the_set() {
        let r = RelayRegistry::new(16);
        assert_eq!(r.snapshot(), RelayEndpoints::default());
        assert_eq!(r.insert(a(1)), Some(1));
        assert_eq!(r.insert(a(1)), None);
        assert_eq!(r.generation(), 1);
        assert_eq!(r.insert(a(2)), Some(2));
        assert!(!r.replace([a(2), a(1)], false)); // same set, same flag
        assert_eq!(r.generation(), 2);
        assert!(r.replace([a(2), a(1)], true)); // flag change counts
        assert_eq!(r.generation(), 3);
        assert!(r.snapshot().complete);
        assert!(r.replace([a(3)], true));
        assert_eq!(r.snapshot().endpoints, vec![a(3)]);
        r.clear();
        let s = r.snapshot();
        assert!(s.endpoints.is_empty() && !s.complete && s.generation == 5);
        r.clear();
        assert_eq!(r.generation(), 5);
    }

    #[test]
    fn bounded_lru() {
        let r = RelayRegistry::new(3);
        for n in 1..=3 {
            r.insert(a(n));
        }
        r.insert(a(1)); // refresh 1: 2 is now the oldest
        r.insert(a(4));
        let s = r.snapshot();
        assert_eq!(s.endpoints, vec![a(1), a(3), a(4)]);
        assert_eq!(r.len(), 3);
    }

    #[test]
    fn replace_over_cap_is_truncated_and_incomplete() {
        let r = RelayRegistry::new(2);
        assert!(r.replace([a(3), a(1), a(2), a(2)], true));
        let s = r.snapshot();
        assert_eq!(s.endpoints, vec![a(1), a(2)]);
        assert!(!s.complete);
    }

    #[test]
    fn cap_is_clamped_to_hard_maximum() {
        let r = RelayRegistry::new(usize::MAX);
        assert_eq!(r.cap, MAX_RELAY_ENDPOINTS);
        assert_eq!(RelayRegistry::new(0).cap, 1);
    }

    #[tokio::test]
    async fn watch_notifies_subscribers() {
        let r = RelayRegistry::new(8);
        let mut rx = r.subscribe();
        r.insert(a(1));
        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow_and_update(), 1);
    }

    #[tokio::test]
    async fn announce_without_subscriber_does_not_wait() {
        let r = RelayRegistry::with_ack_timeout(8, Duration::from_secs(30));
        assert!(r.announce(a(1)).await);
        assert_eq!(r.snapshot().endpoints, vec![a(1)]);
    }

    #[tokio::test]
    async fn announce_waits_for_ack_and_orders_firewall_update_before_dial() {
        let r = Arc::new(RelayRegistry::with_ack_timeout(8, Duration::from_secs(10)));
        let mut rx = r.subscribe();
        let log = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        // consumer: on change, "update the firewall", then ack
        let (r2, log2) = (r.clone(), log.clone());
        let consumer = tokio::spawn(async move {
            rx.changed().await.unwrap();
            let snap = r2.snapshot();
            assert_eq!(snap.endpoints, vec![a(7)]);
            tokio::time::sleep(Duration::from_millis(50)).await;
            log2.lock().unwrap().push("firewall");
            r2.ack(snap.generation);
        });
        assert!(r.announce(a(7)).await);
        log.lock().unwrap().push("dial");
        consumer.await.unwrap();
        assert_eq!(*log.lock().unwrap(), vec!["firewall", "dial"]);
    }

    #[tokio::test(start_paused = true)]
    async fn announce_times_out_without_ack() {
        let r = RelayRegistry::with_ack_timeout(8, Duration::from_secs(2));
        let _rx = r.subscribe(); // subscribed but never acknowledges
        assert!(!r.announce(a(1)).await);
        // a lower ack does not satisfy a higher generation
        r.ack(1);
        assert!(!r.announce(a(2)).await);
    }

    #[test]
    fn ack_is_monotonic() {
        let r = RelayRegistry::new(4);
        r.ack(5);
        r.ack(3);
        assert_eq!(r.acked(), 5);
    }
}
