//! Adaptive probe interval: fast while unhealthy, gradually slower while healthy, jittered.

use crate::backoff::Jitter;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct IntervalConfig {
    /// Used when not healthy (Ready/Degraded).
    pub fast: Duration,
    /// First interval once healthy.
    pub normal: Duration,
    /// Upper bound when healthy for a long time.
    pub max: Duration,
    /// Multiplier per consecutive healthy probe (>1).
    pub growth: f64,
    /// +/- fraction applied as random jitter (0..1).
    pub jitter_ratio: f64,
}

impl Default for IntervalConfig {
    fn default() -> Self {
        Self {
            fast: Duration::from_secs(5),
            normal: Duration::from_secs(15),
            max: Duration::from_secs(120),
            growth: 1.5,
            jitter_ratio: 0.2,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdaptiveInterval {
    cfg: IntervalConfig,
    current: Duration,
}

const FLOOR: Duration = Duration::from_millis(1);

impl AdaptiveInterval {
    pub fn new(cfg: IntervalConfig) -> Self {
        let current = cfg.fast;
        Self { cfg, current }
    }

    /// Un-jittered interval currently in effect.
    pub fn current(&self) -> Duration {
        self.current
    }

    fn jittered(&self, base: Duration, j: &mut dyn Jitter) -> Duration {
        let r = self.cfg.jitter_ratio.clamp(0.0, 0.99);
        let f = 1.0 + r * (2.0 * j.unit() - 1.0);
        base.mul_f64(f).max(FLOOR)
    }

    /// Randomised delay before the very first probe (spreads many endpoints over `fast`).
    pub fn initial_delay(&self, j: &mut dyn Jitter) -> Duration {
        self.cfg.fast.mul_f64(j.unit()).max(FLOOR)
    }

    /// Advance after a probe and return the jittered delay until the next one.
    pub fn next(&mut self, healthy: bool, j: &mut dyn Jitter) -> Duration {
        self.current = if !healthy {
            self.cfg.fast
        } else if self.current < self.cfg.normal {
            self.cfg.normal
        } else {
            self.current
                .mul_f64(self.cfg.growth.max(1.0))
                .min(self.cfg.max)
        };
        self.jittered(self.current, j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backoff::{FixedJitter, RandJitter};

    fn ai() -> AdaptiveInterval {
        AdaptiveInterval::new(IntervalConfig {
            fast: Duration::from_secs(5),
            normal: Duration::from_secs(10),
            max: Duration::from_secs(40),
            growth: 2.0,
            jitter_ratio: 0.2,
        })
    }

    #[test]
    fn backs_off_when_healthy_up_to_max() {
        let mut a = ai();
        let mut j = FixedJitter(0.5);
        let seq: Vec<u64> = (0..5).map(|_| a.next(true, &mut j).as_secs()).collect();
        assert_eq!(seq, vec![10, 20, 40, 40, 40]);
    }

    #[test]
    fn speeds_up_when_unhealthy() {
        let mut a = ai();
        let mut j = FixedJitter(0.5);
        for _ in 0..4 {
            a.next(true, &mut j);
        }
        assert_eq!(a.next(false, &mut j), Duration::from_secs(5));
        assert_eq!(a.next(true, &mut j), Duration::from_secs(10));
    }

    #[test]
    fn jitter_spreads_within_ratio() {
        let mut j = RandJitter::seeded(1);
        let mut all = std::collections::HashSet::new();
        for _ in 0..200 {
            let d = ai().next(true, &mut j);
            assert!(d >= Duration::from_secs(8) && d <= Duration::from_secs(12));
            all.insert(d.as_millis());
        }
        assert!(all.len() > 50, "endpoints must not synchronise");
    }

    #[test]
    fn initial_delay_bounded_by_fast() {
        let a = ai();
        let mut j = RandJitter::seeded(2);
        for _ in 0..100 {
            let d = a.initial_delay(&mut j);
            assert!(d <= Duration::from_secs(5) && d >= FLOOR);
        }
    }

    #[test]
    fn never_zero() {
        let mut a = AdaptiveInterval::new(IntervalConfig {
            fast: Duration::ZERO,
            normal: Duration::ZERO,
            max: Duration::ZERO,
            growth: 1.0,
            jitter_ratio: 0.0,
        });
        assert!(a.next(false, &mut FixedJitter(0.0)) >= FLOOR);
        assert!(a.initial_delay(&mut FixedJitter(0.0)) >= FLOOR);
    }
}
