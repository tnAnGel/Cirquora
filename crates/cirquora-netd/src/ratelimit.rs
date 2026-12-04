//! Token bucket (tokio clock, so tests can pause time).

use tokio::time::Instant;

#[derive(Debug)]
pub struct RateLimiter {
    capacity: f64,
    per_sec: f64,
    tokens: f64,
    last: Instant,
}

impl RateLimiter {
    pub fn new(capacity: u32, per_sec: f64) -> Self {
        Self {
            capacity: capacity as f64,
            per_sec,
            tokens: capacity as f64,
            last: Instant::now(),
        }
    }
    pub fn try_take(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * self.per_sec).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn burst_then_refill() {
        let mut r = RateLimiter::new(3, 1.0);
        assert!(r.try_take() && r.try_take() && r.try_take());
        assert!(!r.try_take());
        tokio::time::advance(Duration::from_millis(1100)).await;
        assert!(r.try_take());
        assert!(!r.try_take());
    }
}
