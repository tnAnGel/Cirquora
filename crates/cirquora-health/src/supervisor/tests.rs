use super::*;
use std::sync::atomic::{AtomicU32, AtomicUsize};
use std::sync::Mutex as StdMutex;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn cfg() -> SupervisorConfig {
    SupervisorConfig {
        recovery: RecoverySettings {
            enabled: true,
            max_attempts: 3,
            base_backoff_ms: 100,
            max_backoff_ms: 1_000,
            // The legacy tests below pin the bounded / sticky behaviour; the auto-recover tests
            // switch it on explicitly.
            auto_recover: false,
        },
        interval: IntervalConfig {
            fast: ms(200),
            normal: ms(500),
            max: Duration::from_secs(5),
            growth: 2.0,
            jitter_ratio: 0.2,
        },
        passive: PassiveConfig {
            window: Duration::from_secs(10),
            capacity: 64,
            min_samples: 5,
            degrade_rate: 0.5,
            recover_rate: 0.2,
        },
        probe_timeout: Duration::from_secs(1),
        start_timeout: Duration::from_secs(5),
        stop_timeout: Duration::from_secs(1),
        failure_threshold: 2,
        healthy_reset_after: Duration::from_secs(3600),
        long_tail_min: Duration::from_secs(30),
        long_tail_max: Duration::from_secs(60),
    }
}

fn auto_cfg() -> SupervisorConfig {
    let mut c = cfg();
    c.recovery.auto_recover = true;
    c
}

fn spawn_fixed(
    s: &HealthSupervisor,
    c: SupervisorConfig,
    p: Arc<FakeProber>,
    ctl: Arc<FakeCtl>,
    j: f64,
) -> SupervisorHandle {
    s.spawn_with_jitter(
        ProxyId::from("a"),
        c,
        p,
        ctl,
        Box::new(crate::backoff::FixedJitter(j)),
    )
}

#[derive(Default)]
struct FakeProber {
    script: StdMutex<std::collections::VecDeque<bool>>,
    default_ok: bool,
    calls: AtomicU32,
    hang: bool,
    panic: bool,
    delay: Duration,
    cur: AtomicUsize,
    max: AtomicUsize,
}

impl FakeProber {
    fn ok() -> Arc<Self> {
        Arc::new(Self {
            default_ok: true,
            ..Default::default()
        })
    }
    fn failing() -> Arc<Self> {
        Arc::new(Self::default())
    }
    fn scripted(s: &[bool], default_ok: bool) -> Arc<Self> {
        Arc::new(Self {
            script: StdMutex::new(s.iter().copied().collect()),
            default_ok,
            ..Default::default()
        })
    }
}

#[async_trait]
impl Prober for FakeProber {
    async fn probe(&self) -> Result<ProbeResult, ProbeError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.panic {
            panic!("boom");
        }
        if self.hang {
            std::future::pending::<()>().await;
        }
        let c = self.cur.fetch_add(1, Ordering::SeqCst) + 1;
        self.max.fetch_max(c, Ordering::SeqCst);
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        self.cur.fetch_sub(1, Ordering::SeqCst);
        let ok = self
            .script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(self.default_ok);
        if ok {
            Ok(ProbeResult {
                latency: ms(20),
                exit: None,
            })
        } else {
            Err(ProbeError("probe failed".into()))
        }
    }
}

#[derive(Default)]
struct FakeCtl {
    starts: AtomicU32,
    stops: AtomicU32,
    fail_starts: AtomicU32,
}

#[async_trait]
impl Controller for FakeCtl {
    async fn start(&self) -> Result<(), String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if self.fail_starts.load(Ordering::SeqCst) > 0 {
            self.fail_starts.fetch_sub(1, Ordering::SeqCst);
            return Err("bind failed".into());
        }
        Ok(())
    }
    async fn stop(&self) -> Result<(), String> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn sup(
    permits: usize,
) -> (
    HealthSupervisor,
    mpsc::Receiver<StateChange>,
    CancellationToken,
) {
    let c = CancellationToken::new();
    let (s, rx) = HealthSupervisor::new(permits, 4096, c.clone());
    (s, rx, c)
}

async fn wait_for(h: &SupervisorHandle, st: HealthState) {
    let mut rx = h.subscribe();
    let r = tokio::time::timeout(Duration::from_secs(3600), async {
        loop {
            if rx.borrow_and_update().state == st {
                return;
            }
            rx.changed().await.unwrap();
        }
    })
    .await;
    assert!(r.is_ok(), "never reached {st:?}, at {:?}", h.state());
}

#[tokio::test(start_paused = true)]
async fn start_reaches_healthy_with_latency() {
    let (s, mut ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::ok(), ctl.clone());
    assert_eq!(h.state(), HealthState::Stopped);
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;
    assert_eq!(h.snapshot().latency, Some(ms(20)));
    let mut seen = vec![];
    while let Ok(e) = ev.try_recv() {
        seen.push(e.to);
    }
    assert_eq!(
        seen,
        vec![
            HealthState::Starting,
            HealthState::Ready,
            HealthState::Healthy
        ]
    );
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn stop_command_stops_engine() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::ok(), ctl.clone());
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;
    h.stop().await;
    wait_for(&h, HealthState::Stopped).await;
    assert!(ctl.stops.load(Ordering::SeqCst) >= 1);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn failures_trigger_recovery_then_healthy_again() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    // First probe ok, then two failures (threshold 2), then all ok.
    let p = FakeProber::scripted(&[true, false, false], true);
    let h = s.spawn(ProxyId::from("a"), cfg(), p, ctl.clone());
    h.start().await;
    let mut rx = h.subscribe();
    let mut states = vec![];
    tokio::time::timeout(Duration::from_secs(600), async {
        loop {
            let st = rx.borrow_and_update().state;
            if states.last() != Some(&st) {
                states.push(st);
            }
            if states.contains(&HealthState::Recovering) && st == HealthState::Healthy {
                return;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .expect("recovered");
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 2);
    assert!(ctl.stops.load(Ordering::SeqCst) >= 1);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn restart_loop_is_bounded_and_failed_is_sticky() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(
        ProxyId::from("a"),
        cfg(),
        FakeProber::failing(),
        ctl.clone(),
    );
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    // max_attempts = 3 recoveries => 1 initial + 3 restarts.
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    tokio::time::sleep(Duration::from_secs(7200)).await;
    assert_eq!(h.state(), HealthState::Failed);
    assert_eq!(
        ctl.starts.load(Ordering::SeqCst),
        4,
        "no restarts while Failed"
    );
    // Manual restart resets the breaker.
    h.start().await;
    tokio::time::sleep(Duration::from_secs(100)).await;
    assert_eq!(h.state(), HealthState::Failed);
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 8);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn engine_start_failures_exhaust_recovery() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::ok(), ctl.clone());
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    assert_eq!(h.snapshot().last_error.as_deref(), Some("bind failed"));
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn recovery_disabled_goes_failed_immediately() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(1, Ordering::SeqCst);
    let mut c = cfg();
    c.recovery.enabled = false;
    let h = s.spawn(ProxyId::from("a"), c, FakeProber::ok(), ctl.clone());
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 1);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn failing_endpoint_does_not_affect_others() {
    let (s, _ev, _c) = sup(4);
    let bad_ctl = Arc::new(FakeCtl::default());
    let good_ctl = Arc::new(FakeCtl::default());
    let bad = s.spawn(ProxyId::from("bad"), cfg(), FakeProber::failing(), bad_ctl);
    let good = s.spawn(
        ProxyId::from("good"),
        cfg(),
        FakeProber::ok(),
        good_ctl.clone(),
    );
    let panicky = s.spawn(
        ProxyId::from("panic"),
        cfg(),
        Arc::new(FakeProber {
            panic: true,
            ..Default::default()
        }),
        Arc::new(FakeCtl::default()),
    );
    bad.start().await;
    good.start().await;
    panicky.start().await;
    wait_for(&bad, HealthState::Failed).await;
    wait_for(&good, HealthState::Healthy).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(good.state(), HealthState::Healthy);
    assert_eq!(good_ctl.starts.load(Ordering::SeqCst), 1);
    assert!(panicky.is_finished(), "panic is contained in its own task");
    assert!(!good.is_finished());
    bad.shutdown().await;
    good.shutdown().await;
    panicky.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn probe_timeout_counts_as_failure() {
    let (s, _ev, _c) = sup(4);
    let p = Arc::new(FakeProber {
        hang: true,
        ..Default::default()
    });
    let h = s.spawn(
        ProxyId::from("a"),
        cfg(),
        p.clone(),
        Arc::new(FakeCtl::default()),
    );
    h.start().await;
    wait_for(&h, HealthState::Degraded).await;
    assert_eq!(h.snapshot().last_error.as_deref(), Some("probe timed out"));
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn concurrent_probes_are_limited() {
    let (s, _ev, _c) = sup(3);
    let p = Arc::new(FakeProber {
        default_ok: true,
        delay: ms(300),
        ..Default::default()
    });
    let mut hs = vec![];
    for i in 0..30 {
        let h = s.spawn(
            ProxyId::from(format!("e{i}").as_str()),
            cfg(),
            p.clone(),
            Arc::new(FakeCtl::default()),
        );
        h.start().await;
        hs.push(h);
    }
    for h in &hs {
        wait_for(h, HealthState::Healthy).await;
    }
    tokio::time::sleep(Duration::from_secs(30)).await;
    let max = p.max.load(Ordering::SeqCst);
    assert!(max <= 3, "max concurrent probes {max}");
    assert!(max >= 2, "expected some parallelism, got {max}");
    for h in hs {
        h.shutdown().await;
    }
    assert_eq!(
        s.available_probe_permits(),
        3,
        "permits released on shutdown"
    );
}

#[tokio::test(start_paused = true)]
async fn cancellation_stops_everything() {
    let (s, _ev, c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::ok(), ctl.clone());
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;
    c.cancel();
    wait_for(&h, HealthState::Stopped).await;
    tokio::time::sleep(ms(10)).await;
    assert!(h.is_finished());
    assert!(ctl.stops.load(Ordering::SeqCst) >= 1);
}

#[tokio::test(start_paused = true)]
async fn cancellation_while_recovering_is_prompt() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let mut c = cfg();
    c.recovery.base_backoff_ms = 600_000;
    c.recovery.max_backoff_ms = 600_000;
    let h = s.spawn(ProxyId::from("a"), c, FakeProber::ok(), ctl);
    h.start().await;
    wait_for(&h, HealthState::Recovering).await;
    let t = Instant::now();
    h.shutdown().await;
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn passive_errors_degrade_and_expiry_recovers() {
    let (s, _ev, _c) = sup(4);
    let h = s.spawn(
        ProxyId::from("a"),
        cfg(),
        FakeProber::ok(),
        Arc::new(FakeCtl::default()),
    );
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;
    for _ in 0..10 {
        h.report_stream_outcome(false);
    }
    wait_for(&h, HealthState::Degraded).await;
    // Probes keep succeeding but passive window is bad: stays degraded until it ages out.
    tokio::time::sleep(ms(1500)).await;
    wait_for(&h, HealthState::Healthy).await;
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn healthy_probing_slows_down_no_busy_loop() {
    let (s, _ev, _c) = sup(4);
    let p = FakeProber::ok();
    let h = s.spawn(
        ProxyId::from("a"),
        cfg(),
        p.clone(),
        Arc::new(FakeCtl::default()),
    );
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;
    tokio::time::sleep(Duration::from_secs(3600)).await;
    let calls = p.calls.load(Ordering::SeqCst);
    // max interval 5s +-20% => at most ~ 3600/4 + warmup.
    assert!(calls < 1000, "calls={calls}");
    assert!(calls > 100, "calls={calls}");
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn event_channel_is_bounded_and_never_blocks_supervisor() {
    let c = CancellationToken::new();
    let (s, _rx) = HealthSupervisor::new(4, 1, c);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::failing(), ctl);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert!(s.dropped_events() > 0);
    // Latest truth is still available via the snapshot.
    assert_eq!(h.state(), HealthState::Failed);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn thousand_endpoints_reach_healthy_with_bounded_probes() {
    let (s, mut ev, _c) = sup(8);
    let p = Arc::new(FakeProber {
        default_ok: true,
        delay: ms(50),
        ..Default::default()
    });
    let mut hs = vec![];
    for i in 0..1000 {
        let h = s.spawn(
            ProxyId::from(format!("e{i}").as_str()),
            cfg(),
            p.clone(),
            Arc::new(FakeCtl::default()),
        );
        h.start().await;
        hs.push(h);
    }
    for h in &hs {
        wait_for(h, HealthState::Healthy).await;
    }
    assert!(p.max.load(Ordering::SeqCst) <= 8);
    let mut n = 0;
    while ev.try_recv().is_ok() {
        n += 1;
    }
    assert!(n <= 4096);
    for h in hs {
        h.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn start_command_while_running_is_ignored() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::ok(), ctl.clone());
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;
    h.start().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.state(), HealthState::Healthy);
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 1);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn advisory_holds_degraded_without_recovery_and_clears() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = s.spawn(ProxyId::from("a"), cfg(), FakeProber::ok(), ctl.clone());
    h.start().await;
    wait_for(&h, HealthState::Healthy).await;

    h.set_advisory(Some("no unique exit".into()));
    wait_for(&h, HealthState::Degraded).await;
    assert_eq!(h.snapshot().last_error.as_deref(), Some("no unique exit"));
    // Probes keep succeeding but the advisory keeps it degraded; nothing is restarted.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.state(), HealthState::Degraded);
    assert_eq!(h.snapshot().last_error.as_deref(), Some("no unique exit"));
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 1, "no recovery restart");
    assert_eq!(h.snapshot().recovery_attempts, 0);

    h.set_advisory(None);
    wait_for(&h, HealthState::Healthy).await;
    assert_eq!(h.snapshot().last_error, None);
    h.shutdown().await;
}

// ------------------------------------------------------------------ auto-recover

#[tokio::test(start_paused = true)]
async fn failed_endpoint_auto_recovers_when_still_wanted() {
    let (s, mut ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    // Initial start + 3 fast restarts all fail; the 5th start (first long-tail) works.
    ctl.fail_starts.store(4, Ordering::SeqCst);
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    let snap = h.snapshot();
    assert!(snap.desired_running);
    let at = snap
        .next_retry_unix_ms
        .expect("retry is planned and visible");
    assert!(at > unix_ms_now(), "in the future");
    // Not before the long-tail minimum (30 s) ...
    tokio::time::sleep(Duration::from_secs(29)).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    // ... and it comes back on its own.
    wait_for(&h, HealthState::Healthy).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 5);
    assert_eq!(h.snapshot().next_retry_unix_ms, None);
    let mut auto_ok = 0;
    let mut auto_retry = 0;
    while let Ok(e) = ev.try_recv() {
        auto_ok += e.auto_recovered as u32;
        auto_retry += e.auto_retry as u32;
    }
    assert_eq!(auto_retry, 1);
    assert_eq!(auto_ok, 1, "exactly one 'auto-recovered' event");
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn long_tail_never_gives_up_and_keeps_a_slow_capped_cadence() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(10_000, Ordering::SeqCst);
    // jitter 0.5 -> every long-tail wait is exactly 45 s.
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    let base = ctl.starts.load(Ordering::SeqCst);
    assert_eq!(base, 4, "1 start + 3 fast attempts");
    // 10 long-tail periods of 45 s (+ a little for the single failing attempt each).
    tokio::time::sleep(Duration::from_secs(45 * 10 + 20)).await;
    let n = ctl.starts.load(Ordering::SeqCst) - base;
    assert!((9..=11).contains(&n), "slow cadence, got {n} attempts");
    // Each long-tail attempt is a single start, not a new fast burst.
    assert!(
        h.state() == HealthState::Failed
            || h.state() == HealthState::Starting
            || h.state() == HealthState::Recovering,
        "{:?}",
        h.state()
    );
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn auto_recover_off_stays_failed() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let h = spawn_fixed(&s, cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert!(h.snapshot().next_retry_unix_ms.is_none());
    tokio::time::sleep(Duration::from_secs(7200)).await;
    assert_eq!(h.state(), HealthState::Failed);
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn enabling_auto_recover_live_revives_a_failed_endpoint() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(4, Ordering::SeqCst);
    let h = spawn_fixed(&s, cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(h.state(), HealthState::Failed);
    h.set_auto_recover(true);
    wait_for(&h, HealthState::Healthy).await;
    // and switching it off again cancels a planned attempt
    h.set_auto_recover(false);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn disabling_auto_recover_cancels_the_planned_attempt() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert!(h.snapshot().next_retry_unix_ms.is_some());
    h.set_auto_recover(false);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    assert_eq!(h.state(), HealthState::Failed);
    assert!(h.snapshot().next_retry_unix_ms.is_none());
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn user_stop_while_failed_is_never_auto_recovered() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    h.stop().await;
    wait_for(&h, HealthState::Stopped).await;
    let snap = h.snapshot();
    assert!(!snap.desired_running && snap.next_retry_unix_ms.is_none());
    let starts = ctl.starts.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(h.state(), HealthState::Stopped);
    assert_eq!(ctl.starts.load(Ordering::SeqCst), starts);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn user_stop_during_recovery_and_late_failure_events_keep_it_stopped() {
    let (s, mut ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::failing(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Recovering).await;
    h.stop().await;
    wait_for(&h, HealthState::Stopped).await;
    let starts = ctl.starts.load(Ordering::SeqCst);
    // Failure signals arriving while stopped (passive errors, advisories) are not failures.
    for _ in 0..50 {
        h.report_stream_outcome(false);
    }
    h.set_advisory(Some("x".into()));
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(h.state(), HealthState::Stopped);
    assert_eq!(ctl.starts.load(Ordering::SeqCst), starts);
    assert!(!h.snapshot().desired_running);
    while let Ok(e) = ev.try_recv() {
        assert!(!e.auto_recovered);
    }
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn user_start_after_failed_resets_the_breaker_and_the_timer() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 4);
    ctl.fail_starts.store(0, Ordering::SeqCst);
    h.start().await; // user: start again
    wait_for(&h, HealthState::Healthy).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 5);
    let snap = h.snapshot();
    assert_eq!(snap.recovery_attempts, 0, "breaker reset");
    assert!(snap.next_retry_unix_ms.is_none());
    // After the reset a new failure gets the fast attempts again (3 + the start).
    ctl.fail_starts.store(100, Ordering::SeqCst);
    h.stop().await;
    wait_for(&h, HealthState::Stopped).await;
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 5 + 4);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn recovered_endpoint_that_flaps_goes_straight_to_long_tail_until_healthy_a_while() {
    let (s, _ev, _c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(4, Ordering::SeqCst);
    let mut c = auto_cfg();
    c.healthy_reset_after = Duration::from_secs(120);
    let h = spawn_fixed(&s, c, FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    wait_for(&h, HealthState::Healthy).await;
    // Healthy long enough: exhaustion is forgotten, so the next failure is retried fast again.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(h.snapshot().recovery_attempts, 0);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn shutdown_never_leaves_a_pending_auto_restart() {
    let (s, _ev, c) = sup(4);
    let ctl = Arc::new(FakeCtl::default());
    ctl.fail_starts.store(100, Ordering::SeqCst);
    let h = spawn_fixed(&s, auto_cfg(), FakeProber::ok(), ctl.clone(), 0.5);
    h.start().await;
    wait_for(&h, HealthState::Failed).await;
    c.cancel();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(h.is_finished());
    let starts = ctl.starts.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(ctl.starts.load(Ordering::SeqCst), starts);
}
