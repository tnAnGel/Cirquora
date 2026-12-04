//! Exponential backoff with full jitter.

use cirquora_core::RecoverySettings;
use rand::{rngs::StdRng, Rng, SeedableRng};
use std::time::Duration;

/// Source of uniform randomness in `[0, 1)`; injectable for deterministic tests.
pub trait Jitter: Send {
    fn unit(&mut self) -> f64;
}

/// Production jitter backed by a seeded-from-entropy PRNG.
pub struct RandJitter(StdRng);

impl RandJitter {
    pub fn new() -> Self {
        Self(StdRng::from_entropy())
    }
    pub fn seeded(seed: u64) -> Self {
        Self(StdRng::seed_from_u64(seed))
    }
}

impl Default for RandJitter {
    fn default() -> Self {
        Self::new()
    }
}

impl Jitter for RandJitter {
    fn unit(&mut self) -> f64 {
        self.0.gen::<f64>()
    }
}

/// Always returns the same value (clamped into `[0, 1)`).
pub struct FixedJitter(pub f64);

impl Jitter for FixedJitter {
    fn unit(&mut self) -> f64 {
        self.0.clamp(0.0, 0.999_999)
    }
}

/// Backoff policy: `delay(n) = uniform(0, min(max, base * 2^(n-1)))`, attempts are 1-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backoff {
    pub base: Duration,
    pub max: Duration,
    pub max_attempts: u32,
}

/// Smallest delay ever returned (prevents hot loops when jitter draws ~0).
const MIN_DELAY: Duration = Duration::from_millis(1);

impl Backoff {
    pub fn from_settings(s: &RecoverySettings) -> Self {
        Self {
            base: Duration::from_millis(s.base_backoff_ms),
            max: Duration::from_millis(s.max_backoff_ms.max(s.base_backoff_ms)),
            max_attempts: if s.enabled { s.max_attempts } else { 0 },
        }
    }

    /// Un-jittered upper bound for `attempt`.
    pub fn ceiling(&self, attempt: u32) -> Duration {
        let exp = attempt.max(1) - 1;
        let factor = 1u128.checked_shl(exp.min(40)).unwrap_or(u128::MAX);
        let ms = (self.base.as_millis()).saturating_mul(factor);
        Duration::from_millis(ms.min(self.max.as_millis()) as u64).min(self.max)
    }

    /// Jittered delay, or `None` when `attempt` exceeds `max_attempts`.
    pub fn delay(&self, attempt: u32, jitter: &mut dyn Jitter) -> Option<Duration> {
        if attempt > self.max_attempts {
            return None;
        }
        let ceil = self.ceiling(attempt);
        let d = ceil.mul_f64(jitter.unit());
        Some(d.max(MIN_DELAY.min(ceil)))
    }
}

/// Long-tail auto-recovery delay: uniform in `[min, max]` (`max` is clamped up to `min`), so a
/// permanently broken endpoint is retried at a slow, bounded, jittered cadence.
pub fn long_tail_delay(min: Duration, max: Duration, jitter: &mut dyn Jitter) -> Duration {
    let max = max.max(min);
    min + (max - min).mul_f64(jitter.unit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b() -> Backoff {
        Backoff {
            base: Duration::from_millis(100),
            max: Duration::from_millis(1_000),
            max_attempts: 6,
        }
    }

    #[test]
    fn ceiling_grows_exponentially_and_caps() {
        let b = b();
        let c: Vec<u128> = (1..=6).map(|n| b.ceiling(n).as_millis()).collect();
        assert_eq!(c, vec![100, 200, 400, 800, 1000, 1000]);
    }

    #[test]
    fn ceiling_survives_huge_attempts() {
        let b = Backoff {
            max_attempts: u32::MAX,
            ..b()
        };
        assert_eq!(b.ceiling(u32::MAX), Duration::from_millis(1000));
    }

    #[test]
    fn full_jitter_bounds() {
        let b = b();
        let mut lo = FixedJitter(0.0);
        let mut hi = FixedJitter(1.0);
        assert_eq!(b.delay(3, &mut lo), Some(MIN_DELAY));
        let top = b.delay(3, &mut hi).unwrap();
        assert!(top < Duration::from_millis(400) && top > Duration::from_millis(399));
    }

    #[test]
    fn half_jitter_is_half() {
        assert_eq!(
            b().delay(2, &mut FixedJitter(0.5)),
            Some(Duration::from_millis(100))
        );
    }

    #[test]
    fn attempts_bounded() {
        let b = b();
        assert!(b.delay(6, &mut FixedJitter(0.5)).is_some());
        assert!(b.delay(7, &mut FixedJitter(0.5)).is_none());
    }

    #[test]
    fn random_jitter_stays_in_range_and_varies() {
        let b = b();
        let mut j = RandJitter::seeded(42);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let d = b.delay(4, &mut j).unwrap();
            assert!(d <= Duration::from_millis(800));
            seen.insert(d.as_millis());
        }
        assert!(seen.len() > 20);
    }

    #[test]
    fn seeded_is_deterministic() {
        let (mut a, mut c) = (RandJitter::seeded(7), RandJitter::seeded(7));
        for _ in 0..10 {
            assert_eq!(a.unit(), c.unit());
        }
    }

    #[test]
    fn from_settings_disabled_means_no_attempts() {
        let s = RecoverySettings {
            enabled: false,
            ..Default::default()
        };
        assert!(Backoff::from_settings(&s)
            .delay(1, &mut FixedJitter(0.5))
            .is_none());
        let d = Backoff::from_settings(&RecoverySettings::default());
        assert_eq!(d.max_attempts, 5);
        assert_eq!(d.base, Duration::from_secs(1));
    }

    #[test]
    fn long_tail_cadence_is_bounded_and_jittered() {
        let (lo, hi) = (Duration::from_secs(30), Duration::from_secs(60));
        assert_eq!(long_tail_delay(lo, hi, &mut FixedJitter(0.0)), lo);
        assert_eq!(
            long_tail_delay(lo, hi, &mut FixedJitter(0.5)),
            Duration::from_secs(45)
        );
        assert!(long_tail_delay(lo, hi, &mut FixedJitter(1.0)) < hi);
        // max below min is clamped up
        assert_eq!(long_tail_delay(hi, lo, &mut FixedJitter(0.9)), hi);
        let mut j = RandJitter::seeded(9);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..100 {
            let d = long_tail_delay(lo, hi, &mut j);
            assert!(d >= lo && d <= hi);
            seen.insert(d.as_millis());
        }
        assert!(seen.len() > 20);
    }

    #[test]
    fn zero_base_yields_zero_delay_without_panic() {
        let b = Backoff {
            base: Duration::ZERO,
            max: Duration::ZERO,
            max_attempts: 3,
        };
        assert_eq!(b.delay(1, &mut FixedJitter(0.5)), Some(Duration::ZERO));
    }
}
