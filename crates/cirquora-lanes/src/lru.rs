//! Small bounded LRU map with a sliding TTL (memory bounded by `cap`, never grows past it).

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::time::Duration;
use tokio::time::Instant;

struct Entry<V> {
    value: V,
    tick: u64,
    last: Instant,
}

pub(crate) struct Lru<K, V> {
    cap: usize,
    ttl: Duration,
    map: HashMap<K, Entry<V>>,
    /// tick -> key; the smallest tick is the least recently used entry.
    order: BTreeMap<u64, K>,
    tick: u64,
}

impl<K: Hash + Eq + Clone, V: Copy> Lru<K, V> {
    pub fn new(cap: usize, ttl: Duration) -> Self {
        Self {
            cap: cap.max(1),
            ttl,
            map: HashMap::new(),
            order: BTreeMap::new(),
            tick: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Values of all entries, expired or not (callers only count).
    pub fn values(&self) -> impl Iterator<Item = (&K, V)> + '_ {
        self.map.iter().map(|(k, e)| (k, e.value))
    }

    fn expired(&self, last: Instant, now: Instant) -> bool {
        now.saturating_duration_since(last) > self.ttl
    }

    /// Look up and refresh (sliding TTL). Expired entries are removed.
    pub fn get(&mut self, k: &K, now: Instant) -> Option<V> {
        let (tick, last) = {
            let e = self.map.get(k)?;
            (e.tick, e.last)
        };
        if self.expired(last, now) {
            self.order.remove(&tick);
            self.map.remove(k);
            return None;
        }
        self.tick += 1;
        let new_tick = self.tick;
        self.order.remove(&tick);
        self.order.insert(new_tick, k.clone());
        let e = self.map.get_mut(k)?;
        e.tick = new_tick;
        e.last = now;
        Some(e.value)
    }

    pub fn remove(&mut self, k: &K) {
        if let Some(e) = self.map.remove(k) {
            self.order.remove(&e.tick);
        }
    }

    pub fn insert(&mut self, k: K, value: V, now: Instant) {
        self.remove(&k);
        // Drop expired entries from the cold end first, then enforce the hard cap.
        while let Some((&t, key)) = self.order.iter().next() {
            let last = match self.map.get(key) {
                Some(e) => e.last,
                None => break,
            };
            if !self.expired(last, now) {
                break;
            }
            let key = key.clone();
            self.order.remove(&t);
            self.map.remove(&key);
        }
        while self.map.len() >= self.cap {
            let Some((&t, key)) = self.order.iter().next() else {
                break;
            };
            let key = key.clone();
            self.order.remove(&t);
            self.map.remove(&key);
        }
        self.tick += 1;
        self.order.insert(self.tick, k.clone());
        self.map.insert(
            k,
            Entry {
                value,
                tick: self.tick,
                last: now,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_and_respects_cap() {
        let now = Instant::now();
        let mut l: Lru<u32, u8> = Lru::new(3, Duration::from_secs(100));
        for i in 0..3 {
            l.insert(i, i as u8, now);
        }
        assert_eq!(l.get(&0, now), Some(0)); // refresh 0; 1 is now the oldest
        l.insert(3, 3, now);
        assert_eq!(l.len(), 3);
        assert_eq!(l.get(&1, now), None);
        assert_eq!(l.get(&0, now), Some(0));
        for i in 10..1000 {
            l.insert(i, 1, now);
            assert!(l.len() <= 3);
        }
    }

    #[test]
    fn ttl_slides_and_expires() {
        let t0 = Instant::now();
        let mut l: Lru<u32, u8> = Lru::new(8, Duration::from_secs(10));
        l.insert(1, 7, t0);
        assert_eq!(l.get(&1, t0 + Duration::from_secs(9)), Some(7)); // slides
        assert_eq!(l.get(&1, t0 + Duration::from_secs(18)), Some(7));
        assert_eq!(l.get(&1, t0 + Duration::from_secs(40)), None);
        assert_eq!(l.len(), 0);
    }
}
