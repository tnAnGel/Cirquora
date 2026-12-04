//! Traffic rate (bytes/s) over a sliding window of cumulative-counter samples.

use std::collections::VecDeque;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrafficRate {
    pub in_bps: f64,
    pub out_bps: f64,
}

/// Bounded sample ring: memory is `O(capacity)` regardless of call rate.
#[derive(Clone, Debug)]
pub struct RateTracker {
    window: Duration,
    capacity: usize,
    samples: VecDeque<(Duration, u64, u64)>,
}

impl RateTracker {
    pub fn new(window: Duration, capacity: usize) -> Self {
        Self {
            window,
            capacity: capacity.max(2),
            samples: VecDeque::new(),
        }
    }

    /// Record cumulative byte counters observed at monotonic time `now`.
    pub fn record(&mut self, now: Duration, bytes_in: u64, bytes_out: u64) {
        while let Some(&(t, _, _)) = self.samples.front() {
            // keep one sample older than the window as the baseline
            let second_old = self
                .samples
                .get(1)
                .map(|s| now.saturating_sub(s.0) > self.window)
                .unwrap_or(false);
            if now.saturating_sub(t) > self.window && second_old {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back((now, bytes_in, bytes_out));
    }

    /// Rate between the oldest retained sample and the newest.
    pub fn rate(&self) -> TrafficRate {
        let (Some(first), Some(last)) = (self.samples.front(), self.samples.back()) else {
            return TrafficRate::default();
        };
        let dt = last.0.saturating_sub(first.0).as_secs_f64();
        if dt <= 0.0 {
            return TrafficRate::default();
        }
        TrafficRate {
            in_bps: last.1.saturating_sub(first.1) as f64 / dt,
            out_bps: last.2.saturating_sub(first.2) as f64 / dt,
        }
    }

    /// Collapse the history to its newest sample, re-timed to `t`. Used after a stretch in which
    /// the counters are known not to have moved, so the stale baseline cannot dilute the next rate.
    pub fn rebase(&mut self, t: Duration) {
        if let Some(&(_, i, o)) = self.samples.back() {
            self.samples.clear();
            self.samples.push_back((t, i, o));
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn constant_rate() {
        let mut r = RateTracker::new(s(5), 100);
        for i in 0..=5u64 {
            r.record(s(i), i * 1000, i * 500);
        }
        let t = r.rate();
        assert!((t.in_bps - 1000.0).abs() < 1e-6);
        assert!((t.out_bps - 500.0).abs() < 1e-6);
    }

    #[test]
    fn empty_and_single_sample_are_zero() {
        let mut r = RateTracker::new(s(5), 10);
        assert_eq!(r.rate(), TrafficRate::default());
        r.record(s(1), 10, 10);
        assert_eq!(r.rate(), TrafficRate::default());
    }

    #[test]
    fn window_forgets_old_bursts() {
        let mut r = RateTracker::new(s(5), 100);
        r.record(s(0), 0, 0);
        r.record(s(1), 1_000_000, 0);
        for i in 2..=30 {
            r.record(s(i), 1_000_000, 0);
        }
        assert_eq!(r.rate().in_bps, 0.0);
    }

    #[test]
    fn bounded_memory() {
        let mut r = RateTracker::new(s(3600), 16);
        for i in 0..10_000u64 {
            r.record(Duration::from_millis(i), i, i);
        }
        assert!(r.len() <= 16);
        assert!(r.rate().in_bps > 0.0);
    }

    #[test]
    fn counter_reset_does_not_underflow() {
        let mut r = RateTracker::new(s(5), 10);
        r.record(s(0), 100, 100);
        r.record(s(1), 0, 0);
        assert_eq!(r.rate().in_bps, 0.0);
    }
}
