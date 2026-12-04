//! Passive monitor: sliding window (time + count bounded) error rate with hysteresis.

use std::collections::VecDeque;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassiveVerdict {
    Healthy,
    Degraded,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PassiveConfig {
    /// Outcomes older than this are forgotten.
    pub window: Duration,
    /// Hard cap on remembered outcomes (bounded memory).
    pub capacity: usize,
    /// Minimum samples before a verdict may change.
    pub min_samples: usize,
    /// Error rate (0..=1) at or above which we become Degraded.
    pub degrade_rate: f64,
    /// Error rate at or below which we return to Healthy (hysteresis; < degrade_rate).
    pub recover_rate: f64,
}

impl Default for PassiveConfig {
    fn default() -> Self {
        Self {
            window: Duration::from_secs(60),
            capacity: 256,
            min_samples: 10,
            degrade_rate: 0.5,
            recover_rate: 0.2,
        }
    }
}

#[derive(Debug)]
pub struct PassiveMonitor {
    cfg: PassiveConfig,
    samples: VecDeque<(Duration, bool)>,
    errors: usize,
    verdict: PassiveVerdict,
}

impl PassiveMonitor {
    pub fn new(cfg: PassiveConfig) -> Self {
        let cap = cfg.capacity.max(1);
        Self {
            samples: VecDeque::with_capacity(cap.min(1024)),
            cfg: PassiveConfig {
                capacity: cap,
                ..cfg
            },
            errors: 0,
            verdict: PassiveVerdict::Healthy,
        }
    }

    fn pop(&mut self) {
        if let Some((_, ok)) = self.samples.pop_front() {
            if !ok {
                self.errors -= 1;
            }
        }
    }

    fn evict(&mut self, now: Duration) {
        while let Some(&(t, _)) = self.samples.front() {
            if now.saturating_sub(t) > self.cfg.window {
                self.pop();
            } else {
                break;
            }
        }
    }

    fn reevaluate(&mut self) -> Option<PassiveVerdict> {
        let n = self.samples.len();
        let old = self.verdict;
        if n == 0 {
            // No evidence of failure remains.
            self.verdict = PassiveVerdict::Healthy;
        } else if n >= self.cfg.min_samples {
            let rate = self.errors as f64 / n as f64;
            match self.verdict {
                PassiveVerdict::Healthy if rate >= self.cfg.degrade_rate => {
                    self.verdict = PassiveVerdict::Degraded
                }
                PassiveVerdict::Degraded if rate <= self.cfg.recover_rate => {
                    self.verdict = PassiveVerdict::Healthy
                }
                _ => {}
            }
        } else if self.verdict == PassiveVerdict::Degraded && self.errors == 0 {
            self.verdict = PassiveVerdict::Healthy;
        }
        (old != self.verdict).then_some(self.verdict)
    }

    /// Record a stream outcome; returns the new verdict if it changed.
    pub fn record(&mut self, now: Duration, ok: bool) -> Option<PassiveVerdict> {
        self.evict(now);
        if self.samples.len() >= self.cfg.capacity {
            self.pop();
        }
        self.samples.push_back((now, ok));
        if !ok {
            self.errors += 1;
        }
        self.reevaluate()
    }

    /// Age out old samples without recording; returns the new verdict if it changed.
    pub fn tick(&mut self, now: Duration) -> Option<PassiveVerdict> {
        self.evict(now);
        self.reevaluate()
    }

    pub fn verdict(&self) -> PassiveVerdict {
        self.verdict
    }
    pub fn len(&self) -> usize {
        self.samples.len()
    }
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
    pub fn error_rate(&self) -> f64 {
        if self.samples.is_empty() {
            0.0
        } else {
            self.errors as f64 / self.samples.len() as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }
    fn m() -> PassiveMonitor {
        PassiveMonitor::new(PassiveConfig {
            window: s(30),
            capacity: 20,
            min_samples: 10,
            degrade_rate: 0.5,
            recover_rate: 0.2,
        })
    }

    #[test]
    fn healthy_with_few_samples_even_if_all_fail() {
        let mut m = m();
        for i in 0..9 {
            assert_eq!(m.record(s(i), false), None);
        }
        assert_eq!(m.verdict(), PassiveVerdict::Healthy);
    }

    #[test]
    fn degrades_at_threshold_and_recovers_with_hysteresis() {
        let mut m = m();
        for i in 0..5 {
            m.record(s(i), true);
        }
        let mut changed = None;
        for i in 5..10 {
            changed = changed.or(m.record(s(i), false));
        }
        assert_eq!(changed, Some(PassiveVerdict::Degraded));
        // 50% -> add oks until rate <= 20%.
        let mut t = 10;
        let mut back = None;
        while back.is_none() && t < 30 {
            back = m.record(s(t), true);
            t += 1;
        }
        assert_eq!(back, Some(PassiveVerdict::Healthy));
        assert!(m.error_rate() <= 0.2);
    }

    #[test]
    fn no_flapping_between_thresholds() {
        let mut m = m();
        for i in 0..10 {
            m.record(s(i), i % 2 == 0);
        }
        assert_eq!(m.verdict(), PassiveVerdict::Degraded);
        // rate between 0.2 and 0.5 stays degraded
        for i in 10..14 {
            m.record(s(i), true);
        }
        assert!(m.error_rate() > 0.2);
        assert_eq!(m.verdict(), PassiveVerdict::Degraded);
    }

    #[test]
    fn memory_is_bounded() {
        let mut m = m();
        for i in 0..10_000u64 {
            m.record(Duration::from_millis(i), i % 3 == 0);
            assert!(m.len() <= 20);
        }
    }

    #[test]
    fn window_expiry_clears_degraded_without_traffic() {
        let mut m = m();
        for i in 0..10 {
            m.record(s(i), false);
        }
        assert_eq!(m.verdict(), PassiveVerdict::Degraded);
        assert_eq!(m.tick(s(20)), None); // still inside the window
        assert_eq!(m.tick(s(100)), Some(PassiveVerdict::Healthy));
        assert!(m.is_empty());
        assert_eq!(m.error_rate(), 0.0);
    }

    #[test]
    fn error_counter_stays_consistent_under_eviction() {
        let mut m = m();
        for i in 0..1000u64 {
            m.record(Duration::from_millis(i * 7), i % 4 == 0);
        }
        let real = m.samples.iter().filter(|(_, ok)| !ok).count();
        assert_eq!(real, m.errors);
    }
}
