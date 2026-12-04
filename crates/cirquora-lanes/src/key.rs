//! Collision-proof isolation keys of lanes.
//!
//! Format: `lane:{len}:{n}:g{generation}` where `n` is the decimal lane number and `len` its
//! length in bytes (length prefix, like [`IsolationKey::seed`]). Every `(lane, generation)` pair
//! maps to exactly one string and the string parses back to exactly that pair, so two different
//! identities can never share circuits. The engine appends its own per-key generation on top.

use cirquora_engine::IsolationKey;

/// Isolation key of `lane` at identity `generation`.
pub fn lane_key(lane: u8, generation: u64) -> IsolationKey {
    let n = lane.to_string();
    IsolationKey(format!("lane:{}:{}:g{}", n.len(), n, generation))
}

/// Inverse of [`lane_key`]; `None` for anything that is not exactly a lane key.
pub fn parse_lane_key(key: &str) -> Option<(u8, u64)> {
    let rest = key.strip_prefix("lane:")?;
    let (len, rest) = rest.split_once(':')?;
    let len: usize = len.parse().ok()?;
    if rest.len() < len || !rest.is_char_boundary(len) {
        return None;
    }
    let (n, rest) = rest.split_at(len);
    let generation = rest.strip_prefix(":g")?;
    let lane: u8 = n.parse().ok()?;
    let generation: u64 = generation.parse().ok()?;
    (lane_key(lane, generation).0 == key).then_some((lane, generation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashMap;

    #[test]
    fn format_is_stable() {
        assert_eq!(lane_key(3, 0).0, "lane:1:3:g0");
        assert_eq!(lane_key(12, 7).0, "lane:2:12:g7");
        assert_eq!(lane_key(255, 10).0, "lane:3:255:g10");
    }

    #[test]
    fn no_collisions_over_all_lanes_and_generations() {
        let mut seen: HashMap<String, (u8, u64)> = HashMap::new();
        for lane in 0..=255u8 {
            for g in [0u64, 1, 2, 9, 10, 11, 99, 100, 101, u64::MAX] {
                let k = lane_key(lane, g).0;
                assert_eq!(seen.insert(k.clone(), (lane, g)), None, "collision on {k}");
                assert_eq!(parse_lane_key(&k), Some((lane, g)));
            }
        }
    }

    #[test]
    fn rejects_foreign_and_non_canonical_keys() {
        for bad in [
            "",
            "lane:",
            "lane:1:3",
            "lane:2:3:g0",
            "lane:1:03:g0",
            "lane:2:03:g0",
            "lane:1:3:g00",
            "lane:1:3:g-1",
            "lane:1:3:g0:g0",
            "ep:1:3:g0",
            "lane:1:256:g0",
            "lane:3:256:g0",
            "lane:1:é:g0",
            "lane:99:1:g0",
        ] {
            assert_eq!(parse_lane_key(bad), None, "{bad}");
        }
    }

    proptest! {
        #[test]
        fn injective(a in any::<u8>(), ga in any::<u64>(), b in any::<u8>(), gb in any::<u64>()) {
            prop_assert_eq!(lane_key(a, ga) == lane_key(b, gb), (a, ga) == (b, gb));
            prop_assert_eq!(parse_lane_key(&lane_key(a, ga).0), Some((a, ga)));
        }
        #[test]
        fn parse_never_panics(s in ".{0,40}") {
            let _ = parse_lane_key(&s);
        }
    }
}
