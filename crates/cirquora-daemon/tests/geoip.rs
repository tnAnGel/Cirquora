//! Manager integration of the local GeoIP database (docs/design-notes.md) with the mock engine and a
//! loopback "GitHub" test server.

mod common;
use cirquora_core::{GeoipState, GeoipVia, HealthState};
use cirquora_daemon::Manager;
use cirquora_geo::{testkit, Edition};
use cirquora_ipc::Event;
use common::*;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const EPOCH: u64 = 1_796_000_000; // 2026-11-30

struct Github {
    addr: SocketAddr,
    requests: Arc<AtomicUsize>,
}

/// Serves GeoLite2-Country/ASN fixtures with ETags and honours `If-None-Match`.
async fn github() -> Github {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let r2 = requests.clone();
    let country = testkit::build(Edition::Country, EPOCH);
    let asn = testkit::build(Edition::Asn, EPOCH);
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = l.accept().await else {
                return;
            };
            let (r, country, asn) = (r2.clone(), country.clone(), asn.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    let k = c.read(&mut buf[n..]).await.unwrap_or(0);
                    if k == 0 {
                        return;
                    }
                    n += k;
                }
                r.fetch_add(1, SeqCst);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body = if req.contains("GeoLite2-Country.mmdb") {
                    country
                } else if req.contains("GeoLite2-ASN.mmdb") {
                    asn
                } else {
                    let _ = c
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    return;
                };
                let etag = format!("\"t{}\"", body.len());
                if req.contains(&format!("If-None-Match: {etag}")) {
                    let _ = c
                        .write_all(
                            format!("HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\n\r\n").as_bytes(),
                        )
                        .await;
                    return;
                }
                let h = format!(
                    "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                let _ = c.write_all(h.as_bytes()).await;
                let _ = c.write_all(&body).await;
            });
        }
    });
    Github { addr, requests }
}

fn geo_cfg(
    env_db: &std::path::Path,
    engine: Arc<cirquora_engine::MockEngine>,
    base: &str,
) -> cirquora_daemon::ManagerConfig {
    let mut c = test_config(env_db, engine);
    c.geoip.updates = true;
    c.geoip.service.updater.base_url = base.to_string();
    c.geoip.service.startup_delay = Duration::from_millis(20);
    c.geoip.service.interval = Duration::from_millis(300);
    c.geoip.service.not_ready_poll = Duration::from_millis(50);
    c
}

async fn wait_ready(mgr: &Manager) {
    for _ in 0..300 {
        if mgr.geoip_status().state == GeoipState::Ready {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("geoip never became ready: {:?}", mgr.geoip_status());
}

#[tokio::test]
async fn first_run_downloads_through_tor_enriches_exits_and_announces_once() {
    let gh = github().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    // "GitHub" is only reachable through the (mock) Tor client.
    engine.add_upstream("geo.test:80", gh.addr);
    let mgr = Manager::open(geo_cfg(
        &dir.path().join("cirquora.db"),
        engine.clone(),
        "http://geo.test",
    ))
    .await
    .unwrap();
    assert_eq!(mgr.geoip_status().state, GeoipState::Missing);
    let mut ev = mgr.events();

    wait_ready(&mgr).await;
    let st = mgr.geoip_status();
    assert_eq!(st.version.as_deref(), Some("2026-11-30"));
    assert_eq!(st.source.as_deref(), Some("tor"));
    assert_eq!(st.editions.len(), 2, "country + asn by default");
    assert!(
        engine.connects.load(SeqCst) >= 2,
        "the download went through the Tor client"
    );

    // the toast event and the activity entry
    let mut updated = 0;
    let mut saw_downloading = false;
    while let Ok(e) = tokio::time::timeout(Duration::from_millis(300), ev.recv()).await {
        match e {
            Ok(Event::GeoipUpdated { version, .. }) => {
                assert_eq!(version, "2026-11-30");
                updated += 1;
            }
            Ok(Event::GeoipStatus { status }) if status.state == GeoipState::Downloading => {
                saw_downloading = true
            }
            _ => {}
        }
    }
    assert_eq!(updated, 1, "announced exactly once");
    assert!(saw_downloading, "first-run state is visible");
    let q = cirquora_ipc::ActivityQueryParams {
        component: Some("geoip".into()),
        ..Default::default()
    };
    assert!(mgr
        .activity_query(&q)
        .iter()
        .any(|a| a.message.contains("GeoIP database updated automatically")));

    // exits are enriched from the local database (ASN of the mock's 198.18/15 exit range)
    let p = create(&mgr, "g1").await;
    mgr.start_proxy(&p.config.id).await.unwrap();
    wait_state(&mgr, &p.config.id, |s| s == HealthState::Healthy, 10).await;
    let exit = mgr
        .get_proxy(&p.config.id)
        .unwrap()
        .status
        .exit
        .expect("probed exit");
    assert_eq!(
        (exit.asn, exit.asn_org.as_deref()),
        (Some(64512), Some("TEST-NET-ASN"))
    );
    assert!(exit.country.is_some());
    assert!(
        exit.city.is_none(),
        "city database is not installed by default"
    );

    // later passes are conditional: no further download, no further announcement
    let before = gh.requests.load(SeqCst);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(
        gh.requests.load(SeqCst) > before,
        "the scheduled check runs"
    );
    while let Ok(e) = ev.try_recv() {
        assert!(
            !matches!(e, Event::GeoipUpdated { .. }),
            "an unchanged database is not announced again"
        );
    }
    mgr.shutdown().await;

    // restart: the database is loaded from disk before any network access
    let mgr2 = Manager::open(test_config(&dir.path().join("cirquora.db"), mock()))
        .await
        .unwrap();
    assert_eq!(mgr2.geoip_status().version.as_deref(), Some("2026-11-30"));
    assert_eq!(
        mgr2.geoip_db()
            .lookup("8.8.8.8".parse().unwrap())
            .country
            .unwrap()
            .code,
        "US"
    );
    mgr2.shutdown().await;
}

#[tokio::test]
async fn auto_update_off_stays_offline_until_check_now_and_direct_mode_is_explicit() {
    let gh = github().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = mock();
    let base = format!("http://127.0.0.1:{}", gh.addr.port());
    // Seed the settings BEFORE the manager opens: starting with auto-update off and the direct path must
    // not race with the first fetch (it did under slow/emulated CPUs when set_settings ran after open).
    let db = dir.path().join("cirquora.db");
    {
        let st = cirquora_storage::Storage::open(&db).await.unwrap();
        let mut s = st.settings().await.unwrap();
        s.geoip_auto_update = false;
        s.geoip_update_via = GeoipVia::Direct;
        st.set_settings(&s).await.unwrap();
        st.close().await;
    }
    let mgr = Manager::open(geo_cfg(&db, engine.clone(), &base))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        gh.requests.load(SeqCst),
        0,
        "auto-update off: nothing is fetched"
    );
    assert_eq!(mgr.geoip_status().state, GeoipState::Missing);

    mgr.geoip_check_now();
    wait_ready(&mgr).await;
    assert_eq!(mgr.geoip_status().source.as_deref(), Some("direct"));
    assert_eq!(
        engine.connects.load(SeqCst),
        0,
        "direct mode does not touch the Tor client"
    );
    mgr.shutdown().await;
}

#[tokio::test]
async fn ipc_commands_report_status_and_accept_check_now() {
    use cirquora_ipc::{Command, Handler};
    let e = env().await;
    let h = cirquora_daemon::IpcHandler::new(e.mgr.clone());
    let v = h.handle(Command::GeoipStatus).await.unwrap();
    let st: cirquora_core::GeoipStatus = serde_json::from_value(v).unwrap();
    assert_eq!(st.state, GeoipState::Missing);
    assert!(st.version.is_none() && st.editions.is_empty());
    // updates are disabled in this fixture: the request is accepted and answers immediately
    let v = h.handle(Command::GeoipCheckNow).await.unwrap();
    assert!(serde_json::from_value::<cirquora_core::GeoipStatus>(v).is_ok());
    // wire names
    assert_eq!(Command::GeoipStatus.method(), "geoip_status");
    assert_eq!(Command::GeoipCheckNow.method(), "geoip_check_now");
    let ev = serde_json::to_value(Event::GeoipUpdated {
        version: "2026-12-01".into(),
        build_epoch: 1,
    })
    .unwrap();
    assert_eq!(ev["type"], "geoip_updated");
    assert_eq!(
        Event::GeoipUpdated {
            version: String::new(),
            build_epoch: 0
        }
        .topic(),
        Some(cirquora_ipc::Topic::Geoip)
    );
    e.mgr.shutdown().await;
}
