//! Recovery and race-condition behaviour against the deterministic mock engine: the engine dying
//! mid-run, the circuit breaker (exhaustion and reset), mass simultaneous restarts, shutdown while
//! starting, control-operation races, unwritable / truncated data directories and timer sources.

mod common;
use cirquora_core::*;
use cirquora_daemon::Manager;
use cirquora_engine::{MockBehavior, MockEngine};
use common::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn serving(s: HealthState) -> bool {
    s.is_serving()
}

async fn make(mgr: &Manager, name: &str, attempts: u32) -> ProxyId {
    let mut p = new_proxy(mgr, name).await;
    p.overrides.recovery = Some(fast_recovery(attempts));
    mgr.create_proxy(p).await.unwrap().config.id
}

/// Degraded -> Recovering -> Ready, observed in this order (the engine process "dies" mid-run).
#[tokio::test]
async fn engine_death_walks_degraded_recovering_ready_in_order() {
    let e = env().await;
    let id = make(&e.mgr, "a", 10).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;

    e.engine.crash("simulated engine process exit");
    let seen = observe_until(&e.mgr, &id, |s| s == HealthState::Recovering, 10).await;
    assert!(
        !seen.contains(&HealthState::Failed),
        "must not skip recovery: {seen:?}"
    );
    let seen2 = observe_until(&e.mgr, &id, |s| s == HealthState::Healthy, 15).await;
    assert!(!seen2.contains(&HealthState::Failed), "{seen2:?}");
    assert_eq!(e.mgr.engine_status().state, EngineState::Ready);
    e.mgr.shutdown().await;
}

/// Exhausted recovery is sticky: no further automatic attempts, nothing listens, and it takes
/// a manual start to leave `Failed`.
#[tokio::test]
async fn exhausted_recovery_is_failed_and_sticky() {
    let e = env().await;
    let id = make(&e.mgr, "a", 2).await;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    let port = e.mgr.get_proxy(&id).unwrap().config.listen_port;

    e.engine.set_fail_start(true);
    e.engine.crash("gone");
    wait_state(&e.mgr, &id, |s| s == HealthState::Failed, 20).await;
    // Sticky: still Failed after several backoff periods, even once the cause is gone.
    e.engine.set_fail_start(false);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(
        e.mgr.get_proxy(&id).unwrap().status.state,
        HealthState::Failed,
        "Failed is sticky without a manual restart"
    );
    assert!(port_is_free(port).await, "fail-closed: nothing listens");
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 10).await;
    e.mgr.shutdown().await;
}

/// The attempt counter is not a lifetime budget: sustained health resets it. With only 3
/// attempts allowed, five separate outages (each followed by long enough health) all recover.
#[tokio::test]
async fn circuit_breaker_resets_after_sustained_health() {
    let e = env().await;
    // Slow retries (up to 400 ms apart) so that the few milliseconds between noticing an outage
    // and ending it cannot burn the whole budget of 3 attempts, even on a loaded machine.
    let mut p = new_proxy(&e.mgr, "a").await;
    p.overrides.recovery = Some(RecoverySettings {
        enabled: true,
        max_attempts: 3,
        base_backoff_ms: 400,
        max_backoff_ms: 800,
        auto_recover: false,
    });
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
    for round in 0..5 {
        // Make the outage observable (otherwise an instant restart may go unnoticed), then
        // let the engine come back.
        e.engine.set_fail_start(true);
        e.engine.crash("flap");
        observe_until(&e.mgr, &id, |s| s != HealthState::Healthy, 30).await;
        e.engine.set_fail_start(false);
        let seen = observe_until(&e.mgr, &id, |s| s == HealthState::Healthy, 30).await;
        assert!(
            !seen.contains(&HealthState::Failed),
            "round {round}: {seen:?}"
        );
        // healthy_reset_after is 1 s in the fast supervisor
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            e.mgr.get_proxy(&id).unwrap().status.state,
            HealthState::Healthy,
            "round {round}"
        );
    }
    e.mgr.shutdown().await;
}

/// 40 endpoints lose their Tor client at the same moment while `max_parallel_starts` is 2:
/// all of them come back, none deadlocks, and no port is leaked or double-bound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mass_simultaneous_restart_bounded_by_max_parallel_starts() {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mgr = Manager::open(test_config(&dir.path().join("cirquora.db"), engine.clone()))
        .await
        .unwrap();
    let mut s = mgr.settings();
    s.limits.max_parallel_starts = 2;
    mgr.set_settings(s).await.unwrap();
    let mut ids = vec![];
    for i in 0..40 {
        ids.push(make(&mgr, &format!("e{i}"), 20).await);
    }
    let r = mgr.start_many(&ids).await;
    assert!(r.iter().all(|(_, r)| r.is_ok()), "{r:?}");
    let t = Instant::now();
    while !ids
        .iter()
        .all(|i| mgr.get_proxy(i).unwrap().status.state == HealthState::Healthy)
    {
        assert!(t.elapsed() < Duration::from_secs(60), "initial start stuck");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    engine.crash("everything dies at once");
    let t = Instant::now();
    loop {
        let healthy = ids
            .iter()
            .filter(|i| mgr.get_proxy(i).unwrap().status.state == HealthState::Healthy)
            .count();
        let failed = ids
            .iter()
            .filter(|i| mgr.get_proxy(i).unwrap().status.state == HealthState::Failed)
            .count();
        assert_eq!(failed, 0, "no endpoint may fail permanently");
        if healthy == ids.len() && mgr.engine_status().state == EngineState::Ready {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(90),
            "{healthy}/{} healthy after 90 s",
            ids.len()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Every endpoint serves traffic again.
    for id in ids.iter().step_by(7) {
        let port = mgr.get_proxy(id).unwrap().config.listen_port;
        let mut s = socks_connect(
            format!("127.0.0.1:{port}").parse().unwrap(),
            "x.invalid",
            1,
            None,
        )
        .await
        .unwrap();
        assert!(echo_roundtrip(&mut s).await);
    }
    let ports: Vec<u16> = ids
        .iter()
        .map(|i| mgr.get_proxy(i).unwrap().config.listen_port)
        .collect();
    mgr.shutdown().await;
    for p in ports {
        assert!(port_is_free(p).await, "port {p} leaked");
    }
}

/// Shutdown while an endpoint is still waiting for the Tor client to bootstrap: the start is
/// cancelled, shutdown completes within its deadline, nothing is left listening.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_while_starting_completes_and_leaks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let engine = MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_secs(3),
        ..MockBehavior::default()
    });
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    cfg.shutdown_deadline = Duration::from_secs(5);
    let mgr = Manager::open(cfg).await.unwrap();
    let mut ids = vec![];
    let mut ports = vec![];
    for i in 0..5 {
        let v = create(&mgr, &format!("e{i}")).await;
        ports.push(v.config.listen_port);
        ids.push(v.config.id);
    }
    let m2 = mgr.clone();
    let ids2 = ids.clone();
    let starting = tokio::spawn(async move { m2.start_many(&ids2).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = Instant::now();
    mgr.shutdown().await;
    assert!(t.elapsed() < Duration::from_secs(10), "shutdown hung");
    // Known gap: `ensure_engine` does not select on the manager's cancel token while the engine
    // bootstraps, so in-flight starts return only when the engine start itself returns (here
    // 3 s; up to `engine_start_timeout` with a real client).
    let res = tokio::time::timeout(Duration::from_secs(15), starting)
        .await
        .expect("start_many must not hang after shutdown")
        .expect("no panic");
    for (_, r) in res {
        assert!(r.is_err(), "a start cannot succeed while shutting down");
    }
    for p in ports {
        assert!(port_is_free(p).await, "port {p} leaked");
    }
}

/// Hammer rotate_ip / stop / start / delete / update on the same endpoints from many tasks.
/// Nothing may panic or hang; afterwards the catalogue, runtime and ports agree.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_rotate_stop_start_delete_races_stay_consistent() {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    cfg.rotation.delay_min = Duration::from_millis(1);
    cfg.rotation.delay_max = Duration::from_millis(5);
    cfg.rotation.wait_deadline = Duration::from_secs(5);
    cfg.rotation.probe_timeout = Duration::from_secs(5);
    let mgr = Manager::open(cfg).await.unwrap();
    let e = Env { dir, mgr, engine };
    let mut ids = vec![];
    let mut ports = std::collections::HashMap::new();
    for i in 0..6 {
        let v = create(&e.mgr, &format!("e{i}")).await;
        ports.insert(v.config.id.clone(), v.config.listen_port);
        ids.push(v.config.id);
    }
    e.mgr.start_many(&ids).await;
    let stop_at = Instant::now() + Duration::from_secs(4);
    // (worker, kind, endpoint index, started): what is in flight when something hangs.
    type Inflight = Arc<std::sync::Mutex<Vec<(u32, usize, usize, Instant)>>>;
    let inflight: Inflight = Default::default();
    let mut hs = vec![];
    for w in 0..8u32 {
        let inflight = inflight.clone();
        let m = e.mgr.clone();
        let ids = ids.clone();
        hs.push(tokio::spawn(async move {
            let mut n = w as usize;
            while Instant::now() < stop_at {
                let idx = n % ids.len();
                let id = ids[idx].clone();
                n = n.wrapping_mul(31).wrapping_add(7 + w as usize);
                // Individual operations may fail (not found, not serving, ...): only a panic or
                // a hang is a bug.
                let kind = n % 6;
                let op_started = Instant::now();
                inflight.lock().unwrap().push((w, kind, idx, op_started));
                tokio::time::timeout(Duration::from_secs(60), async {
                    match kind {
                        0 => {
                            let _ = m.rotate_ip(&[id], true).await;
                        }
                        1 => {
                            let _ = m.stop_proxy(&id, false).await;
                        }
                        2 => {
                            let _ = m.start_proxy(&id).await;
                        }
                        3 => {
                            let _ = m.restart_proxy(&id).await;
                        }
                        4 => {
                            // delete is rare so that the others have something to race with
                            if n % 24 == 4 {
                                let _ = m.delete_proxy(&id).await;
                            }
                        }
                        _ => {
                            let _ = m.rotate_ip_all(false).await;
                        }
                    }
                })
                .await
                .unwrap_or_else(|_| {
                    let now: Vec<_> = inflight
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(w, k, i, t)| format!("w{w} kind{k} ep{i} {:?}", t.elapsed()))
                        .collect();
                    let st = m.get_proxy(&ids[idx]).map(|v| format!("{:?}", v.status.state));
                    panic!(
                        "state of ep{idx}: {st:?}; operation kind {kind} on ep{idx} hung (0 rotate,1 stop,2 start,3 restart,4 delete,5 rotate_all); in flight: {now:?}"
                    )
                });
                inflight
                    .lock()
                    .unwrap()
                    .retain(|(ww, _, _, t)| !(*ww == w && *t == op_started));
                let took = op_started.elapsed();
                if took > Duration::from_secs(3) {
                    eprintln!("slow op kind {kind}: {took:?}");
                }
                tokio::task::yield_now().await;
            }
        }));
    }
    for h in hs {
        h.await.expect("no panic");
    }
    // Quiesce: stop whatever is left, then check invariants.
    let left = e.mgr.list_proxies().await.unwrap();
    for v in &left {
        e.mgr.stop_proxy(&v.config.id, false).await.unwrap();
    }
    let left = e.mgr.list_proxies().await.unwrap();
    for v in &left {
        assert_eq!(v.status.state, HealthState::Stopped, "{}", v.config.name);
    }
    let alive: std::collections::HashSet<_> = left.iter().map(|v| v.config.id.clone()).collect();
    for (id, port) in &ports {
        assert!(port_is_free(*port).await, "port {port} leaked");
        assert_eq!(
            e.mgr.get_proxy(id).is_ok(),
            alive.contains(id),
            "catalogue and lookup disagree"
        );
    }
    // A deleted endpoint's port is reusable and the survivors still start.
    for v in &left {
        e.mgr.start_proxy(&v.config.id).await.unwrap();
        assert!(serving(e.mgr.get_proxy(&v.config.id).unwrap().status.state));
    }
    e.mgr.shutdown().await;
}

// Only the unix-only tests below ask this (permissions are not enforced the same way elsewhere).
#[cfg(unix)]
fn running_as_root() -> bool {
    // SAFETY-free check: a root process can write into a 0555 directory.
    let d = tempfile::tempdir().unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let w = std::fs::write(d.path().join("x"), b"x").is_ok();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    w
}

/// A read-only data directory (also what a full disk looks like to the opener: the database
/// cannot be created) yields a clean error, never a panic, and leaves nothing behind.
#[cfg(unix)]
#[tokio::test]
async fn readonly_data_dir_gives_clean_error_without_litter() {
    use std::os::unix::fs::PermissionsExt;
    if running_as_root() {
        eprintln!("skipped: root ignores directory permissions");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = Manager::open(test_config(&data.join("cirquora.db"), mock())).await;
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = match r {
        Ok(_) => panic!("opening a database in a read-only directory must fail"),
        Err(e) => e,
    };
    assert!(!err.to_string().is_empty());
    let litter: Vec<_> = std::fs::read_dir(&data)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .collect();
    assert!(litter.is_empty(), "no partial files left: {litter:?}");
    // And the same directory works as soon as it is writable again.
    let m = Manager::open(test_config(&data.join("cirquora.db"), mock()))
        .await
        .unwrap();
    m.shutdown().await;
}

/// An existing database whose directory and file turn read-only: opening must not corrupt or
/// lose data; once writable again everything is still there.
#[cfg(unix)]
#[tokio::test]
async fn readonly_existing_database_never_loses_data() {
    use std::os::unix::fs::PermissionsExt;
    if running_as_root() {
        eprintln!("skipped: root ignores file permissions");
        return;
    }
    let e = env().await;
    for i in 0..5 {
        create(&e.mgr, &format!("keep{i}")).await;
    }
    let e = reopen(e).await; // flushes + closes the first manager
    e.mgr.shutdown().await;
    let db = e.db();
    let dir = e.dir.path().to_path_buf();
    drop(e.mgr);
    let before = std::fs::read(&db).unwrap();
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = Manager::open(test_config(&db, mock())).await;
    if let Ok(m) = &r {
        // Allowed to come up (read-only mode); it must at least show the data.
        assert_eq!(m.list_proxies().await.unwrap().len(), 5);
    }
    if let Ok(m) = r {
        m.shutdown().await;
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
    let corrupt_aside = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
    assert!(
        !corrupt_aside,
        "a permission problem must not be treated as corruption"
    );
    let m = Manager::open(test_config(&db, mock())).await.unwrap();
    assert_eq!(m.list_proxies().await.unwrap().len(), 5, "no data lost");
    assert!(std::fs::metadata(&db).unwrap().len() >= before.len() as u64 / 2);
    m.shutdown().await;
}

/// A database cut short (crash while copying, partial restore) is handled without a panic: it
/// either keeps its rows or is moved aside intact, and a working daemon results either way.
#[tokio::test]
async fn truncated_database_is_handled_and_daemon_runs() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cirquora.db");
    {
        let m = Manager::open(test_config(&db, mock())).await.unwrap();
        for i in 0..30 {
            create(&m, &format!("p{i}")).await;
        }
        m.shutdown().await;
    }
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    let full = std::fs::read(&db).unwrap();
    assert!(full.len() > 8192);
    std::fs::write(&db, &full[..full.len() / 2]).unwrap();
    let m = Manager::open(test_config(&db, mock()))
        .await
        .expect("a damaged database must not prevent startup");
    let n = m.list_proxies().await.unwrap().len();
    let moved = m.storage().recovery_report().corrupt_db_moved_to.clone();
    assert!(
        n == 30 || moved.is_some(),
        "rows lost silently: {n}/30, no report"
    );
    if let Some(p) = moved {
        assert!(p.exists(), "damaged file kept for forensics");
    }
    let v = create(&m, "after").await;
    m.start_proxy(&v.config.id).await.unwrap();
    m.shutdown().await;
}

/// Rotation timers run on the monotonic clock. A wall-clock step (NTP, DST, manual change)
/// cannot be injected without root, so this guards the cause instead: scheduling code must not
/// derive due times from `SystemTime`/`now_unix`, and the interval timer must still fire on
/// schedule under the test's scaled interval.
#[tokio::test(flavor = "multi_thread")]
async fn rotation_scheduler_uses_monotonic_time() {
    let src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/rotation.rs")).unwrap();
    let start = src
        .find("next_auto")
        .expect("scheduler uses next_auto deadlines");
    let sched = &src[start.saturating_sub(2000)..];
    let loop_body: String = sched
        .lines()
        .filter(|l| l.contains("Instant::now()"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !loop_body.is_empty(),
        "timer deadlines are computed from Instant"
    );
    assert!(
        !sched.contains("SystemTime::now() + ") && !sched.contains("now_unix() +"),
        "due times must not be wall-clock based"
    );

    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    cfg.rotation.delay_min = Duration::from_millis(1);
    cfg.rotation.delay_max = Duration::from_millis(5);
    cfg.rotation.tick = Duration::from_millis(20);
    cfg.rotation.interval_divisor = 30;
    let mgr = Manager::open(cfg).await.unwrap();
    let mut p = new_proxy(&mgr, "auto").await;
    p.rotation = Some(RotationPolicy {
        interval_secs: Some(30),
        sticky: false,
    });
    let id = mgr.create_proxy(p).await.unwrap().config.id;
    mgr.start_proxy(&id).await.unwrap();
    let t = Instant::now();
    while engine.generation(id.as_str()) < 2 {
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "scaled 1 s interval did not fire twice in 15 s"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    mgr.shutdown().await;
}

#[allow(dead_code)]
fn _unused(_: Arc<MockEngine>) {}

/// A failed start on a read-only database can leave read-only `-wal`/`-shm` files behind (SQLite
/// gives sidecars the permissions of the database). Once the database itself is writable again,
/// those leftovers must not keep failing every later start: we own them, so they are repaired.
#[cfg(unix)]
#[tokio::test]
async fn readonly_wal_shm_leftovers_do_not_block_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    if running_as_root() {
        eprintln!("skipped: root ignores file permissions");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cirquora.db");
    // Real leftovers: copy the sidecars of a database that is still open (crash-like state).
    let mut settings = cirquora_core::AppSettings::default();
    {
        let st = cirquora_storage::Storage::open(&db).await.unwrap();
        settings.theme = cirquora_core::Theme::Dark;
        st.set_settings(&settings).await.unwrap();
        for side in ["-wal", "-shm"] {
            let p = format!("{}{side}", db.display());
            std::fs::copy(&p, format!("{p}.keep")).unwrap();
        }
        st.close().await;
    }
    for side in ["-wal", "-shm"] {
        let p = format!("{}{side}", db.display());
        std::fs::rename(format!("{p}.keep"), &p).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o444)).unwrap();
    }
    let m = Manager::open(test_config(&db, mock()))
        .await
        .expect("read-only sidecars we own must be repaired, not fatal");
    // And a write works (this is what failed with "attempt to write a readonly database").
    let mut s = m.settings();
    s.language = "en".into();
    m.set_settings(s).await.expect("writes must work");
    m.shutdown().await;
}
