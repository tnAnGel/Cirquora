use arti_client::IsolationToken;
use cirquora_engine::IsolationKey;
use std::collections::HashMap;

/// Bounded `IsolationKey -> IsolationToken` map with LRU eviction.
///
/// The cap must exceed the number of simultaneously live endpoints (`ArtiConfig` defaults it to
/// [`DEFAULT_MAX_TOKENS`], above the 10 000 `max_endpoints` limit) so the LRU only ever drops
/// keys nobody uses any more; deleted endpoints are removed explicitly with [`IsolationMap::forget`]
/// (`TorEngine::forget_isolation`), which keeps stale keys from crowding out live ones.
///
/// Same key => same token => circuits may be shared; different keys => different tokens =>
/// never share a circuit. Eviction only means a long-idle key gets a fresh token later,
/// which can never merge two keys. `clear` implements "new identity" for everybody;
/// `rotate` gives *one* key a fresh token (and bumps its generation) without touching the rest.
/// Default capacity: the maximum `max_endpoints` setting (10 000) plus room for system keys
/// (GeoIP) and endpoints deleted but not yet forgotten.
pub const DEFAULT_MAX_TOKENS: usize = 10_000 + 1_024;

#[derive(Debug, Clone, Copy)]
struct Slot {
    token: IsolationToken,
    last_used: u64,
    generation: u64,
}

#[derive(Debug)]
pub struct IsolationMap {
    cap: usize,
    tick: u64,
    map: HashMap<IsolationKey, Slot>,
}

impl IsolationMap {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            tick: 0,
            map: HashMap::new(),
        }
    }

    pub fn token_for(&mut self, key: &IsolationKey) -> IsolationToken {
        self.token_and_generation(key).0
    }

    /// Token plus the key's current generation (0 until first rotated).
    pub fn token_and_generation(&mut self, key: &IsolationKey) -> (IsolationToken, u64) {
        self.tick += 1;
        let tick = self.tick;
        if let Some(s) = self.map.get_mut(key) {
            s.last_used = tick;
            return (s.token, s.generation);
        }
        self.evict_if_full();
        let token = IsolationToken::new();
        self.map.insert(
            key.clone(),
            Slot {
                token,
                last_used: tick,
                generation: 0,
            },
        );
        (token, 0)
    }

    /// Fresh token for `key` only; returns the new generation. Other keys are untouched.
    pub fn rotate(&mut self, key: &IsolationKey) -> u64 {
        self.tick += 1;
        let tick = self.tick;
        let prev = self.map.get(key).map(|s| s.generation);
        if prev.is_none() {
            self.evict_if_full();
        }
        let generation = prev.unwrap_or(0) + 1;
        self.map.insert(
            key.clone(),
            Slot {
                token: IsolationToken::new(),
                last_used: tick,
                generation,
            },
        );
        generation
    }

    fn evict_if_full(&mut self) {
        if self.map.len() >= self.cap {
            if let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, s)| s.last_used)
                .map(|(k, _)| k.clone())
            {
                self.map.remove(&oldest);
            }
        }
    }

    /// Drop `key` (its endpoint was deleted). Returns whether it existed.
    pub fn forget(&mut self, key: &IsolationKey) -> bool {
        self.map.remove(key).is_some()
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn k(s: &str) -> IsolationKey {
        IsolationKey(s.into())
    }

    #[test]
    fn same_key_same_token_different_keys_differ() {
        let mut m = IsolationMap::new(8);
        let a1 = m.token_for(&k("a"));
        let a2 = m.token_for(&k("a"));
        let b = m.token_for(&k("b"));
        assert_eq!(a1, a2);
        assert_ne!(a1, b);
    }

    #[test]
    fn bounded_with_lru_eviction() {
        let mut m = IsolationMap::new(3);
        let a = m.token_for(&k("a"));
        m.token_for(&k("b"));
        m.token_for(&k("c"));
        m.token_for(&k("a")); // refresh a
        m.token_for(&k("d")); // evicts b (oldest)
        assert_eq!(m.len(), 3);
        assert_eq!(m.token_for(&k("a")), a);
    }

    #[test]
    fn rotate_changes_only_that_key() {
        let mut m = IsolationMap::new(8);
        let a = m.token_for(&k("a"));
        let b = m.token_for(&k("b"));
        assert_eq!(m.rotate(&k("a")), 1);
        let (a2, g) = m.token_and_generation(&k("a"));
        assert_ne!(a2, a);
        assert_eq!(g, 1);
        assert_eq!(m.token_for(&k("b")), b, "other key keeps its circuits");
        assert_eq!(m.rotate(&k("a")), 2);
        assert_eq!(
            m.rotate(&k("fresh")),
            1,
            "rotating an unseen key starts at 1"
        );
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn clear_issues_new_tokens() {
        let mut m = IsolationMap::new(3);
        let a = m.token_for(&k("a"));
        m.clear();
        assert!(m.is_empty());
        assert_ne!(m.token_for(&k("a")), a);
    }

    #[test]
    fn live_keys_are_never_evicted_while_cap_covers_them() {
        // Regression: default capacity covers the largest allowed endpoint count.
        let mut m = IsolationMap::new(DEFAULT_MAX_TOKENS);
        let n = 10_000usize;
        let keys: Vec<_> = (0..n).map(|i| k(&format!("ep-{i}"))).collect();
        let first: Vec<_> = keys.iter().map(|key| m.token_for(key)).collect();
        // Touch everything again in a different order: tokens are stable (no silent re-issue).
        for (i, key) in keys.iter().enumerate().rev() {
            assert_eq!(m.token_for(key), first[i], "token of live key {i} changed");
        }
        assert_eq!(m.len(), n);
    }

    #[test]
    fn forget_frees_slots_so_only_unused_keys_go() {
        let mut m = IsolationMap::new(3);
        let a = m.token_for(&k("a"));
        m.token_for(&k("b"));
        m.token_for(&k("c"));
        assert!(m.forget(&k("b")));
        assert!(!m.forget(&k("b")));
        m.token_for(&k("d")); // fits in the freed slot, nothing live evicted
        assert_eq!(m.len(), 3);
        assert_eq!(m.token_for(&k("a")), a);
    }
}
