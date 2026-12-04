use super::*;
use crate::testkit;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const EPOCH_A: u64 = 1_796_000_000; // 2026-11-30
const EPOCH_B: u64 = 1_796_400_000; // newer

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Chunked,
    /// Send headers, then nothing.
    Stall,
    /// Promise the full length, send half, close.
    Truncate,
}

struct File {
    body: Vec<u8>,
    etag: String,
}

#[derive(Default)]
struct Shared {
    files: HashMap<String, File>,
    mode: Option<Mode>,
    /// `(path, if-none-match)` of every request.
    requests: Vec<(String, Option<String>)>,
}

struct Server {
    addr: SocketAddr,
    s: Arc<Mutex<Shared>>,
    full_gets: Arc<AtomicUsize>,
}

impl Server {
    async fn start() -> Server {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let s = Arc::new(Mutex::new(Shared::default()));
        let full_gets = Arc::new(AtomicUsize::new(0));
        let (s2, g2) = (s.clone(), full_gets.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut c, _)) = l.accept().await else {
                    return;
                };
                let (s, g) = (s2.clone(), g2.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let mut n = 0;
                    loop {
                        let k = c.read(&mut buf[n..]).await.unwrap_or(0);
                        if k == 0 {
                            return;
                        }
                        n += k;
                        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                    let inm = req
                        .lines()
                        .find_map(|l| l.strip_prefix("If-None-Match: "))
                        .map(str::to_string);
                    let (resp_body, etag, mode) = {
                        let mut g = s.lock().unwrap();
                        g.requests.push((path.clone(), inm.clone()));
                        let mode = g.mode.unwrap_or(Mode::Normal);
                        match g.files.get(path.trim_start_matches('/')) {
                            Some(f) => (Some(f.body.clone()), f.etag.clone(), mode),
                            None => (None, String::new(), mode),
                        }
                    };
                    let Some(body) = resp_body else {
                        let _ = c
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                            .await;
                        return;
                    };
                    if inm.as_deref() == Some(etag.as_str()) {
                        let _ = c
                            .write_all(
                                format!("HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\n\r\n")
                                    .as_bytes(),
                            )
                            .await;
                        return;
                    }
                    g.fetch_add(1, SeqCst);
                    match mode {
                        Mode::Normal => {
                            let h = format!(
                                "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\n\r\n",
                                body.len()
                            );
                            let _ = c.write_all(h.as_bytes()).await;
                            let _ = c.write_all(&body).await;
                        }
                        Mode::Chunked => {
                            let h = format!("HTTP/1.1 200 OK\r\nETag: {etag}\r\nTransfer-Encoding: chunked\r\n\r\n");
                            let _ = c.write_all(h.as_bytes()).await;
                            for ch in body.chunks(1000) {
                                let _ = c.write_all(format!("{:x}\r\n", ch.len()).as_bytes()).await;
                                let _ = c.write_all(ch).await;
                                let _ = c.write_all(b"\r\n").await;
                            }
                            let _ = c.write_all(b"0\r\n\r\n").await;
                        }
                        Mode::Stall => {
                            let h = format!(
                                "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\n\r\n",
                                body.len()
                            );
                            let _ = c.write_all(h.as_bytes()).await;
                            tokio::time::sleep(Duration::from_secs(30)).await;
                        }
                        Mode::Truncate => {
                            let h = format!(
                                "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\n\r\n",
                                body.len()
                            );
                            let _ = c.write_all(h.as_bytes()).await;
                            let _ = c.write_all(&body[..body.len() / 2]).await;
                        }
                    }
                });
            }
        });
        Server { addr, s, full_gets }
    }
    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }
    fn put(&self, e: Edition, body: Vec<u8>, etag: &str) {
        self.s.lock().unwrap().files.insert(
            e.file_name().to_string(),
            File {
                body,
                etag: format!("\"{etag}\""),
            },
        );
    }
    fn mode(&self, m: Mode) {
        self.s.lock().unwrap().mode = Some(m);
    }
    fn downloads(&self) -> usize {
        self.full_gets.load(SeqCst)
    }
    fn requests(&self) -> Vec<(String, Option<String>)> {
        self.s.lock().unwrap().requests.clone()
    }
}

fn cfg(srv: &Server) -> UpdaterConfig {
    UpdaterConfig {
        base_url: srv.base(),
        mirrors: vec![],
        idle_timeout: Duration::from_secs(5),
        total_timeout: Duration::from_secs(20),
        ..UpdaterConfig::default()
    }
}

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn no_cb(_: Edition) {}

fn files_in(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn reader_resolves_country_city_asn_and_ignores_unknown() {
    let db = GeoDb::empty();
    assert!(db.lookup(ip("8.8.8.8")).country.is_none());
    for e in Edition::ALL {
        db.install(validate(testkit::build(e, EPOCH_A), e, true).unwrap());
    }
    let r = db.lookup(ip("8.8.8.8"));
    assert_eq!(r.country.as_ref().map(|c| c.code.as_str()), Some("US"));
    assert_eq!(r.country.unwrap().name.as_deref(), Some("United States"));
    assert_eq!(r.city.as_deref(), Some("Mountain View"));
    assert_eq!(r.asn.as_ref().map(|a| a.number), Some(15169));
    assert_eq!(r.asn.unwrap().org.as_deref(), Some("GOOGLE"));
    assert_eq!(
        db.lookup(ip("2001:4860:4860::8888")).country.unwrap().code,
        "US"
    );
    // unknown / private addresses resolve to nothing: never guessed
    assert_eq!(db.lookup(ip("10.1.2.3")), GeoLookup::default());
    assert_eq!(db.build_epoch(), Some(EPOCH_A));
    // dropping an optional edition keeps country working
    db.remove(Edition::City);
    let r = db.lookup(ip("1.1.1.1"));
    assert_eq!((r.country.unwrap().code, r.city), ("AU".to_string(), None));
}

#[test]
fn country_only_db_still_answers_country() {
    let db = GeoDb::empty();
    db.install(
        validate(
            testkit::build(Edition::Country, EPOCH_A),
            Edition::Country,
            false,
        )
        .unwrap(),
    );
    let r = db.lookup(ip("9.9.9.9"));
    assert_eq!(r.country.unwrap().code, "US");
    assert!(r.asn.is_none() && r.city.is_none());
}

#[test]
fn validation_rejects_garbage_wrong_type_and_bad_dates() {
    assert!(validate(b"not a database".to_vec(), Edition::Country, true).is_err());
    assert!(validate(vec![], Edition::Country, true).is_err());
    let asn = testkit::build(Edition::Asn, EPOCH_A);
    let e = validate(asn, Edition::Country, true)
        .unwrap_err()
        .to_string();
    assert!(e.contains("expected a GeoLite2-Country"), "{e}");
    assert!(validate(testkit::build(Edition::Country, 5), Edition::Country, true).is_err());
    let far = u32::MAX as u64;
    assert!(validate(
        testkit::build(Edition::Country, far),
        Edition::Country,
        true
    )
    .is_err());
    let mut b = testkit::build(Edition::Country, EPOCH_A);
    b.truncate(b.len() / 2);
    assert!(validate(b, Edition::Country, true).is_err());
}

#[tokio::test]
async fn first_install_then_unchanged_sends_etag_and_downloads_nothing() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(&srv));

    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(
        r.updated,
        vec![(Edition::Country, EPOCH_A)],
        "{:?}",
        r.errors
    );
    assert_eq!(srv.downloads(), 1);
    assert_eq!(db.lookup(ip("8.8.8.8")).country.unwrap().code, "US");
    let m = Meta::load(dir.path());
    assert_eq!(
        m.edition(Edition::Country).unwrap().etag.as_deref(),
        Some("\"v1\"")
    );
    assert_eq!(m.source.as_deref(), Some("direct"));
    assert!(m.last_checked.is_some() && m.last_updated.is_some());
    assert_eq!(
        files_in(dir.path()),
        vec!["GeoLite2-Country.mmdb", "meta.json"]
    );

    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(r.updated.is_empty() && r.errors.is_empty());
    assert_eq!(r.unchanged, vec![Edition::Country]);
    assert_eq!(
        srv.downloads(),
        1,
        "unchanged version must not be downloaded again"
    );
    let reqs = srv.requests();
    assert_eq!(
        reqs[1].1.as_deref(),
        Some("\"v1\""),
        "second request is conditional"
    );
    assert_eq!(reqs[0].1, None, "first request is unconditional");
}

#[tokio::test]
async fn new_version_is_downloaded_validated_and_swapped_keeping_previous() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(&srv));
    up.check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    let held = db.clone();
    assert_eq!(held.build_epoch(), Some(EPOCH_A));

    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_B),
        "v2",
    );
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(
        r.updated,
        vec![(Edition::Country, EPOCH_B)],
        "{:?}",
        r.errors
    );
    assert_eq!(
        held.build_epoch(),
        Some(EPOCH_B),
        "clones of the handle see the swap"
    );
    assert_eq!(srv.downloads(), 2);
    assert_eq!(
        files_in(dir.path()),
        vec![
            "GeoLite2-Country.mmdb",
            "GeoLite2-Country.mmdb.prev",
            "meta.json"
        ]
    );
    // a fresh process loads the new database
    let fresh = GeoDb::load_dir(dir.path());
    assert_eq!(fresh.build_epoch(), Some(EPOCH_B));
}

#[tokio::test]
async fn corrupt_download_is_rejected_old_db_kept_no_partials() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(&srv));
    up.check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;

    for (name, body) in [
        ("garbage", b"<html>rate limited</html>".to_vec()),
        ("wrong type", testkit::build(Edition::Asn, EPOCH_B)),
        (
            "older build",
            testkit::build(Edition::Country, EPOCH_A - 1000),
        ),
    ] {
        srv.put(Edition::Country, body, name);
        let r = up
            .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
            .await;
        assert!(r.updated.is_empty(), "{name}");
        assert!(
            matches!(r.errors[0].1, GeoError::Invalid(_) | GeoError::Stale),
            "{name}: {:?}",
            r.errors
        );
        assert_eq!(db.build_epoch(), Some(EPOCH_A), "{name}: old DB kept");
        assert_eq!(db.lookup(ip("8.8.8.8")).country.unwrap().code, "US");
        assert_eq!(
            files_in(dir.path()),
            vec!["GeoLite2-Country.mmdb", "meta.json"],
            "{name}"
        );
    }
    // the tag of the rejected file was never stored
    let m = Meta::load(dir.path());
    assert_eq!(
        m.edition(Edition::Country).unwrap().etag.as_deref(),
        Some("\"v1\"")
    );
}

#[tokio::test]
async fn truncated_transfer_and_http_errors_are_failures() {
    let srv = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(&srv));
    // 404
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Http(404)));
    // truncated body
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    srv.mode(Mode::Truncate);
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(
        matches!(r.errors[0].1, GeoError::Network(_)),
        "{:?}",
        r.errors
    );
    assert!(!db.has(Edition::Country));
    assert!(files_in(dir.path())
        .iter()
        .all(|f| !f.ends_with(".part") && !f.ends_with(".mmdb")));
    assert!(
        Meta::load(dir.path()).last_checked.is_none(),
        "a failed pass is not a successful check"
    );
}

#[tokio::test]
async fn chunked_responses_work() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    srv.mode(Mode::Chunked);
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(&srv));
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(r.updated.len(), 1, "{:?}", r.errors);
}

#[tokio::test]
async fn size_limit_is_enforced() {
    let srv = Server::start().await;
    let body = testkit::build(Edition::Country, EPOCH_A);
    srv.put(Edition::Country, body.clone(), "v1");
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let mut c = cfg(&srv);
    c.max_bytes_override = Some(body.len() as u64 - 1);
    let up = Updater::new(dir.path(), db.clone(), c);
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(
        matches!(r.errors[0].1, GeoError::TooLarge(_)),
        "{:?}",
        r.errors
    );
    assert!(!db.has(Edition::Country));
    assert_eq!(files_in(dir.path()), Vec::<String>::new());

    // chunked transfers have no Content-Length: the running total is what is capped
    srv.mode(Mode::Chunked);
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(
        matches!(r.errors[0].1, GeoError::TooLarge(_)),
        "{:?}",
        r.errors
    );
    assert_eq!(files_in(dir.path()), Vec::<String>::new());
}

#[tokio::test]
async fn stalled_server_times_out() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    srv.mode(Mode::Stall);
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let mut c = cfg(&srv);
    c.idle_timeout = Duration::from_millis(300);
    let up = Updater::new(dir.path(), db, c);
    let t0 = std::time::Instant::now();
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Timeout), "{:?}", r.errors);
    assert!(t0.elapsed() < Duration::from_secs(10));
    assert!(files_in(dir.path()).iter().all(|f| !f.ends_with(".part")));
}

#[tokio::test]
async fn plain_http_to_the_internet_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let c = UpdaterConfig {
        base_url: "http://example.com/x".into(),
        mirrors: vec![],
        ..UpdaterConfig::default()
    };
    let up = Updater::new(dir.path(), GeoDb::empty(), c);
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Network(_)));
}

#[test]
fn loader_falls_back_to_prev_when_current_is_damaged_and_skips_garbage() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("GeoLite2-Country.mmdb"), b"damaged").unwrap();
    std::fs::write(
        dir.path().join("GeoLite2-Country.mmdb.prev"),
        testkit::build(Edition::Country, EPOCH_A),
    )
    .unwrap();
    std::fs::write(dir.path().join("GeoLite2-ASN.mmdb"), b"x").unwrap();
    let db = GeoDb::load_dir(dir.path());
    assert!(db.has(Edition::Country) && !db.has(Edition::Asn));
    assert_eq!(db.lookup(ip("1.1.1.1")).country.unwrap().code, "AU");
    // nothing at all is fine too
    assert!(!GeoDb::load_dir(&dir.path().join("missing")).can_resolve_country());
}

#[test]
fn hot_swap_never_blocks_or_tears_readers() {
    let db = GeoDb::empty();
    db.install(
        validate(
            testkit::build(Edition::Country, EPOCH_A),
            Edition::Country,
            false,
        )
        .unwrap(),
    );
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut readers = vec![];
    for _ in 0..4 {
        let (db, stop) = (db.clone(), stop.clone());
        readers.push(std::thread::spawn(move || {
            let mut n = 0u64;
            while !stop.load(SeqCst) {
                let c = db
                    .lookup(ip("8.8.8.8"))
                    .country
                    .expect("always answers during swaps");
                assert_eq!(c.code, "US");
                n += 1;
            }
            n
        }));
    }
    let a = testkit::build(Edition::Country, EPOCH_A);
    let b = testkit::build(Edition::Country, EPOCH_B);
    for i in 0..200 {
        let bytes = if i % 2 == 0 { b.clone() } else { a.clone() };
        db.install(validate(bytes, Edition::Country, false).unwrap());
    }
    stop.store(true, SeqCst);
    let total: u64 = readers.into_iter().map(|h| h.join().unwrap()).sum();
    assert!(total > 0);
}

// ---------------------------------------------------------------- service

struct TestEnv {
    settings: Mutex<GeoSettings>,
    ready: std::sync::atomic::AtomicBool,
    events: Mutex<Vec<GeoEvent>>,
    dials: AtomicUsize,
}

impl TestEnv {
    fn new(auto: bool) -> Arc<Self> {
        Arc::new(Self {
            settings: Mutex::new(GeoSettings {
                auto_update: auto,
                via: Via::Direct,
                asn: false,
                city: false,
            }),
            ready: std::sync::atomic::AtomicBool::new(true),
            events: Mutex::new(vec![]),
            dials: AtomicUsize::new(0),
        })
    }
    fn updated_events(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                GeoEvent::Updated { version, .. } => Some(version.clone()),
                _ => None,
            })
            .collect()
    }
}

#[async_trait::async_trait]
impl Env for TestEnv {
    fn settings(&self) -> GeoSettings {
        *self.settings.lock().unwrap()
    }
    async fn dialer(&self, _via: Via) -> Result<Arc<dyn Dial>> {
        if !self.ready.load(SeqCst) {
            return Err(GeoError::NotReady);
        }
        self.dials.fetch_add(1, SeqCst);
        Ok(Arc::new(DirectDial))
    }
    fn emit(&self, ev: GeoEvent) {
        self.events.lock().unwrap().push(ev);
    }
}

fn svc_cfg(srv: &Server) -> ServiceConfig {
    ServiceConfig {
        updater: cfg(srv),
        startup_delay: Duration::from_millis(10),
        interval: Duration::from_millis(400),
        retry_base: Duration::from_millis(100),
        retry_max: Duration::from_millis(200),
        not_ready_poll: Duration::from_millis(50),
    }
}

async fn until<F: Fn() -> bool>(f: F) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition not reached");
}

#[tokio::test]
async fn service_first_run_waits_for_tor_downloads_then_auto_updates() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::load_dir(dir.path());
    let svc = GeoService::new(dir.path(), db.clone(), svc_cfg(&srv));
    assert_eq!(svc.status().state, GeoState::Missing);
    let env = TestEnv::new(true);
    env.ready.store(false, SeqCst);
    let cancel = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env.clone(), cancel.clone());

    until(|| svc.status().waiting_for_tor).await;
    assert_eq!(
        srv.requests().len(),
        0,
        "nothing is fetched while Tor is not ready"
    );
    assert_eq!(svc.status().state, GeoState::Missing);

    env.ready.store(true, SeqCst);
    until(|| svc.status().state == GeoState::Ready).await;
    let st = svc.status();
    assert_eq!(st.version.as_deref(), Some("2026-11-30"));
    assert_eq!(st.source.as_deref(), Some("direct"));
    assert!(st.last_checked.is_some() && st.error.is_none() && !st.waiting_for_tor);
    until(|| env.updated_events().len() == 1).await;
    assert!(env
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, GeoEvent::StatusChanged(s) if s.state == GeoState::Downloading)));

    // a newer upstream build is picked up by the scheduled check and announced exactly once
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_B),
        "v2",
    );
    until(|| env.updated_events().len() == 2).await;
    assert_eq!(db.build_epoch(), Some(EPOCH_B));
    assert_eq!(svc.status().version.as_deref(), Some("2026-12-04"));
    // revalidations in between were conditional
    assert!(srv.downloads() == 2);
    cancel.cancel();
    h.await.unwrap();
}

#[tokio::test]
async fn service_respects_auto_update_off_but_manual_check_works() {
    let srv = Server::start().await;
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    let dir = tempfile::tempdir().unwrap();
    let svc = GeoService::new(dir.path(), GeoDb::empty(), svc_cfg(&srv));
    let env = TestEnv::new(false);
    let cancel = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env.clone(), cancel.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(srv.requests().len(), 0, "auto-update off: no network");
    svc.check_now();
    until(|| svc.status().state == GeoState::Ready).await;
    assert_eq!(srv.downloads(), 1);
    cancel.cancel();
    h.await.unwrap();
}

#[tokio::test]
async fn service_reports_honest_error_when_first_download_fails_and_recovers() {
    let srv = Server::start().await; // no files: 404
    let dir = tempfile::tempdir().unwrap();
    let svc = GeoService::new(dir.path(), GeoDb::empty(), svc_cfg(&srv));
    let env = TestEnv::new(true);
    let cancel = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env.clone(), cancel.clone());
    until(|| svc.status().state == GeoState::Error).await;
    assert!(svc.status().error.unwrap().contains("404"));
    srv.put(
        Edition::Country,
        testkit::build(Edition::Country, EPOCH_A),
        "v1",
    );
    until(|| svc.status().state == GeoState::Ready).await;
    assert!(svc.status().error.is_none());
    cancel.cancel();
    h.await.unwrap();
}

#[tokio::test]
async fn service_downloads_optional_editions_and_drops_them_when_disabled() {
    let srv = Server::start().await;
    for e in Edition::ALL {
        srv.put(e, testkit::build(e, EPOCH_A), "v1");
    }
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let svc = GeoService::new(dir.path(), db.clone(), svc_cfg(&srv));
    let env = TestEnv::new(true);
    env.settings.lock().unwrap().asn = true;
    env.settings.lock().unwrap().city = true;
    let cancel = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env.clone(), cancel.clone());
    until(|| svc.status().editions.len() == 3).await;
    let r = db.lookup(ip("1.1.1.1"));
    assert_eq!(
        (r.city.as_deref(), r.asn.map(|a| a.number)),
        (Some("Sydney"), Some(13335))
    );

    env.settings.lock().unwrap().city = false;
    svc.poke();
    until(|| !db.has(Edition::City)).await;
    assert!(!dir.path().join("GeoLite2-City.mmdb").exists());
    assert!(db.has(Edition::Country) && db.has(Edition::Asn));
    cancel.cancel();
    h.await.unwrap();
}
