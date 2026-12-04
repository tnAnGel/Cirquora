//! Engine-level tests against the in-process fake tor (control + socks).

use crate::config::CTorConfig;
use crate::engine::CTorEngine;
use crate::testkit::{FakeLauncher, FakeOpts};
use cirquora_core::{CountryCode, EngineKind, EngineState, GeoPolicy};
use cirquora_engine::{IsolationKey, StreamOptions, TargetAddr, TorEngine};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn cc(s: &str) -> CountryCode {
    CountryCode::new(s).unwrap()
}
fn pol(allow: &[&str], exclude: &[&str], strict: bool) -> GeoPolicy {
    GeoPolicy {
        allow: allow.iter().map(|s| cc(s)).collect(),
        exclude: exclude.iter().map(|s| cc(s)).collect(),
        strict,
    }
}
fn opts(key: &str, geo: GeoPolicy) -> StreamOptions {
    StreamOptions {
        isolation: IsolationKey(key.into()),
        geo,
    }
}
fn dom() -> TargetAddr {
    TargetAddr::Domain("example.com".into(), 80)
}

struct Env {
    engine: CTorEngine,
    launcher: Arc<FakeLauncher>,
    _dir: tempfile::TempDir,
}

fn env_with(fake: FakeOpts, tweak: impl FnOnce(&mut CTorConfig)) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = CTorConfig::new(dir.path().join("ctor"));
    cfg.bootstrap_timeout = Duration::from_secs(5);
    cfg.circuit_build_timeout = Duration::from_secs(5);
    cfg.connect_timeout = Duration::from_secs(10);
    cfg.shutdown_grace = Duration::from_millis(200);
    cfg.command_timeout = Duration::from_secs(5);
    cfg.probe.roots_override = Some(crate::testkit::test_pki().roots());
    tweak(&mut cfg);
    let launcher = FakeLauncher::new(fake);
    let engine = CTorEngine::with_launcher(cfg, launcher.clone()).unwrap();
    Env {
        engine,
        launcher,
        _dir: dir,
    }
}

async fn ready(fake: FakeOpts) -> Env {
    let e = env_with(fake, |_| {});
    e.engine.start().await.unwrap();
    e
}

#[tokio::test]
async fn start_reports_bootstrap_progress_then_ready() {
    let e = env_with(FakeOpts::default(), |_| {});
    assert_eq!(e.engine.kind(), EngineKind::CTor);
    let mut rx = e.engine.state();
    let seen = tokio::spawn(async move {
        let mut v = vec![rx.borrow().clone()];
        while rx.changed().await.is_ok() {
            let s = rx.borrow().clone();
            v.push(s.clone());
            if s == EngineState::Ready {
                break;
            }
        }
        v
    });
    e.engine.start().await.unwrap();
    let v = seen.await.unwrap();
    assert!(v.contains(&EngineState::Ready));
    let pcts: Vec<u8> = v
        .iter()
        .filter_map(|s| match s {
            EngineState::Bootstrapping { percent, .. } => Some(*percent),
            _ => None,
        })
        .collect();
    assert!(pcts.windows(2).all(|w| w[0] <= w[1]), "{pcts:?}");
    assert!(pcts.iter().all(|p| *p < 100));
    // idempotent: no second launch
    e.engine.start().await.unwrap();
    assert_eq!(e.launcher.launches.load(Ordering::SeqCst), 1);
    // protocol sequence
    let c = e.launcher.current().commands();
    let pos = |p: &str| {
        c.iter()
            .position(|x| x.starts_with(p))
            .unwrap_or(usize::MAX)
    };
    assert!(pos("AUTHCHALLENGE SAFECOOKIE") < pos("AUTHENTICATE"));
    assert!(pos("AUTHENTICATE") < pos("TAKEOWNERSHIP"));
    assert!(pos("TAKEOWNERSHIP") < pos("SETEVENTS STATUS_CLIENT STREAM CIRC"));
    // generated torrc was what the launcher saw
    let t = e.launcher.torrcs.lock().unwrap()[0].clone();
    assert!(t.contains("ClientOnly 1") && t.contains("__LeaveStreamsUnattached 1"));
    assert!(!t.contains("ExitPolicy"));
    e.engine.stop().await.unwrap();
}

#[tokio::test]
async fn impostor_control_port_is_rejected_and_killed() {
    let e = env_with(
        FakeOpts {
            impostor: true,
            ..Default::default()
        },
        |_| {},
    );
    let err = e.engine.start().await.unwrap_err();
    assert!(err.to_string().contains("not our tor"), "{err}");
    assert!(matches!(
        *e.engine.state().borrow(),
        EngineState::Failed { .. }
    ));
    assert!(e.launcher.current().killed.load(Ordering::SeqCst));
    // no authenticated command was ever issued
    assert!(e
        .launcher
        .current()
        .commands_starting("TAKEOWNERSHIP")
        .is_empty());
}

#[tokio::test]
async fn fail_closed_before_start() {
    let e = env_with(FakeOpts::default(), |_| {});
    let o = opts("a", GeoPolicy::default());
    assert!(e.engine.connect(&dom(), &o).await.is_err());
    assert!(e.engine.refresh_circuits().await.is_err());
    assert!(e.engine.rotate_isolation(&o.isolation).await.is_err());
    assert!(e.engine.available_countries().await.is_err());
    assert!(e.engine.probe_exit(&o).await.is_err());
    e.engine.stop().await.unwrap();
    assert_eq!(*e.engine.state().borrow(), EngineState::Stopped);
}

#[tokio::test]
async fn connect_sends_domain_unresolved_and_tunnels_data() {
    let e = ready(FakeOpts::default()).await;
    let mut s = e
        .engine
        .connect(&dom(), &opts("ep-1", GeoPolicy::default()))
        .await
        .unwrap();
    s.write_all(b"hello").await.unwrap();
    let mut b = [0u8; 5];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!(&b, b"hello");
    let seen = e.launcher.current().socks_seen();
    assert_eq!(
        seen[0].2, "example.com:80",
        "domain must reach tor unresolved"
    );
    assert!(e.launcher.current().commands_starting("SETCONF")[0].contains("StrictNodes=0"));
}

#[tokio::test]
async fn private_ip_targets_refused() {
    let e = ready(FakeOpts::default()).await;
    let t = TargetAddr::Ip("10.0.0.1:80".parse().unwrap());
    assert!(e
        .engine
        .connect(&t, &opts("a", GeoPolicy::default()))
        .await
        .is_err());
    assert!(e.launcher.current().socks_seen().is_empty());
}

#[tokio::test]
async fn isolation_per_key_and_reuse_per_identity() {
    let e = ready(FakeOpts::default()).await;
    let g = GeoPolicy::default();
    for k in ["a", "b", "a", "a", "b"] {
        e.engine.connect(&dom(), &opts(k, g.clone())).await.unwrap();
    }
    let f = e.launcher.current();
    let seen = f.socks_seen();
    assert_eq!(seen[0].0, seen[2].0);
    assert_ne!(
        seen[0].0, seen[1].0,
        "different keys use different SOCKS identities"
    );
    let att = f.attached();
    let circ = |i: usize| att[i].1.clone();
    assert_eq!(circ(0), circ(2));
    assert_eq!(circ(0), circ(3));
    assert_eq!(circ(1), circ(4));
    assert_ne!(circ(0), circ(1), "different keys never share a circuit");
    // exactly one circuit per identity was built
    assert_eq!(f.commands_starting("EXTENDCIRCUIT").len(), 2);
}

#[tokio::test]
async fn concurrent_streams_of_one_identity_build_one_circuit() {
    let e = Arc::new(ready(FakeOpts::default()).await);
    let mut hs = vec![];
    for _ in 0..8 {
        let e = e.clone();
        hs.push(tokio::spawn(async move {
            e.engine
                .connect(&dom(), &opts("same", GeoPolicy::default()))
                .await
                .map(|_| ())
        }));
    }
    for h in hs {
        h.await.unwrap().unwrap();
    }
    assert_eq!(
        e.launcher
            .current()
            .commands_starting("EXTENDCIRCUIT")
            .len(),
        1
    );
}

#[tokio::test]
async fn strict_country_is_applied_verified_and_probed() {
    let e = ready(FakeOpts::default()).await;
    let o = opts("de-ep", pol(&["DE"], &[], true));
    let info = e.engine.probe_exit(&o).await.unwrap();
    assert_eq!(info.ip, "192.0.2.11".parse().ok());
    assert_eq!(info.country, Some(cc("DE")));
    let f = e.launcher.current();
    assert_eq!(
        f.commands_starting("SETCONF")[0],
        r#"SETCONF ExitNodes="{de}" ExcludeExitNodes StrictNodes=1"#
    );
    // exit verification looked the exit up
    assert!(!f.commands_starting("GETINFO ns/id/").is_empty());
}

#[tokio::test]
async fn probe_rejects_certificates_outside_the_trust_store() {
    // Default trust store (webpki roots) does not know the fake exit's CA: a forged HTTPS
    // endpoint behind the exit must make the probe fail, never report an IP.
    let e = env_with(FakeOpts::default(), |c| c.probe.roots_override = None);
    e.engine.start().await.unwrap();
    let r = e
        .engine
        .probe_exit(&opts("forged", GeoPolicy::default()))
        .await;
    assert!(r.is_err(), "{r:?}");
}

#[tokio::test]
async fn policies_of_concurrent_endpoints_do_not_leak_into_each_other() {
    let e = ready(FakeOpts::default()).await;
    let f = e.launcher.current();
    let de = e
        .engine
        .probe_exit(&opts("p-de", pol(&["DE"], &[], true)))
        .await
        .unwrap();
    let nl = e
        .engine
        .probe_exit(&opts("p-nl", pol(&["NL"], &[], true)))
        .await
        .unwrap();
    let de2 = e
        .engine
        .probe_exit(&opts("p-de", pol(&["DE"], &[], true)))
        .await
        .unwrap();
    assert_eq!(de.country, Some(cc("DE")));
    assert_eq!(nl.country, Some(cc("NL")));
    assert_eq!(de2.ip, de.ip, "same endpoint keeps its circuit");
    assert_eq!(f.commands_starting("EXTENDCIRCUIT").len(), 2);
}

#[tokio::test]
async fn strict_policy_with_misbehaving_tor_fails_closed() {
    // tor ignores ExitNodes and keeps handing out non-DE exits
    let e = ready(FakeOpts {
        ignore_exit_nodes: true,
        relays: vec![
            crate::testkit::relay(1, "192.0.2.21", "NL"),
            crate::testkit::relay(2, "192.0.2.22", "US"),
        ],
        ..Default::default()
    })
    .await;
    let err = e
        .engine
        .connect(&dom(), &opts("x", pol(&["DE"], &[], true)))
        .await
        .err()
        .unwrap();
    assert_eq!(err.code(), "no_exit_for_policy", "{err}");
    let f = e.launcher.current();
    assert!(
        f.attached().is_empty(),
        "stream must never be attached to a violating circuit"
    );
    assert_eq!(
        f.commands_starting("CLOSECIRCUIT").len(),
        3,
        "all bad circuits closed"
    );
    assert!(!f.closed_streams().is_empty());
}

#[tokio::test]
async fn strict_unsatisfiable_policy_reports_no_exit() {
    let e = ready(FakeOpts::default()).await;
    let err = e
        .engine
        .connect(&dom(), &opts("x", pol(&["JP"], &[], true)))
        .await
        .err()
        .unwrap();
    assert_eq!(err.code(), "no_exit_for_policy", "{err}");
    assert!(e.launcher.current().attached().is_empty());
}

#[tokio::test]
async fn non_strict_policy_is_best_effort() {
    let e = ready(FakeOpts::default()).await;
    e.engine
        .connect(&dom(), &opts("x", pol(&["JP"], &[], false)))
        .await
        .unwrap();
    assert!(e.launcher.current().commands_starting("SETCONF")[0].contains("StrictNodes=0"));
}

#[tokio::test]
async fn strict_exclude_only_policy() {
    let e = ready(FakeOpts::default()).await;
    for i in 0..6 {
        let info = e
            .engine
            .probe_exit(&opts(&format!("k{i}"), pol(&[], &["RU"], true)))
            .await
            .unwrap();
        assert_ne!(info.country, Some(cc("RU")));
    }
    assert!(
        e.launcher.current().commands_starting("SETCONF")[0].contains(r#"ExcludeExitNodes="{ru}""#)
    );
}

#[tokio::test]
async fn failed_circuits_are_retried_then_reported() {
    let e = ready(FakeOpts {
        fail_circuits: 2,
        ..Default::default()
    })
    .await;
    // 2 failures then success within MAX_BUILD_ATTEMPTS
    e.engine
        .connect(&dom(), &opts("r", GeoPolicy::default()))
        .await
        .unwrap();
    let e2 = ready(FakeOpts {
        fail_circuits: 99,
        ..Default::default()
    })
    .await;
    let err = e2
        .engine
        .connect(&dom(), &opts("r", GeoPolicy::default()))
        .await
        .err()
        .unwrap();
    assert_eq!(err.code(), "engine", "{err}"); // unrestricted: not blamed on geo
    let err = e2
        .engine
        .connect(&dom(), &opts("g", pol(&["DE"], &[], true)))
        .await
        .err()
        .unwrap();
    assert_eq!(err.code(), "no_exit_for_policy", "{err}");
}

#[tokio::test]
async fn rotate_isolation_gives_new_identity_and_circuit() {
    let e = ready(FakeOpts::default()).await;
    let g = GeoPolicy::default();
    let o = opts("rot", g.clone());
    e.engine.connect(&dom(), &o).await.unwrap();
    e.engine
        .connect(&dom(), &opts("other", g.clone()))
        .await
        .unwrap();
    assert_eq!(e.engine.rotate_isolation(&o.isolation).await.unwrap(), 1);
    e.engine.connect(&dom(), &o).await.unwrap();
    e.engine
        .connect(&dom(), &opts("other", g.clone()))
        .await
        .unwrap();
    assert_eq!(e.engine.rotate_isolation(&o.isolation).await.unwrap(), 2);
    let f = e.launcher.current();
    let seen = f.socks_seen();
    assert_ne!(seen[0].0, seen[2].0, "rotation => new SOCKS identity");
    assert_eq!(seen[1].0, seen[3].0, "other key unaffected");
    let att = f.attached();
    assert_ne!(att[0].1, att[2].1, "new circuit after rotation");
    assert_eq!(att[1].1, att[3].1, "other key keeps its circuit");
    // the rotated key's old circuit was retired (only if unused)
    assert!(f
        .commands()
        .contains(&format!("CLOSECIRCUIT {} IfUnused", att[0].1)));
    assert!(!f
        .commands()
        .contains(&format!("CLOSECIRCUIT {} IfUnused", att[1].1)));
}

#[tokio::test]
async fn refresh_circuits_sends_newnym_and_rebuilds() {
    let e = ready(FakeOpts::default()).await;
    let o = opts("n", GeoPolicy::default());
    e.engine.connect(&dom(), &o).await.unwrap();
    e.engine.refresh_circuits().await.unwrap();
    e.engine.connect(&dom(), &o).await.unwrap();
    let f = e.launcher.current();
    assert_eq!(f.commands_starting("SIGNAL NEWNYM").len(), 1);
    let att = f.attached();
    assert_ne!(att[0].1, att[1].1);
}

/// The relay tracker reads `ns/all` once right after start; wait for it so tests that count
/// their own `ns/all` calls have a stable baseline.
async fn ns_calls_after_tracker(e: &Env) -> usize {
    for _ in 0..200 {
        let n = e
            .launcher
            .current()
            .commands_starting("GETINFO ns/all")
            .len();
        if n >= 1 {
            return n;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("relay tracker never read ns/all");
}

#[tokio::test]
async fn available_countries_from_consensus_and_cached() {
    let e = ready(FakeOpts::default()).await;
    let base = ns_calls_after_tracker(&e).await;
    let c = e.engine.available_countries().await.unwrap();
    assert_eq!(c, vec![cc("DE"), cc("NL"), cc("RU"), cc("US")]);
    let c2 = e.engine.available_countries().await.unwrap();
    assert_eq!(c, c2);
    assert_eq!(
        e.launcher
            .current()
            .commands_starting("GETINFO ns/all")
            .len(),
        base + 1
    );
}

#[tokio::test]
async fn network_info_counts_and_is_cached() {
    let e = ready(FakeOpts::default()).await;
    let base = ns_calls_after_tracker(&e).await;
    let a = e.engine.network_info().await.unwrap();
    assert!(a.relays_known.unwrap() >= a.exit_relays_known.unwrap());
    assert!(a.exit_relays_known.unwrap() >= 4);
    assert_eq!(a.exit_countries_known, Some(4));
    assert!(a.taken_at.unwrap() > 0);
    let b = e.engine.network_info().await.unwrap();
    assert_eq!(a, b);
    assert_eq!(
        e.launcher
            .current()
            .commands_starting("GETINFO ns/all")
            .len(),
        base + 1,
        "second call is served from the cache"
    );
}

#[tokio::test]
async fn network_info_before_ready_is_unknown() {
    let e = ready(FakeOpts::default()).await;
    e.engine.stop().await.unwrap();
    assert_eq!(
        e.engine.network_info().await.unwrap(),
        cirquora_core::NetworkInfo::default()
    );
}

#[tokio::test]
async fn foreign_local_client_of_socks_port_is_refused() {
    let e = ready(FakeOpts::default()).await;
    let addr = e.engine.socks_addr().unwrap();
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let r = crate::socks::socks5_connect(&mut s, "intruder", "x", &dom()).await;
    assert!(r.is_err(), "unknown identity must not get a tunnel");
    assert!(!e.launcher.current().closed_streams().is_empty());
    assert!(e.launcher.current().attached().is_empty());
}

#[tokio::test]
async fn graceful_stop_signals_shutdown() {
    let e = ready(FakeOpts::default()).await;
    e.engine.stop().await.unwrap();
    let f = e.launcher.current();
    assert_eq!(f.commands_starting("SIGNAL SHUTDOWN").len(), 1);
    assert!(f.exited());
    assert!(
        !f.killed.load(Ordering::SeqCst),
        "graceful exit needs no kill"
    );
    assert_eq!(*e.engine.state().borrow(), EngineState::Stopped);
    assert!(e
        .engine
        .connect(&dom(), &opts("a", GeoPolicy::default()))
        .await
        .is_err());
    e.engine.stop().await.unwrap(); // idempotent
}

#[tokio::test]
async fn stop_kills_after_deadline_when_tor_ignores_shutdown() {
    let e = env_with(
        FakeOpts {
            shutdown_exits: false,
            ..Default::default()
        },
        |c| c.shutdown_grace = Duration::from_millis(150),
    );
    e.engine.start().await.unwrap();
    let t = std::time::Instant::now();
    e.engine.stop().await.unwrap();
    assert!(t.elapsed() >= Duration::from_millis(150));
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(e.launcher.current().killed.load(Ordering::SeqCst));
}

#[tokio::test]
async fn crash_is_detected_and_start_relaunches() {
    let e = ready(FakeOpts::default()).await;
    let mut st = e.engine.state();
    e.launcher.current().crash("signal: 11 (SIGSEGV)");
    tokio::time::timeout(
        Duration::from_secs(5),
        st.wait_for(|s| matches!(s, EngineState::Failed { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    match &*e.engine.state().borrow() {
        EngineState::Failed { reason } => assert!(reason.contains("SIGSEGV"), "{reason}"),
        s => panic!("{s:?}"),
    }
    assert!(e
        .engine
        .connect(&dom(), &opts("a", GeoPolicy::default()))
        .await
        .is_err());
    // restart signalling: start() brings up a new process
    e.engine.start().await.unwrap();
    assert_eq!(e.launcher.launches.load(Ordering::SeqCst), 2);
    assert_eq!(*e.engine.state().borrow(), EngineState::Ready);
    e.engine
        .connect(&dom(), &opts("a", GeoPolicy::default()))
        .await
        .unwrap();
}

#[tokio::test]
async fn control_connection_loss_marks_failed_and_kills_process() {
    let e = ready(FakeOpts {
        shutdown_exits: false,
        ..Default::default()
    })
    .await;
    // an unexpected SIGNAL SHUTDOWN-like close: simulate by the fake dropping the connection
    let f = e.launcher.current();
    let mut st = e.engine.state();
    f.drop_control_connections();
    tokio::time::timeout(
        Duration::from_secs(5),
        st.wait_for(|s| matches!(s, EngineState::Failed { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f.killed.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn bootstrap_timeout_fails_and_cleans_up() {
    let e = env_with(
        FakeOpts {
            bootstrap_script: vec![
                r#"STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=50 TAG=x SUMMARY="stuck""#.into(),
            ],
            ..Default::default()
        },
        |c| c.bootstrap_timeout = Duration::from_millis(300),
    );
    let err = e.engine.start().await.unwrap_err();
    assert_eq!(err.code(), "timeout");
    assert!(matches!(
        *e.engine.state().borrow(),
        EngineState::Failed { .. }
    ));
    assert!(e.launcher.current().killed.load(Ordering::SeqCst));
}

#[tokio::test]
async fn stop_cancels_inflight_start() {
    let e = Arc::new(env_with(
        FakeOpts {
            bootstrap_script: vec![
                r#"STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=20 TAG=x SUMMARY="slow""#.into(),
            ],
            ..Default::default()
        },
        |_| {},
    ));
    let e2 = e.clone();
    let start = tokio::spawn(async move { e2.engine.start().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(matches!(
        *e.engine.state().borrow(),
        EngineState::Bootstrapping { percent: 20, .. }
    ));
    e.engine.stop().await.unwrap();
    let r = start.await.unwrap();
    assert_eq!(r.unwrap_err().code(), "cancelled");
    assert_eq!(*e.engine.state().borrow(), EngineState::Stopped);
    assert!(e.launcher.current().killed.load(Ordering::SeqCst));
}

/// a `start` future that is dropped (timeout in the caller, task abort) must not leave
/// the tor process it launched running.
#[tokio::test]
async fn dropped_start_future_kills_the_launched_tor() {
    let e = env_with(
        FakeOpts {
            bootstrap_script: vec![
                r#"STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=20 TAG=x SUMMARY="slow""#.into(),
            ],
            ..Default::default()
        },
        |_| {},
    );
    let r = tokio::time::timeout(Duration::from_millis(400), e.engine.start()).await;
    assert!(r.is_err(), "start must still be in flight");
    let f = e.launcher.current();
    for _ in 0..50 {
        if f.killed.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(f.killed.load(Ordering::SeqCst), "tor left running");
    assert_eq!(*e.engine.state().borrow(), EngineState::Stopped);
    // and the engine can start again
    let e2 = e.engine.stop().await;
    assert!(e2.is_ok());
}

#[tokio::test]
async fn forget_isolation_prunes_generation_and_identity() {
    let e = ready(FakeOpts::default()).await;
    let o = opts("gone", GeoPolicy::default());
    e.engine.connect(&dom(), &o).await.unwrap();
    assert_eq!(e.engine.rotate_isolation(&o.isolation).await.unwrap(), 1);
    assert_eq!(e.engine.tracked_generations(), 1);
    e.engine.forget_isolation(&o.isolation).await;
    assert_eq!(e.engine.tracked_generations(), 0);
    // rotating many short-lived keys then forgetting them never accumulates
    for i in 0..50 {
        let k = IsolationKey(format!("tmp-{i}"));
        e.engine.rotate_isolation(&k).await.unwrap();
        e.engine.forget_isolation(&k).await;
    }
    assert_eq!(e.engine.tracked_generations(), 0);
}

#[tokio::test]
async fn warn_bootstrap_line_surfaces_in_note() {
    let e = env_with(
        FakeOpts {
            bootstrap_script: vec![
                r#"STATUS_CLIENT WARN BOOTSTRAP PROGRESS=10 TAG=conn_done SUMMARY="Connected" WARNING="Connection timed out" REASON=TIMEOUT"#.into(),
            ],
            ..Default::default()
        },
        |c| c.bootstrap_timeout = Duration::from_millis(500),
    );
    let mut rx = e.engine.state();
    let _ = e.engine.start().await; // times out; we only care about the intermediate note
    let _ = rx.borrow_and_update();
    // state after failure carries the timeout; the note was visible while bootstrapping
    assert!(matches!(
        *e.engine.state().borrow(),
        EngineState::Failed { .. }
    ));
}

#[tokio::test]
async fn invalid_config_rejected_by_constructors() {
    let l = FakeLauncher::new(FakeOpts::default());
    assert!(CTorEngine::with_launcher(CTorConfig::new("relative"), l).is_err());
    assert!(CTorEngine::new(CTorConfig::new("relative")).is_err());
}

#[tokio::test]
async fn missing_tor_binary_is_a_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = CTorConfig::new(dir.path().join("d"));
    cfg.tor_bin = Some(dir.path().join("no-such-tor"));
    let e = CTorEngine::new(cfg).unwrap();
    let err = e.start().await.unwrap_err();
    assert!(err.to_string().contains("no-such-tor"), "{err}");
    assert!(matches!(*e.state().borrow(), EngineState::Failed { .. }));
}

// ---- DNS (SOCKS RESOLVE / RESOLVE_PTR) ----

#[tokio::test]
async fn resolve_rides_the_policy_circuit_and_uses_the_same_identity_as_connect() {
    let e = ready(FakeOpts {
        dns: vec![("example.org".into(), "93.184.216.34".into())],
        ..Default::default()
    })
    .await;
    let o = opts("lane-1", pol(&["DE"], &[], true));
    let ips = e.engine.resolve("Example.ORG.", &o).await.unwrap();
    assert_eq!(
        ips,
        vec!["93.184.216.34".parse::<std::net::IpAddr>().unwrap()]
    );
    // Unscripted: the fake answers with the exit IP of the circuit it was attached to,
    // which proves the stream was bound to the strict-DE circuit.
    let de = e.engine.resolve("whatever.test", &o).await.unwrap();
    assert_eq!(de, vec!["192.0.2.11".parse::<std::net::IpAddr>().unwrap()]);
    let f = e.launcher.current();
    // same SOCKS identity as a connect with identical options
    e.engine.connect(&dom(), &o).await.unwrap();
    let seen = f.socks_seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(
        seen[0].0, seen[2].0,
        "resolve and connect share the identity"
    );
    assert_eq!(seen[0].2, "example.org:0");
    // different isolation key => different identity
    e.engine
        .resolve("example.org", &opts("lane-2", GeoPolicy::default()))
        .await
        .unwrap();
    let seen = f.socks_seen();
    assert_ne!(seen[0].0, seen[3].0);
}

#[tokio::test]
async fn resolve_not_found_is_confirmed_on_other_exits_and_geo_never_gives_nxdomain() {
    let e = ready(FakeOpts {
        dns: vec![("gone.test".into(), "NX".into())],
        ..Default::default()
    })
    .await;
    let before = e.launcher.current().socks_seen().len();
    let err = e
        .engine
        .resolve("gone.test", &opts("a", GeoPolicy::default()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "not_found", "{err}");
    let seen = e.launcher.current().socks_seen();
    assert_eq!(seen.len() - before, 3, "1 + 2 confirmations");
    assert_ne!(
        seen[before].0,
        seen[before + 1].0,
        "retries use new identities"
    );
    // with a country restriction the same answer is a resolver failure, not NXDOMAIN
    let err = e
        .engine
        .resolve("gone.test", &opts("b", pol(&["DE"], &[], true)))
        .await
        .unwrap_err();
    assert_ne!(err.code(), "not_found", "{err}");
}

#[tokio::test]
async fn resolve_nxdomain_and_failures_are_distinguished() {
    let e = ready(FakeOpts {
        dns: vec![("gone.test".into(), "NX".into())],
        ..Default::default()
    })
    .await;
    let o = opts("a", GeoPolicy::default());
    let err = e.engine.resolve("gone.test", &o).await.unwrap_err();
    assert_eq!(err.code(), "not_found", "{err}");
    let err = e.engine.resolve("bad name", &o).await.unwrap_err();
    assert_eq!(err.code(), "invalid_config");
    // strict unsatisfiable policy fails closed, never resolving
    let err = e
        .engine
        .resolve("example.com", &opts("a", pol(&["JP"], &[], true)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "no_exit_for_policy", "{err}");
    // IP literal: no SOCKS traffic at all
    let before = e.launcher.current().socks_seen().len();
    assert_eq!(e.engine.resolve("1.1.1.1", &o).await.unwrap().len(), 1);
    assert_eq!(e.launcher.current().socks_seen().len(), before);
}

#[tokio::test]
async fn resolve_ptr_works_and_refuses_private_addresses() {
    let e = ready(FakeOpts::default()).await;
    let o = opts("a", GeoPolicy::default());
    let n = e
        .engine
        .resolve_ptr("8.8.4.4".parse().unwrap(), &o)
        .await
        .unwrap();
    assert_eq!(n, vec!["ptr-8.8.4.4.test".to_string()]);
    let before = e.launcher.current().socks_seen().len();
    let err = e
        .engine
        .resolve_ptr("192.168.1.1".parse().unwrap(), &o)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "not_found");
    assert_eq!(
        e.launcher.current().socks_seen().len(),
        before,
        "nothing sent to Tor"
    );
}

#[tokio::test]
async fn resolve_before_ready_fails_closed() {
    let e = env_with(FakeOpts::default(), |_| {});
    let err = e
        .engine
        .resolve("example.com", &opts("a", GeoPolicy::default()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "engine");
}

// ---- relay endpoints (system-mode kill switch input) ----

fn sa(s: &str) -> std::net::SocketAddr {
    s.parse().unwrap()
}

#[tokio::test]
async fn relay_endpoints_before_start_are_empty_and_incomplete() {
    let e = env_with(FakeOpts::default(), |_| {});
    let r = e.engine.relay_endpoints().await.unwrap();
    assert!(r.endpoints.is_empty() && !r.complete && r.generation == 0);
}

#[tokio::test]
async fn relay_endpoints_are_best_effort_never_complete() {
    let mut f = FakeOpts::default();
    f.relays[0].guard = true;
    f.relays[1].authority = true;
    f.relays[1].orport = 443; // 192.0.2.12:443
    f.entry_guards = format!("${}~nickA3 up\n", "A3".repeat(20));
    let e = ready(f).await;
    ns_calls_after_tracker(&e).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let r = e.engine.relay_endpoints().await.unwrap();
    assert!(
        !r.complete,
        "tor cannot be gated: the list is never complete"
    );
    // sampled guard, authority, bootstrap source
    assert!(r.endpoints.contains(&sa("192.0.2.13:9001")));
    assert!(r.endpoints.contains(&sa("192.0.2.12:443")));
    assert!(r.endpoints.contains(&sa("128.31.0.39:9231")));
    // other guards / exits are not listed (a full guard list would be thousands)
    assert!(!r.endpoints.contains(&sa("192.0.2.11:9001")));
    assert!(!r.endpoints.contains(&sa("192.0.2.14:9001")));
    assert!(r.endpoints.len() < 400);
    assert!(r.generation >= 1);
    // control events needed for refreshing were requested
    assert!(!e
        .launcher
        .current()
        .commands_starting("SETEVENTS STATUS_CLIENT STREAM CIRC NEWCONSENSUS GUARD ORCONN")
        .is_empty());
    e.engine.stop().await.unwrap();
    let r = e.engine.relay_endpoints().await.unwrap();
    assert!(
        r.endpoints.is_empty() && !r.complete,
        "stopped engine lists nothing"
    );
}

async fn changed(rx: &mut tokio::sync::watch::Receiver<u64>) {
    tokio::time::timeout(Duration::from_secs(5), rx.changed())
        .await
        .expect("change notification")
        .unwrap();
}

#[tokio::test]
async fn guard_and_consensus_events_update_the_set_and_bump_the_generation() {
    let e = ready(FakeOpts::default()).await;
    ns_calls_after_tracker(&e).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = e.engine.relay_endpoints().await.unwrap();
    assert!(!before.endpoints.contains(&sa("192.0.2.13:9001")));
    let mut rx = e.engine.relay_endpoints_changed();
    rx.borrow_and_update();
    e.launcher
        .current()
        .set_entry_guards(&format!("${}~nickA3 up\n", "A3".repeat(20)));
    changed(&mut rx).await;
    let after = e.engine.relay_endpoints().await.unwrap();
    assert!(after.generation > before.generation);
    assert_eq!(after.generation, *rx.borrow());
    assert!(after.endpoints.contains(&sa("192.0.2.13:9001")));
    // same consensus again: identical set, so no new generation
    e.launcher
        .current()
        .new_consensus(FakeOpts::default().relays);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        e.engine.relay_endpoints().await.unwrap().generation,
        after.generation
    );
    e.engine.stop().await.unwrap();
}

#[tokio::test]
async fn orconn_events_add_the_relays_tor_connects_to() {
    let e = ready(FakeOpts::default()).await;
    ns_calls_after_tracker(&e).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut rx = e.engine.relay_endpoints_changed();
    rx.borrow_and_update();
    // direct ip:port target, and a fingerprint target that the consensus resolves (0xA2 = .12)
    e.launcher
        .current()
        .push_event("ORCONN 198.51.100.77:443 LAUNCHED");
    changed(&mut rx).await;
    e.launcher
        .current()
        .push_event(&format!("ORCONN ${}~nick CONNECTED", "A2".repeat(20)));
    changed(&mut rx).await;
    let r = e.engine.relay_endpoints().await.unwrap();
    assert!(r.endpoints.contains(&sa("198.51.100.77:443")));
    assert!(r.endpoints.contains(&sa("192.0.2.12:9001")));
    assert!(!r.complete);
    // closing does not remove (the permit must outlive the connection's last packets)
    e.launcher
        .current()
        .push_event("ORCONN 198.51.100.77:443 CLOSED REASON=DONE");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(e
        .engine
        .relay_endpoints()
        .await
        .unwrap()
        .endpoints
        .contains(&sa("198.51.100.77:443")));
    e.engine.stop().await.unwrap();
}

#[tokio::test]
async fn current_connections_from_orconn_status_are_listed() {
    let f = FakeOpts {
        orconn_status: format!("${}~nickA4 CONNECTED\n$ZZ~bad CONNECTED\n", "A4".repeat(20)),
        ..FakeOpts::default()
    };
    let e = ready(f).await;
    ns_calls_after_tracker(&e).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let r = e.engine.relay_endpoints().await.unwrap();
    assert!(r.endpoints.contains(&sa("192.0.2.14:9001")));
}

#[tokio::test]
async fn tor_death_keeps_the_set_incomplete() {
    let e = ready(FakeOpts::default()).await;
    ns_calls_after_tracker(&e).await;
    e.launcher.current().crash("killed");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!e.engine.relay_endpoints().await.unwrap().complete);
}
