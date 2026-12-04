//! Bounded in-memory ring buffer of recent activity with filtering. Messages are redacted on
//! entry so secrets never reach the buffer.

use crate::redact::redact;
use cirquora_core::{ActivityEvent, LogLevel, ProxyId};
use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Clone, Debug, Default)]
pub struct ActivityFilter {
    pub min_level: Option<LogLevel>,
    /// Exact (case-insensitive) component match.
    pub component: Option<String>,
    pub proxy: Option<ProxyId>,
    /// Case-insensitive substring of the message.
    pub text: Option<String>,
    /// Max number of (newest) results; `None` = all.
    pub limit: Option<usize>,
}

impl ActivityFilter {
    // `map_or(true, ..)` instead of `is_none_or` keeps the workspace MSRV (1.80).
    #[allow(clippy::unnecessary_map_or)]
    fn matches(&self, e: &ActivityEvent, text_lc: Option<&str>) -> bool {
        self.min_level.map_or(true, |l| e.level >= l)
            && self
                .component
                .as_ref()
                .map_or(true, |c| e.component.eq_ignore_ascii_case(c))
            && self
                .proxy
                .as_ref()
                .map_or(true, |p| e.proxy.as_ref() == Some(p))
            && text_lc.map_or(true, |t| e.message.to_lowercase().contains(t))
    }
}

#[derive(Debug)]
struct Inner {
    buf: VecDeque<ActivityEvent>,
    evicted: u64,
}

#[derive(Debug)]
pub struct ActivityLog {
    capacity: usize,
    inner: Mutex<Inner>,
}

impl ActivityLog {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            inner: Mutex::new(Inner {
                buf: VecDeque::with_capacity(capacity.min(4096)),
                evicted: 0,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Append an event (message is redacted); evicts the oldest when full.
    pub fn push(&self, mut e: ActivityEvent) {
        e.message = redact(&e.message);
        let mut g = self.lock();
        if g.buf.len() >= self.capacity {
            g.buf.pop_front();
            g.evicted += 1;
        }
        g.buf.push_back(e);
    }

    /// Oldest-to-newest matching events (the newest `limit` of them).
    pub fn query(&self, f: &ActivityFilter) -> Vec<ActivityEvent> {
        let text_lc = f.text.as_ref().map(|t| t.to_lowercase());
        let g = self.lock();
        let mut out: Vec<ActivityEvent> = g
            .buf
            .iter()
            .rev()
            .filter(|e| f.matches(e, text_lc.as_deref()))
            .take(f.limit.unwrap_or(usize::MAX))
            .cloned()
            .collect();
        out.reverse();
        out
    }

    pub fn len(&self) -> usize {
        self.lock().buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn capacity(&self) -> usize {
        self.capacity
    }
    /// Number of events dropped due to the capacity limit.
    pub fn evicted(&self) -> u64 {
        self.lock().evicted
    }
    pub fn clear(&self) {
        self.lock().buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(i: i64, level: LogLevel, comp: &str, msg: &str) -> ActivityEvent {
        ActivityEvent {
            ts_ms: i,
            level,
            component: comp.into(),
            proxy: None,
            message: msg.into(),
        }
    }

    #[test]
    fn capacity_is_enforced_oldest_evicted() {
        let l = ActivityLog::new(3);
        for i in 0..10 {
            l.push(ev(i, LogLevel::Info, "x", "m"));
        }
        let all = l.query(&ActivityFilter::default());
        assert_eq!(
            all.iter().map(|e| e.ts_ms).collect::<Vec<_>>(),
            vec![7, 8, 9]
        );
        assert_eq!(l.evicted(), 7);
        assert_eq!(l.len(), 3);
    }

    #[test]
    fn filters() {
        let l = ActivityLog::new(100);
        l.push(ev(1, LogLevel::Debug, "engine", "bootstrap 10%"));
        l.push(ev(2, LogLevel::Info, "proxy", "listening"));
        l.push(ev(3, LogLevel::Warn, "health", "Probe Slow"));
        l.push(ev(4, LogLevel::Error, "health", "probe failed"));
        let q = |f: ActivityFilter| l.query(&f).iter().map(|e| e.ts_ms).collect::<Vec<_>>();
        assert_eq!(
            q(ActivityFilter {
                min_level: Some(LogLevel::Warn),
                ..Default::default()
            }),
            vec![3, 4]
        );
        assert_eq!(
            q(ActivityFilter {
                component: Some("HEALTH".into()),
                ..Default::default()
            }),
            vec![3, 4]
        );
        assert_eq!(
            q(ActivityFilter {
                text: Some("PROBE".into()),
                ..Default::default()
            }),
            vec![3, 4]
        );
        assert_eq!(
            q(ActivityFilter {
                text: Some("probe".into()),
                min_level: Some(LogLevel::Error),
                ..Default::default()
            }),
            vec![4]
        );
        assert_eq!(
            q(ActivityFilter {
                limit: Some(2),
                ..Default::default()
            }),
            vec![3, 4]
        );
    }

    #[test]
    fn proxy_filter() {
        let l = ActivityLog::new(10);
        let mut a = ev(1, LogLevel::Info, "proxy", "a");
        a.proxy = Some(ProxyId::from("p1"));
        l.push(a);
        l.push(ev(2, LogLevel::Info, "proxy", "b"));
        let r = l.query(&ActivityFilter {
            proxy: Some(ProxyId::from("p1")),
            ..Default::default()
        });
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn secrets_are_redacted_on_push() {
        let l = ActivityLog::new(10);
        l.push(ev(1, LogLevel::Info, "x", "auth failed password=hunter2"));
        let r = l.query(&ActivityFilter::default());
        assert!(!r[0].message.contains("hunter2"));
        assert!(r[0].message.contains("[REDACTED]"));
    }

    #[test]
    fn zero_capacity_is_clamped() {
        let l = ActivityLog::new(0);
        l.push(ev(1, LogLevel::Info, "x", "a"));
        l.push(ev(2, LogLevel::Info, "x", "b"));
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn concurrent_push_stays_bounded() {
        let l = std::sync::Arc::new(ActivityLog::new(50));
        let ts: Vec<_> = (0..4)
            .map(|t| {
                let l = l.clone();
                std::thread::spawn(move || {
                    for i in 0..2000 {
                        l.push(ev(i + t, LogLevel::Info, "x", "m"));
                    }
                })
            })
            .collect();
        for t in ts {
            t.join().unwrap();
        }
        assert_eq!(l.len(), 50);
        assert_eq!(l.evicted(), 8000 - 50);
    }
}
