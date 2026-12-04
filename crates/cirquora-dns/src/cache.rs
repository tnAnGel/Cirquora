//! Bounded TTL cache with O(log n) eviction (soonest-expiring first).

use std::collections::{BTreeMap, HashMap};
use tokio::time::Instant;

pub struct Cache<K, V> {
    cap: usize,
    map: HashMap<K, Entry<V>>,
    /// (expiry, sequence) -> key; the sequence keeps equal expiries distinct.
    order: BTreeMap<(Instant, u64), K>,
    seq: u64,
}

struct Entry<V> {
    value: V,
    slot: (Instant, u64),
}

impl<K: Clone + Eq + std::hash::Hash, V: Clone> Cache<K, V> {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            map: HashMap::new(),
            order: BTreeMap::new(),
            seq: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Value and expiry if present and not expired at `now`. Expired entries are dropped.
    pub fn get(&mut self, k: &K, now: Instant) -> Option<(V, Instant)> {
        let (value, slot) = {
            let e = self.map.get(k)?;
            (e.value.clone(), e.slot)
        };
        if slot.0 <= now {
            self.remove(k);
            return None;
        }
        Some((value, slot.0))
    }

    fn remove(&mut self, k: &K) {
        if let Some(e) = self.map.remove(k) {
            self.order.remove(&e.slot);
        }
    }

    pub fn insert(&mut self, k: K, v: V, expires: Instant, now: Instant) {
        self.remove(&k);
        // Drop everything already expired, then the soonest-expiring until there is room.
        while let Some((&(exp, seq), _)) = self.order.first_key_value() {
            if exp <= now || self.map.len() >= self.cap {
                if let Some(key) = self.order.remove(&(exp, seq)) {
                    self.map.remove(&key);
                }
            } else {
                break;
            }
        }
        self.seq += 1;
        let slot = (expires, self.seq);
        self.order.insert(slot, k.clone());
        self.map.insert(k, Entry { value: v, slot });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bounded_and_evicts_soonest_expiring() {
        let t0 = Instant::now();
        let mut c: Cache<u32, u32> = Cache::new(3);
        for i in 0..3u32 {
            c.insert(i, i, t0 + Duration::from_secs(10 + i as u64), t0);
        }
        c.insert(9, 9, t0 + Duration::from_secs(100), t0);
        assert_eq!(c.len(), 3);
        assert!(c.get(&0, t0).is_none(), "soonest expiring evicted");
        assert!(c.get(&1, t0).is_some() && c.get(&9, t0).is_some());
        for i in 100..1000u32 {
            c.insert(i, i, t0 + Duration::from_secs(50), t0);
            assert!(c.len() <= 3);
        }
    }

    #[test]
    fn expiry_and_overwrite() {
        let t0 = Instant::now();
        let mut c: Cache<&str, u8> = Cache::new(4);
        c.insert("a", 1, t0 + Duration::from_secs(5), t0);
        c.insert("a", 2, t0 + Duration::from_secs(9), t0);
        assert_eq!(c.len(), 1);
        assert_eq!(c.get(&"a", t0 + Duration::from_secs(6)).unwrap().0, 2);
        assert!(c.get(&"a", t0 + Duration::from_secs(9)).is_none());
        assert_eq!(c.len(), 0);
        assert_eq!(c.order.len(), 0);
    }
}
