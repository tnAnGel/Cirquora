//! Circuit breaker + restart-loop guard. Time is a monotonic `Duration` since an arbitrary
//! epoch supplied by the caller (injectable clock).

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakerState {
    Closed,
    /// Rejecting until `until` (cool-down).
    Open {
        until: Duration,
    },
    /// Trial phase after a restart: one failure re-opens, one success closes.
    HalfOpen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakerConfig {
    /// Consecutive failures that open the breaker.
    pub failure_threshold: u32,
    pub cooldown: Duration,
    /// Recovery attempts allowed before the breaker is permanently exhausted.
    pub max_attempts: u32,
    /// Continuous health required to reset the attempt counter.
    pub healthy_reset_after: Duration,
}

impl Default for BreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 3,
            cooldown: Duration::from_secs(1),
            max_attempts: 5,
            healthy_reset_after: Duration::from_secs(60),
        }
    }
}

/// Returned by `begin_recovery` when no attempts remain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exhausted;

#[derive(Clone, Debug)]
pub struct CircuitBreaker {
    cfg: BreakerConfig,
    state: BreakerState,
    consecutive_failures: u32,
    attempts: u32,
    exhausted: bool,
    healthy_since: Option<Duration>,
}

impl CircuitBreaker {
    pub fn new(cfg: BreakerConfig) -> Self {
        Self {
            cfg,
            state: BreakerState::Closed,
            consecutive_failures: 0,
            attempts: 0,
            exhausted: false,
            healthy_since: None,
        }
    }

    pub fn state(&self) -> BreakerState {
        self.state
    }
    pub fn is_open(&self) -> bool {
        matches!(self.state, BreakerState::Open { .. })
    }
    pub fn attempts(&self) -> u32 {
        self.attempts
    }
    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }
    /// Permanently tripped: stays so until `reset` (manual restart).
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }

    /// Whether a request/probe may proceed at `now`.
    pub fn allow(&self, now: Duration) -> bool {
        match self.state {
            BreakerState::Closed | BreakerState::HalfOpen => !self.exhausted,
            BreakerState::Open { until } => now >= until && !self.exhausted,
        }
    }

    pub fn remaining_cooldown(&self, now: Duration) -> Duration {
        match self.state {
            BreakerState::Open { until } => until.saturating_sub(now),
            _ => Duration::ZERO,
        }
    }

    /// Record a failure; returns `true` if the breaker is open afterwards.
    pub fn record_failure(&mut self, now: Duration) -> bool {
        self.healthy_since = None;
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        match self.state {
            BreakerState::HalfOpen => self.open(now),
            BreakerState::Closed if self.consecutive_failures >= self.cfg.failure_threshold => {
                self.open(now)
            }
            _ => {}
        }
        self.is_open()
    }

    fn open(&mut self, now: Duration) {
        self.state = BreakerState::Open {
            until: now + self.cfg.cooldown,
        };
    }

    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        if self.state != BreakerState::Closed {
            self.state = BreakerState::Closed;
        }
    }

    /// Count one restart attempt. Fails (permanently) once `max_attempts` is exceeded.
    pub fn begin_recovery(&mut self, now: Duration) -> Result<u32, Exhausted> {
        self.healthy_since = None;
        if self.exhausted {
            return Err(Exhausted);
        }
        self.attempts = self.attempts.saturating_add(1);
        if self.attempts > self.cfg.max_attempts {
            self.exhausted = true;
            return Err(Exhausted);
        }
        if !self.is_open() {
            self.open(now);
        }
        Ok(self.attempts)
    }

    /// Restart done: allow a trial (half-open).
    pub fn start_trial(&mut self) {
        if !self.exhausted {
            self.state = BreakerState::HalfOpen;
            self.consecutive_failures = 0;
        }
    }

    /// Note continuous health; resets the attempt counter after `healthy_reset_after`.
    pub fn note_healthy(&mut self, now: Duration) {
        let since = *self.healthy_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.cfg.healthy_reset_after {
            self.attempts = 0;
            // Sustained health also clears a previous exhaustion (a long-tail auto-recovery that
            // stuck): the next failure gets the fast attempts again.
            self.exhausted = false;
        }
    }

    /// Manual restart: clears everything including `exhausted`.
    pub fn reset(&mut self) {
        self.state = BreakerState::Closed;
        self.consecutive_failures = 0;
        self.attempts = 0;
        self.exhausted = false;
        self.healthy_since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }
    fn cb() -> CircuitBreaker {
        CircuitBreaker::new(BreakerConfig {
            failure_threshold: 3,
            cooldown: s(10),
            max_attempts: 2,
            healthy_reset_after: s(60),
        })
    }

    #[test]
    fn opens_after_consecutive_failures() {
        let mut b = cb();
        assert!(!b.record_failure(s(0)));
        assert!(!b.record_failure(s(1)));
        assert!(b.record_failure(s(2)));
        assert_eq!(b.state(), BreakerState::Open { until: s(12) });
        assert!(!b.allow(s(5)));
        assert!(b.allow(s(12)));
        assert_eq!(b.remaining_cooldown(s(5)), s(7));
    }

    #[test]
    fn success_resets_consecutive_count() {
        let mut b = cb();
        b.record_failure(s(0));
        b.record_failure(s(1));
        b.record_success();
        assert!(!b.record_failure(s(2)));
        assert_eq!(b.consecutive_failures(), 1);
    }

    #[test]
    fn half_open_failure_reopens_success_closes() {
        let mut b = cb();
        for t in 0..3 {
            b.record_failure(s(t));
        }
        b.start_trial();
        assert_eq!(b.state(), BreakerState::HalfOpen);
        assert!(b.record_failure(s(20)));
        b.start_trial();
        b.record_success();
        assert_eq!(b.state(), BreakerState::Closed);
    }

    #[test]
    fn restart_loop_is_bounded_and_sticky() {
        let mut b = cb();
        assert_eq!(b.begin_recovery(s(0)), Ok(1));
        assert_eq!(b.begin_recovery(s(1)), Ok(2));
        assert_eq!(b.begin_recovery(s(2)), Err(Exhausted));
        assert!(b.is_exhausted());
        // success does not un-exhaust; neither does a trial.
        b.record_success();
        b.start_trial();
        assert!(b.is_exhausted());
        assert!(!b.allow(s(1000)));
        assert_eq!(b.begin_recovery(s(3)), Err(Exhausted));
        b.reset();
        assert!(!b.is_exhausted());
        assert_eq!(b.begin_recovery(s(4)), Ok(1));
    }

    #[test]
    fn exhausted_never_allows() {
        let mut b = cb();
        let _ = b.begin_recovery(s(0));
        let _ = b.begin_recovery(s(0));
        let _ = b.begin_recovery(s(0));
        assert!(!b.allow(s(10_000)));
    }

    #[test]
    fn sustained_health_resets_attempts() {
        let mut b = cb();
        b.begin_recovery(s(0)).unwrap();
        b.record_success();
        b.note_healthy(s(10));
        b.note_healthy(s(40));
        assert_eq!(b.attempts(), 1);
        b.note_healthy(s(70));
        assert_eq!(b.attempts(), 0);
    }

    #[test]
    fn sustained_health_clears_exhaustion() {
        let mut b = cb();
        for t in 0..3 {
            let _ = b.begin_recovery(s(t));
        }
        assert!(b.is_exhausted());
        b.record_success();
        b.note_healthy(s(10));
        assert!(b.is_exhausted());
        b.note_healthy(s(80));
        assert!(!b.is_exhausted());
        assert_eq!(b.begin_recovery(s(81)), Ok(1));
    }

    #[test]
    fn failure_interrupts_healthy_streak() {
        let mut b = cb();
        b.begin_recovery(s(0)).unwrap();
        b.note_healthy(s(10));
        b.record_failure(s(30));
        b.note_healthy(s(80));
        b.note_healthy(s(100));
        assert_eq!(b.attempts(), 1);
    }

    #[test]
    fn begin_recovery_opens_with_cooldown() {
        let mut b = cb();
        b.begin_recovery(s(5)).unwrap();
        assert_eq!(b.remaining_cooldown(s(6)), s(9));
    }
}
