mod common;
use cirquora_core::*;
use cirquora_daemon::Manager;
use cirquora_engine::TorEngine;
use cirquora_ipc::ProfileFormat;
use common::*;
use std::time::Duration;

fn serving(s: HealthState) -> bool {
    s.is_serving()
}

#[tokio::test]
async fn full_lifecycle() {
    let e = env().await;
    let v = create(&e.mgr, "alpha").await;
    let id = v.config.id.clone();
    assert_eq!(v.status.state, HealthState::Stopped);

    let v = e.mgr.start_proxy(&id).await.unwrap();
    assert!(v.status.state.is_serving(), "{:?}", v.status.state);
    // Active probe makes it Healthy and reports a measured exit (observation).
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 5).await;
    let v = e.mgr.get_proxy(&id).unwrap();
    assert!(v.status.exit.is_some());
    assert!(v.status.latency_ms.is_some());
    assert!(v.status.last_check.is_some());

    // Real traffic through the proxy: SOCKS5 -> engine (mock echo).
    let addr = format!("127.0.0.1:{}", v.config.listen_port)
        .parse()
        .unwrap();
    let mut s = socks_connect(addr, "example.invalid", 80, None)
        .await
        .unwrap();
    assert!(echo_roundtrip(&mut s).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let v = e.mgr.get_proxy(&id).unwrap();
    assert!(
        v.status.bytes_out >= 5 && v.status.bytes_in >= 5,
        "{:?}",
        v.status
    );
    assert_eq!(v.status.active_connections, 1);
    drop(s);

    let v = e.mgr.stop_proxy(&id, false).await.unwrap();
    assert_eq!(v.status.state, HealthState::Stopped);
    assert!(port_is_free(v.config.listen_port).await, "port released");

    // restart
    let v = e.mgr.restart_proxy(&id).await.unwrap();
    assert!(v.status.state.is_serving());
    e.mgr.delete_proxy(&id).await.unwrap();
    assert!(e.mgr.get_proxy(&id).is_err());
    assert!(port_is_free(v.config.listen_port).await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn start_is_idempotent_and_overview_counts() {
    let e = env().await;
    let a = create(&e.mgr, "a").await.config.id;
    create(&e.mgr, "b").await;
    e.mgr.start_proxy(&a).await.unwrap();
    e.mgr.start_proxy(&a).await.unwrap();
    let o = e.mgr.overview();
    assert_eq!(o.endpoints, 2);
    assert_eq!(o.serving, 1);
    assert_eq!(o.by_state["stopped"], 1);
    assert_eq!(o.engine.state, EngineState::Ready);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn restart_restores_configuration_and_recovers_auto_start() {
    let e = env().await;
    let mut g = GroupConfig {
        id: GroupId::new(),
        name: "grp".into(),
        defaults: Overridable::default(),
    };
    g.defaults.geo = Some(GeoPolicy {
        allow: vec![CountryCode::new("DE").unwrap()],
        exclude: vec![],
        strict: false,
    });
    e.mgr.upsert_group(g.clone()).await.unwrap();
    let mut p1 = new_proxy(&e.mgr, "one").await;
    p1.group = Some(g.id.clone());
    p1.auto_start = true;
    let p1 = e.mgr.create_proxy(p1).await.unwrap().config;
    let p2 = create(&e.mgr, "two").await.config;
    let mut s = e.mgr.settings();
    s.language = "ru".into();
    e.mgr.set_settings(s).await.unwrap();
    e.mgr.start_proxy(&p2.id).await.unwrap();

    let e = reopen(e).await;
    let list = e.mgr.list_proxies().await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(e.mgr.settings().language, "ru");
    assert_eq!(e.mgr.list_groups().await.unwrap().len(), 1);
    // Nothing runs after a restart except auto-start endpoints.
    assert!(list.iter().all(|v| v.status.state == HealthState::Stopped));
    let v1 = e.mgr.get_proxy(&p1.id).unwrap();
    assert_eq!(
        v1.effective.geo.allow[0].as_str(),
        "DE",
        "group inheritance"
    );
    let out = e.mgr.recover().await;
    assert_eq!(out.attempted, 1);
    assert_eq!(out.started, 1, "{out:?}");
    assert!(e.mgr.get_proxy(&p1.id).unwrap().status.state.is_serving());
    assert_eq!(
        e.mgr.get_proxy(&p2.id).unwrap().status.state,
        HealthState::Stopped
    );
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn hundred_twenty_endpoints_start_and_stop() {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mgr = cirquora_daemon::Manager::open(test_config(
        &dir.path().join("cirquora.db"),
        engine.clone(),
    ))
    .await
    .unwrap();
    let mut ids = vec![];
    let mut ports = vec![];
    for i in 0..120 {
        let v = create(&mgr, &format!("ep{i}")).await;
        ids.push(v.config.id.clone());
        ports.push(v.config.listen_port);
    }
    let t = std::time::Instant::now();
    let res = mgr.start_many(&ids).await;
    assert_eq!(res.len(), 120);
    assert!(
        res.iter().all(|(_, r)| r.is_ok()),
        "{:?}",
        res.iter().filter(|(_, r)| r.is_err()).collect::<Vec<_>>()
    );
    eprintln!("120 starts in {:?}", t.elapsed());
    let o = mgr.overview();
    assert_eq!(o.serving, 120);
    // Spot-check real traffic on a few.
    for p in [ports[0], ports[60], ports[119]] {
        let mut s = socks_connect(
            format!("127.0.0.1:{p}").parse().unwrap(),
            "x.invalid",
            1,
            None,
        )
        .await
        .unwrap();
        assert!(echo_roundtrip(&mut s).await);
    }
    let res = mgr.stop_many(&ids).await;
    assert!(res.iter().all(|(_, r)| r.is_ok()));
    assert_eq!(mgr.overview().serving, 0);
    for p in ports {
        assert!(port_is_free(p).await);
    }
    mgr.shutdown().await;
}

#[tokio::test]
async fn port_conflicts() {
    let e = env().await;
    let a = create(&e.mgr, "a").await.config;
    // duplicate port in config
    let mut dup = ProxyConfig::new("dup", a.listen_port, Protocol::Socks5);
    dup.listen_ip = a.listen_ip;
    assert_eq!(err_code(e.mgr.create_proxy(dup).await), "port_in_use");
    // another process holds the port
    let b = new_proxy(&e.mgr, "b").await;
    let hold = tokio::net::TcpListener::bind(("127.0.0.1", b.listen_port))
        .await
        .unwrap();
    let b = e.mgr.create_proxy(b).await.unwrap().config;
    assert_eq!(err_code(e.mgr.start_proxy(&b.id).await), "port_in_use");
    assert_eq!(
        e.mgr.get_proxy(&b.id).unwrap().status.state,
        HealthState::Stopped
    );
    drop(hold);
    e.mgr.start_proxy(&b.id).await.unwrap();
    // suggest_port never returns a configured or busy port
    let p = e.mgr.suggest_port(Some(a.listen_port)).await.unwrap();
    assert_ne!(p, a.listen_port);
    assert_ne!(p, b.listen_port);
    assert!(port_is_free(p).await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn engine_start_failure_then_success() {
    let e = env().await;
    let id = create(&e.mgr, "a").await.config.id;
    e.engine.set_fail_start(true);
    assert_eq!(err_code(e.mgr.start_proxy(&id).await), "engine");
    assert_eq!(
        e.mgr.get_proxy(&id).unwrap().status.state,
        HealthState::Stopped
    );
    assert!(matches!(
        e.mgr.engine_status().state,
        EngineState::Failed { .. }
    ));
    e.engine.set_fail_start(false);
    e.mgr.start_proxy(&id).await.unwrap();
    assert_eq!(e.mgr.engine_status().state, EngineState::Ready);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn engine_dies_mid_run_endpoints_degrade_and_recover() {
    let e = env().await;
    let mut p = new_proxy(&e.mgr, "a").await;
    p.overrides.recovery = Some(fast_recovery(10));
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 5).await;

    // Kill the engine behind the manager's back.
    e.engine.stop().await.unwrap();
    let seen = observe_until(&e.mgr, &id, |s| s == HealthState::Recovering, 10).await;
    assert!(
        seen.contains(&HealthState::Degraded) || seen.contains(&HealthState::Recovering),
        "{seen:?}"
    );
    // Recovery restarts the engine and re-binds the endpoint.
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 10).await;
    assert_eq!(e.mgr.engine_status().state, EngineState::Ready);
    let port = e.mgr.get_proxy(&id).unwrap().config.listen_port;
    let mut s = socks_connect(
        format!("127.0.0.1:{port}").parse().unwrap(),
        "x.invalid",
        1,
        None,
    )
    .await
    .unwrap();
    assert!(echo_roundtrip(&mut s).await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn unrecoverable_engine_ends_failed_and_manual_restart_works() {
    let e = env().await;
    let mut p = new_proxy(&e.mgr, "a").await;
    p.overrides.recovery = Some(fast_recovery(2));
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 5).await;
    e.engine.set_fail_start(true);
    e.engine.stop().await.unwrap();
    let seen = observe_until(&e.mgr, &id, |s| s == HealthState::Failed, 15).await;
    assert!(seen.contains(&HealthState::Recovering), "{seen:?}");
    // Fail-closed while failed: nothing listens.
    let port = e.mgr.get_proxy(&id).unwrap().config.listen_port;
    assert!(port_is_free(port).await);
    e.engine.set_fail_start(false);
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 5).await;
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn strict_geo_unavailable_fails_closed() {
    let e = env().await;
    let mut p = new_proxy(&e.mgr, "jp").await;
    p.overrides.geo = Some(GeoPolicy {
        allow: vec![CountryCode::new("JP").unwrap()],
        exclude: vec![],
        strict: true,
    });
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    assert_eq!(err_code(e.mgr.start_proxy(&id).await), "no_exit_for_policy");
    assert_eq!(
        e.mgr.get_proxy(&id).unwrap().status.state,
        HealthState::Stopped
    );

    // A satisfiable strict policy works and exit country honours it.
    let mut p = new_proxy(&e.mgr, "de").await;
    p.overrides.geo = Some(GeoPolicy {
        allow: vec![CountryCode::new("DE").unwrap()],
        exclude: vec![],
        strict: true,
    });
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 5).await;
    let v = e.mgr.get_proxy(&id).unwrap();
    assert_eq!(v.status.exit.unwrap().country.unwrap().as_str(), "DE");
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn sec_connect_failure_never_goes_direct() {
    let e = env().await;
    let v = create(&e.mgr, "a").await;
    let id = v.config.id.clone();
    e.mgr.start_proxy(&id).await.unwrap();
    let addr = format!("127.0.0.1:{}", v.config.listen_port)
        .parse()
        .unwrap();
    let before = e.engine.connects.load(std::sync::atomic::Ordering::SeqCst);
    e.engine.set_fail_connect(true);
    // A target that WOULD be reachable directly (our own listener) must still be refused.
    let direct = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dport = direct.local_addr().unwrap().port();
    let r = socks_connect(addr, "127.0.0.1", dport, None).await;
    assert!(r.is_err(), "must fail closed");
    let accepted = tokio::time::timeout(Duration::from_millis(300), direct.accept()).await;
    assert!(accepted.is_err(), "no direct connection may be attempted");
    assert_eq!(
        e.engine.connects.load(std::sync::atomic::Ordering::SeqCst),
        before
    );
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn limits_endpoints_and_connections() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cirquora.db");
    {
        let st = cirquora_storage::Storage::open(&db).await.unwrap();
        let mut s = st.settings().await.unwrap();
        s.limits.max_endpoints = 2;
        s.limits.max_connections_per_endpoint = 2;
        st.set_settings(&s).await.unwrap();
        st.close().await;
    }
    let engine = mock();
    let mgr = cirquora_daemon::Manager::open(test_config(&db, engine))
        .await
        .unwrap();
    let a = create(&mgr, "a").await;
    create(&mgr, "b").await;
    let c = new_proxy(&mgr, "c").await;
    assert_eq!(err_code(mgr.create_proxy(c).await), "limit_exceeded");
    mgr.start_proxy(&a.config.id).await.unwrap();
    let addr: std::net::SocketAddr = format!("127.0.0.1:{}", a.config.listen_port)
        .parse()
        .unwrap();
    let mut s1 = socks_connect(addr, "x.invalid", 1, None).await.unwrap();
    let mut s2 = socks_connect(addr, "x.invalid", 1, None).await.unwrap();
    assert!(echo_roundtrip(&mut s1).await && echo_roundtrip(&mut s2).await);
    // Third concurrent connection exceeds max_connections_per_endpoint.
    let s3 = socks_connect(addr, "x.invalid", 1, None).await;
    assert!(s3.is_err(), "over-limit connection must be refused");
    // Import beyond the limit is refused atomically.
    let mut prof = Profile::empty();
    for i in 0..3 {
        prof.proxies.push(ProxyConfig::new(
            format!("i{i}"),
            20_000 + i,
            Protocol::Socks5,
        ));
    }
    let text = serde_json::to_string(&prof).unwrap();
    assert_eq!(
        err_code(mgr.import_profile(&text, None, false, false).await),
        "limit_exceeded"
    );
    assert_eq!(mgr.list_proxies().await.unwrap().len(), 2);
    mgr.shutdown().await;
}

#[tokio::test]
async fn concurrent_control_operations_are_consistent() {
    let e = env().await;
    let v = create(&e.mgr, "a").await;
    let id = v.config.id.clone();
    let mut hs = vec![];
    for i in 0..24 {
        let m = e.mgr.clone();
        let id = id.clone();
        hs.push(tokio::spawn(async move {
            match i % 4 {
                0 => m.start_proxy(&id).await.map(|_| ()),
                1 => m.stop_proxy(&id, false).await.map(|_| ()),
                2 => m.restart_proxy(&id).await.map(|_| ()),
                _ => {
                    let _ = m.overview();
                    m.list_proxies().await.map(|_| ())
                }
            }
        }));
    }
    for h in hs {
        // Individual ops may legitimately fail (e.g. start interrupted); none may panic/hang.
        let _ = tokio::time::timeout(Duration::from_secs(30), h)
            .await
            .expect("no hang")
            .expect("no panic");
    }
    e.mgr.stop_proxy(&id, false).await.unwrap();
    assert_eq!(
        e.mgr.get_proxy(&id).unwrap().status.state,
        HealthState::Stopped
    );
    assert!(port_is_free(v.config.listen_port).await);
    e.mgr.start_proxy(&id).await.unwrap();
    assert!(serving(e.mgr.get_proxy(&id).unwrap().status.state));
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn graceful_shutdown_releases_all_ports() {
    let e = env().await;
    let mut ports = vec![];
    let mut ids = vec![];
    for i in 0..20 {
        let v = create(&e.mgr, &format!("e{i}")).await;
        ports.push(v.config.listen_port);
        ids.push(v.config.id);
    }
    e.mgr.start_many(&ids).await;
    // an open, idle connection must not block shutdown
    let _s = socks_connect(
        format!("127.0.0.1:{}", ports[0]).parse().unwrap(),
        "x.invalid",
        1,
        None,
    )
    .await
    .unwrap();
    let t = std::time::Instant::now();
    e.mgr.shutdown().await;
    assert!(t.elapsed() < Duration::from_secs(10));
    for p in ports {
        assert!(port_is_free(p).await, "port {p} leaked");
    }
    assert_eq!(e.engine.state().borrow().clone(), EngineState::Stopped);
    assert_eq!(
        err_code(
            e.mgr
                .create_proxy(ProxyConfig::new("x", 40_000, Protocol::Socks5))
                .await
        ),
        "cancelled"
    );
    // idempotent
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn corrupt_database_recovers_with_report() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cirquora.db");
    std::fs::write(
        &db,
        b"this is definitely not a sqlite database, just garbage bytes",
    )
    .unwrap();
    let mgr = cirquora_daemon::Manager::open(test_config(&db, mock()))
        .await
        .unwrap();
    assert!(mgr
        .storage()
        .recovery_report()
        .corrupt_db_moved_to
        .is_some());
    let log = mgr.activity_query(&Default::default());
    assert!(
        log.iter()
            .any(|e| e.level == LogLevel::Error && e.message.contains("corrupt")),
        "{log:?}"
    );
    // Fully functional afterwards.
    let v = create(&mgr, "a").await;
    mgr.start_proxy(&v.config.id).await.unwrap();
    mgr.shutdown().await;
}

#[tokio::test]
async fn group_inheritance_and_live_geo_update() {
    let e = env().await;
    let g = GroupConfig {
        id: GroupId::new(),
        name: "g".into(),
        defaults: Overridable::default(),
    };
    e.mgr.upsert_group(g.clone()).await.unwrap();
    let mut p = new_proxy(&e.mgr, "a").await;
    p.group = Some(g.id.clone());
    let id = e.mgr.create_proxy(p).await.unwrap().config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    wait_state(&e.mgr, &id, |s| s == HealthState::Healthy, 5).await;
    assert!(e
        .mgr
        .get_proxy(&id)
        .unwrap()
        .effective
        .geo
        .is_unrestricted());

    let mut g2 = g.clone();
    g2.defaults.geo = Some(GeoPolicy {
        allow: vec![CountryCode::new("NL").unwrap()],
        exclude: vec![],
        strict: false,
    });
    e.mgr.upsert_group(g2).await.unwrap();
    assert_eq!(
        e.mgr.get_proxy(&id).unwrap().effective.geo.allow[0].as_str(),
        "NL"
    );
    // next probe observes an NL exit without restarting the endpoint
    let t = std::time::Instant::now();
    loop {
        let v = e.mgr.get_proxy(&id).unwrap();
        if v.status.exit.and_then(|x| x.country).map(|c| c.to_string()) == Some("NL".into()) {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "geo change not applied live"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // deleting the group ungroups members
    assert_eq!(e.mgr.delete_group(&g.id).await.unwrap(), 1);
    assert!(e.mgr.get_proxy(&id).unwrap().config.group.is_none());
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn update_proxy_port_change_restarts_endpoint() {
    let e = env().await;
    let v = create(&e.mgr, "a").await;
    let id = v.config.id.clone();
    e.mgr.start_proxy(&id).await.unwrap();
    let mut cfg = v.config.clone();
    cfg.listen_port = fresh_port().await;
    let nv = e.mgr.update_proxy(cfg.clone()).await.unwrap();
    assert!(nv.status.state.is_serving());
    assert!(
        port_is_free(v.config.listen_port).await,
        "old port released"
    );
    assert!(!port_is_free(cfg.listen_port).await, "new port bound");
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn profile_export_import_roundtrip_and_no_secrets() {
    let e = env().await;
    let mut p = new_proxy(&e.mgr, "a").await;
    p.auth = Some(ListenAuth {
        username: "u".into(),
        secret_ref: "sec_ref_1".into(),
    });
    e.mgr.create_proxy(p).await.unwrap();
    for fmt in [ProfileFormat::Json, ProfileFormat::Toml] {
        let x = e.mgr.export_profile(fmt).await.unwrap();
        assert!(x.text.contains("sec_ref_1"));
        let dry = e
            .mgr
            .import_profile(&x.text, Some(fmt), true, true)
            .await
            .unwrap();
        assert!(!dry.applied);
        let r = e
            .mgr
            .import_profile(&x.text, None, false, true)
            .await
            .unwrap();
        assert!(r.applied, "{r:?}");
    }
    assert_eq!(e.mgr.list_proxies().await.unwrap().len(), 1);
    // Invalid input is rejected without touching data.
    assert_eq!(
        err_code(e.mgr.import_profile("{ not json", None, false, true).await),
        "invalid_config"
    );
    assert_eq!(e.mgr.list_proxies().await.unwrap().len(), 1);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn sec_secrets_never_leave_the_resolver() {
    std::env::set_var("CIRQUORA_SECRET_SEC_TEST_REF", "hunter2-super-secret");
    let e = env().await;
    let mut p = new_proxy(&e.mgr, "a").await;
    p.auth = Some(ListenAuth {
        username: "bob".into(),
        secret_ref: "sec_test_ref".into(),
    });
    let v = e.mgr.create_proxy(p).await.unwrap();
    e.mgr.start_proxy(&v.config.id).await.unwrap();
    let addr = format!("127.0.0.1:{}", v.config.listen_port)
        .parse()
        .unwrap();
    assert!(socks_connect(addr, "x.invalid", 1, Some(("bob", "wrong")))
        .await
        .is_err());
    let mut s = socks_connect(addr, "x.invalid", 1, Some(("bob", "hunter2-super-secret")))
        .await
        .unwrap();
    assert!(echo_roundtrip(&mut s).await);
    let blob = format!(
        "{}\n{}\n{}\n{:?}",
        e.mgr
            .export_profile(ProfileFormat::Json)
            .await
            .unwrap()
            .text,
        e.mgr.export_diagnostics().await.unwrap(),
        serde_json::to_string(&e.mgr.list_proxies().await.unwrap()).unwrap(),
        e.mgr.activity_query(&Default::default()),
    );
    assert!(!blob.contains("hunter2-super-secret"));
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn sec_missing_secret_fails_start_without_listening() {
    let e = env().await;
    let mut p = new_proxy(&e.mgr, "a").await;
    p.auth = Some(ListenAuth {
        username: "bob".into(),
        secret_ref: "definitely_not_set_anywhere".into(),
    });
    let v = e.mgr.create_proxy(p).await.unwrap();
    assert_eq!(
        err_code(e.mgr.start_proxy(&v.config.id).await),
        "invalid_config"
    );
    assert!(port_is_free(v.config.listen_port).await);
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn sec_validation_through_manager() {
    let e = env().await;
    // external bind without opt-in/auth, privileged port, bad names
    let mut p = ProxyConfig::new("x", 20_001, Protocol::Socks5);
    p.listen_ip = "0.0.0.0".parse().unwrap();
    assert_eq!(err_code(e.mgr.create_proxy(p).await), "invalid_config");
    assert_eq!(
        err_code(
            e.mgr
                .create_proxy(ProxyConfig::new("x", 80, Protocol::Socks5))
                .await
        ),
        "invalid_config"
    );
    assert_eq!(
        err_code(
            e.mgr
                .create_proxy(ProxyConfig::new("bad\nname", 20_002, Protocol::Socks5))
                .await
        ),
        "invalid_config"
    );
    let mut s = e.mgr.settings();
    s.telemetry = true;
    assert_eq!(err_code(e.mgr.set_settings(s).await), "invalid_config");
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn sec_activity_is_redacted() {
    let e = env().await;
    // A group name containing a credential-looking string ends up in the activity log.
    let g = GroupConfig {
        id: GroupId::new(),
        name: "password=hunter2".into(),
        defaults: Overridable::default(),
    };
    e.mgr.upsert_group(g).await.unwrap();
    let log = format!("{:?}", e.mgr.activity_query(&Default::default()));
    assert!(!log.contains("hunter2"), "{log}");
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn activity_persisted_across_restart() {
    let e = env().await;
    create(&e.mgr, "marker-endpoint").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = reopen(e).await;
    let log = e.mgr.activity_query(&Default::default());
    assert!(
        log.iter().any(|x| x.message.contains("marker-endpoint")),
        "{log:?}"
    );
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn engine_stop_stops_endpoints_and_start_proxy_restarts_engine() {
    let e = env().await;
    let id = create(&e.mgr, "a").await.config.id;
    e.mgr.start_proxy(&id).await.unwrap();
    e.mgr.engine_stop().await.unwrap();
    assert_eq!(
        e.mgr.get_proxy(&id).unwrap().status.state,
        HealthState::Stopped
    );
    assert_eq!(e.mgr.engine_status().state, EngineState::Stopped);
    // user start brings the engine back
    e.mgr.start_proxy(&id).await.unwrap();
    assert_eq!(e.mgr.engine_status().state, EngineState::Ready);
    e.mgr.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn fd_count_is_stable_over_start_stop_cycles() {
    let e = env().await;
    let mut ids = vec![];
    for i in 0..10 {
        ids.push(create(&e.mgr, &format!("l{i}")).await.config.id);
    }
    // warm-up cycle (sqlite pool, tokio internals)
    e.mgr.start_many(&ids).await;
    e.mgr.stop_many(&ids).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let Some(base) = fd_count() else { return };
    for _ in 0..8 {
        let r = e.mgr.start_many(&ids).await;
        assert!(r.iter().all(|(_, r)| r.is_ok()));
        // connections too
        let v = e.mgr.get_proxy(&ids[0]).unwrap();
        let mut s = socks_connect(
            format!("127.0.0.1:{}", v.config.listen_port)
                .parse()
                .unwrap(),
            "x.invalid",
            1,
            None,
        )
        .await
        .unwrap();
        assert!(echo_roundtrip(&mut s).await);
        drop(s);
        e.mgr.stop_many(&ids).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = fd_count().unwrap();
    assert!(after <= base + 4, "fd leak: before {base}, after {after}");
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn countries_come_from_the_engine_only() {
    let e = env().await;
    let c = e.mgr.list_countries().await.unwrap();
    assert!(c
        .iter()
        .any(|x| x.code == "DE" && x.name.as_deref() == Some("Germany")));
    e.mgr.shutdown().await;
}

/// The Tor client dies underneath the daemon (`Failed`, e.g. the C Tor child was killed). The
/// manager must call `start()` again by itself, with backoff, even when the per-endpoint health
/// supervisors are slow (here: 10 s intervals, so they cannot be what restores the engine).
#[tokio::test]
async fn engine_failed_state_triggers_restart_with_backoff() {
    use cirquora_health::{IntervalConfig, SupervisorConfig};
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    cfg.supervisor = Some(SupervisorConfig {
        interval: IntervalConfig {
            fast: Duration::from_secs(10),
            normal: Duration::from_secs(10),
            max: Duration::from_secs(10),
            growth: 1.0,
            jitter_ratio: 0.0,
        },
        ..fast_supervisor()
    });
    cfg.engine_restart_backoff = (Duration::from_millis(40), Duration::from_millis(200));
    let mgr = Manager::open(cfg).await.unwrap();
    let id = mgr
        .create_proxy(new_proxy(&mgr, "a").await)
        .await
        .unwrap()
        .config
        .id;
    mgr.start_proxy(&id).await.unwrap();
    // (Probes run every 10 s here, so Healthy may not be reached: serving is enough.)
    wait_state(&mgr, &id, serving, 5).await;
    assert_eq!(mgr.engine_status().state, EngineState::Ready);

    // start() keeps failing for a while: the loop must keep retrying (and not spin).
    engine.set_fail_start(true);
    engine.crash("tor exited unexpectedly");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        matches!(mgr.engine_status().state, EngineState::Failed { .. }),
        "{:?}",
        mgr.engine_status().state
    );
    // The cause is fixed: the next retry brings the client back without any user action.
    engine.set_fail_start(false);
    let t = std::time::Instant::now();
    while mgr.engine_status().state != EngineState::Ready {
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "engine was not restarted: {:?}",
            mgr.engine_status().state
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    mgr.shutdown().await;
}

/// A user-initiated stop must never be "healed" by the restart loop.
#[tokio::test]
async fn engine_restart_loop_respects_user_stop() {
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let mut cfg = test_config(&dir.path().join("cirquora.db"), engine.clone());
    cfg.engine_restart_backoff = (Duration::from_millis(30), Duration::from_millis(100));
    let mgr = Manager::open(cfg).await.unwrap();
    let id = mgr
        .create_proxy(new_proxy(&mgr, "a").await)
        .await
        .unwrap()
        .config
        .id;
    mgr.start_proxy(&id).await.unwrap();
    wait_state(&mgr, &id, |s| s == HealthState::Healthy, 5).await;
    mgr.engine_stop().await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(mgr.engine_status().state, EngineState::Stopped);
    mgr.shutdown().await;
}
