//! Failure matrix for the updater/service: a scriptable loopback HTTP server throws every kind of
//! misbehaviour at the client; the invariant is always the same: nothing is installed from a bad
//! response, the installed database and its tag stay intact, no `.part` is left behind, and the
//! error is honest.

use super::*;
use crate::testkit;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const EPOCH_A: u64 = 1_796_000_000;
const EPOCH_B: u64 = 1_796_400_000;

enum Act {
    Write(Vec<u8>),
    Sleep(u64),
}

fn w(s: impl AsRef<[u8]>) -> Act {
    Act::Write(s.as_ref().to_vec())
}

struct Req {
    path: String,
    inm: Option<String>,
}

type ReqLog = Arc<Mutex<Vec<(String, Option<String>)>>>;
type Handler = Arc<dyn Fn(&Req) -> Vec<Act> + Send + Sync>;

struct Srv {
    port: u16,
    hits: Arc<AtomicUsize>,
    reqs: ReqLog,
}

impl Srv {
    async fn start(h: impl Fn(&Req) -> Vec<Act> + Send + Sync + 'static) -> Srv {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let reqs = Arc::new(Mutex::new(vec![]));
        let h: Handler = Arc::new(h);
        let (hits2, reqs2) = (hits.clone(), reqs.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut c, _)) = l.accept().await else {
                    return;
                };
                let (h, hits, reqs) = (h.clone(), hits2.clone(), reqs2.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let mut n = 0;
                    loop {
                        let k = c.read(&mut buf[n..]).await.unwrap_or(0);
                        if k == 0 {
                            return;
                        }
                        n += k;
                        if buf[..n].windows(4).any(|x| x == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let req = Req {
                        path: text.split_whitespace().nth(1).unwrap_or("").to_string(),
                        inm: text
                            .lines()
                            .find_map(|l| l.strip_prefix("If-None-Match: "))
                            .map(str::to_string),
                    };
                    hits.fetch_add(1, SeqCst);
                    reqs.lock()
                        .unwrap()
                        .push((req.path.clone(), req.inm.clone()));
                    for a in h(&req) {
                        match a {
                            Act::Write(b) => {
                                if c.write_all(&b).await.is_err() {
                                    return;
                                }
                            }
                            Act::Sleep(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                        }
                    }
                });
            }
        });
        Srv { port, hits, reqs }
    }
    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn hits(&self) -> usize {
        self.hits.load(SeqCst)
    }
}

fn ok(body: &[u8], etag: Option<&str>, ctype: &str) -> Vec<Act> {
    let e = etag
        .map(|e| format!("ETag: \"{e}\"\r\n"))
        .unwrap_or_default();
    let mut v = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\n{e}Content-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    v.extend_from_slice(body);
    vec![Act::Write(v)]
}

fn status(line: &str, extra: &str) -> Vec<Act> {
    vec![w(format!(
        "HTTP/1.1 {line}\r\n{extra}Content-Length: 0\r\n\r\n"
    ))]
}

fn cfg(base: String) -> UpdaterConfig {
    UpdaterConfig {
        base_url: base,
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

/// Run one Country pass against `base` into a fresh dir and return (db, dir, report).
async fn one_pass(base: String) -> (GeoDb, tempfile::TempDir, CheckReport) {
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(base));
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    (db, dir, r)
}

/// The shared "nothing happened" invariant after a rejected response.
fn assert_rejected(db: &GeoDb, dir: &std::path::Path, r: &CheckReport) {
    assert!(r.updated.is_empty() && r.unchanged.is_empty(), "{r:?}");
    assert_eq!(r.errors.len(), 1, "{r:?}");
    assert!(!db.has(Edition::Country));
    assert!(
        db.lookup(ip("8.8.8.8")).country.is_none(),
        "never fabricated"
    );
    assert_eq!(
        files_in(dir),
        Vec::<String>::new(),
        "no .part / partial leftovers"
    );
}

fn good() -> Vec<u8> {
    testkit::build(Edition::Country, EPOCH_A)
}

// ------------------------------------------------------------ transport failures

#[tokio::test]
async fn dns_failure_and_connection_refused_are_network_errors() {
    // `.invalid` never resolves (RFC 6761); port 1 on loopback is closed.
    for base in ["https://geo.nonexistent.invalid", "http://127.0.0.1:1"] {
        let (db, dir, r) = one_pass(base.into()).await;
        assert!(
            matches!(r.errors[0].1, GeoError::Network(_)),
            "{base}: {r:?}"
        );
        assert_rejected(&db, dir.path(), &r);
    }
}

#[tokio::test]
async fn tls_handshake_failure_is_an_error_not_a_downgrade() {
    // https:// URL, but the peer speaks plain HTTP: the handshake fails, nothing is read as data.
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = l.accept().await else {
                return;
            };
            let _ = c
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc")
                .await;
        }
    });
    let (db, dir, r) = one_pass(format!("https://127.0.0.1:{port}")).await;
    assert!(matches!(r.errors[0].1, GeoError::Network(_)), "{r:?}");
    assert_rejected(&db, dir.path(), &r);
}

#[tokio::test]
async fn truncated_body_with_valid_headers_is_discarded() {
    let srv = Srv::start(|_| {
        let b = good();
        let mut v = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v1\"\r\n\r\n",
            b.len()
        )
        .into_bytes();
        v.extend_from_slice(&b[..b.len() - 7]);
        vec![Act::Write(v)]
    })
    .await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(matches!(r.errors[0].1, GeoError::Network(_)), "{r:?}");
    assert_rejected(&db, dir.path(), &r);
}

#[tokio::test]
async fn slow_loris_headers_and_body_hit_the_total_deadline() {
    // One header byte every 40 ms keeps the *idle* timer happy forever; the total bound ends it.
    let srv = Srv::start(|_| {
        let mut v = vec![];
        for b in b"HTTP/1.1 200 OK\r\nX-Slow: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".iter() {
            v.push(Act::Write(vec![*b]));
            v.push(Act::Sleep(40));
        }
        v
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut c = cfg(srv.base());
    c.idle_timeout = Duration::from_millis(500);
    c.total_timeout = Duration::from_millis(700);
    let up = Updater::new(dir.path(), GeoDb::empty(), c);
    let t0 = std::time::Instant::now();
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Timeout), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(5));

    // Same for a body trickling in under the idle limit.
    let srv = Srv::start(|_| {
        let mut v = vec![w("HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n")];
        for _ in 0..200 {
            v.push(w([0u8; 50]));
            v.push(Act::Sleep(40));
        }
        v
    })
    .await;
    let mut c = cfg(srv.base());
    c.idle_timeout = Duration::from_millis(500);
    c.total_timeout = Duration::from_millis(700);
    let up = Updater::new(dir.path(), GeoDb::empty(), c);
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Timeout), "{r:?}");
    assert_eq!(files_in(dir.path()), Vec::<String>::new());
}

// ------------------------------------------------------------ HTTP-level surprises

#[tokio::test]
async fn http_status_matrix() {
    for (line, extra, want) in [
        ("403 Forbidden", "", "http:403"),
        ("404 Not Found", "", "http:404"),
        ("429 Too Many Requests", "", "http:429"),
        ("500 Internal Server Error", "", "http:500"),
        ("503 Service Unavailable", "", "http:503"),
        (
            "429 Too Many Requests",
            "Retry-After: 120\r\n",
            "throttled:120",
        ),
        (
            "503 Service Unavailable",
            "Retry-After: 30\r\n",
            "throttled:30",
        ),
        // absurd values are capped to a day
        (
            "429 Too Many Requests",
            "Retry-After: 99999999\r\n",
            "throttled:86400",
        ),
        // an HTTP-date Retry-After is ignored (plain backoff applies)
        (
            "429 Too Many Requests",
            "Retry-After: Wed, 21 Oct 2026 07:28:00 GMT\r\n",
            "http:429",
        ),
    ] {
        let srv = Srv::start(move |_| status(line, extra)).await;
        let (db, dir, r) = one_pass(srv.base()).await;
        let got = match &r.errors[0].1 {
            GeoError::Http(c) => format!("http:{c}"),
            GeoError::Throttled { retry_after, .. } => {
                format!("throttled:{}", retry_after.as_secs())
            }
            other => format!("other:{other}"),
        };
        assert_eq!(got, want, "{line} / {extra}");
        assert_rejected(&db, dir.path(), &r);
    }
}

#[tokio::test]
async fn html_gzip_zip_and_wrong_content_are_rejected() {
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        (
            "html page as 200 octet-stream",
            b"<!doctype html><html><body>Sign in</body></html>".to_vec(),
            "application/octet-stream",
        ),
        (
            "html page as 200 text/html",
            b"<html>rate limited</html>".to_vec(),
            "text/html; charset=utf-8",
        ),
        (
            "json error as 200",
            br#"{"message":"API rate limit exceeded"}"#.to_vec(),
            "application/json",
        ),
        (
            "gzip stream",
            vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 1, 2, 3, 4],
            "application/octet-stream",
        ),
        (
            "zip archive",
            b"PK\x03\x04\x14\x00\x00\x00\x08\x00rest-of-zip".to_vec(),
            "application/zip",
        ),
        ("empty-ish", b"x".to_vec(), "application/octet-stream"),
    ];
    for (name, body, ctype) in cases {
        let srv = Srv::start(move |_| ok(&body, Some("v1"), ctype)).await;
        let (db, dir, r) = one_pass(srv.base()).await;
        assert!(
            matches!(r.errors[0].1, GeoError::Invalid(_)),
            "{name}: {r:?}"
        );
        assert_rejected(&db, dir.path(), &r);
    }
    // Content-Encoding: gzip is refused outright (we ask for identity).
    let srv = Srv::start(|_| {
        vec![w(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 4\r\n\r\nabcd",
        )]
    })
    .await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(matches!(r.errors[0].1, GeoError::Network(_)), "{r:?}");
    assert_rejected(&db, dir.path(), &r);
}

#[tokio::test]
async fn wrong_edition_served_as_country_and_corrupt_files_are_rejected() {
    let asn = testkit::build(Edition::Asn, EPOCH_A);
    let srv = Srv::start(move |_| ok(&asn, Some("v1"), "application/octet-stream")).await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(
        matches!(&r.errors[0].1, GeoError::Invalid(m) if m.contains("expected")),
        "{r:?}"
    );
    assert_rejected(&db, dir.path(), &r);

    // Valid length, damaged search tree.
    let mut bad = good();
    for b in bad.iter_mut().take(200).skip(20) {
        *b ^= 0xA5;
    }
    let srv = Srv::start(move |_| ok(&bad, Some("v1"), "application/octet-stream")).await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(matches!(r.errors[0].1, GeoError::Invalid(_)), "{r:?}");
    assert_rejected(&db, dir.path(), &r);

    // Metadata cut off (file truncated but the server is consistent about the length).
    let cut = good()[..good().len() - 60].to_vec();
    let srv = Srv::start(move |_| ok(&cut, Some("v1"), "application/octet-stream")).await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(matches!(r.errors[0].1, GeoError::Invalid(_)), "{r:?}");
    assert_rejected(&db, dir.path(), &r);
}

// ------------------------------------------------------------ redirects

#[test]
fn redirect_policy_allow_list() {
    let u = |s: &str| crate::http::Url::parse(s).unwrap();
    let from = u("https://raw.githubusercontent.com/a/b");
    for ok in [
        "https://raw.githubusercontent.com/x",
        "https://github.com/P3TERX/GeoLite.mmdb/raw/download/GeoLite2-ASN.mmdb",
        "https://cdn.jsdelivr.net/gh/x",
    ] {
        assert!(crate::http::redirect_allowed(&from, &u(ok)), "{ok}");
    }
    for bad in [
        "https://evil.example/x",
        "https://raw.githubusercontent.com.evil.example/x",
        "https://githubusercontent.com/x",
        "https://github.com:8443/x",
        "http://127.0.0.1:9/x",
    ] {
        assert!(!crate::http::redirect_allowed(&from, &u(bad)), "{bad}");
    }
    // https -> http on the same host is a downgrade
    assert!(!crate::http::redirect_allowed(
        &u("https://example.org/a"),
        &u("http://127.0.0.1/a")
    ));
}

#[tokio::test]
async fn redirects_loop_cross_host_and_same_origin() {
    // loop
    let srv = Srv::start(|r| status("302 Found", &format!("Location: {}\r\n", r.path))).await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(
        matches!(&r.errors[0].1, GeoError::Network(m) if m.contains("redirects")),
        "{r:?}"
    );
    assert!(srv.hits() <= 5, "bounded: {}", srv.hits());
    assert_rejected(&db, dir.path(), &r);

    // another origin (other port on loopback, or the internet): refused, never contacted
    let other = Srv::start(|_| ok(&good(), Some("v1"), "application/octet-stream")).await;
    let target = format!("http://127.0.0.1:{}/x", other.port);
    for loc in [
        target,
        "https://evil.example/GeoLite2-Country.mmdb".to_string(),
    ] {
        let srv = Srv::start(move |_| status("301 Moved", &format!("Location: {loc}\r\n"))).await;
        let (db, dir, r) = one_pass(srv.base()).await;
        assert!(
            matches!(&r.errors[0].1, GeoError::Network(m) if m.contains("refused redirect")),
            "{r:?}"
        );
        assert_rejected(&db, dir.path(), &r);
    }
    assert_eq!(other.hits(), 0, "the off-list host was never contacted");

    // redirect without a Location
    let srv = Srv::start(|_| status("302 Found", "")).await;
    let (db, dir, r) = one_pass(srv.base()).await;
    assert!(matches!(r.errors[0].1, GeoError::Network(_)), "{r:?}");
    assert_rejected(&db, dir.path(), &r);

    // same-origin relative redirect works
    let srv = Srv::start(|r| {
        if r.path == "/GeoLite2-Country.mmdb" {
            status("302 Found", "Location: /moved/country.mmdb\r\n")
        } else {
            ok(&good(), Some("v1"), "application/octet-stream")
        }
    })
    .await;
    let (db, _dir, r) = one_pass(srv.base()).await;
    assert_eq!(r.updated.len(), 1, "{r:?}");
    assert!(db.has(Edition::Country));
}

// ------------------------------------------------------------ disk

#[cfg(unix)]
#[tokio::test]
async fn read_only_directory_fails_cleanly_and_keeps_the_installed_db() {
    use std::os::unix::fs::PermissionsExt;
    let srv = Srv::start(|_| {
        ok(
            &testkit::build(Edition::Country, EPOCH_B),
            Some("v2"),
            "application/octet-stream",
        )
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("GeoLite2-Country.mmdb"), good()).unwrap();
    let db = GeoDb::load_dir(dir.path());
    assert!(db.has(Edition::Country));
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::File::create(dir.path().join("probe")).is_ok() {
        // running as root: permissions do not apply, nothing to test
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let up = Updater::new(dir.path(), db.clone(), cfg(srv.base()));
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(r.errors[0].1, GeoError::Io(_)),
        "an honest file error: {r:?}"
    );
    assert_eq!(
        db.build_epoch(),
        Some(EPOCH_A),
        "installed database untouched"
    );
    assert_eq!(db.lookup(ip("8.8.8.8")).country.unwrap().code, "US");
    assert_eq!(files_in(dir.path()), vec!["GeoLite2-Country.mmdb"]);
}

#[tokio::test]
async fn unwritable_data_dir_path_is_an_error() {
    // the "directory" is a regular file
    let f = tempfile::NamedTempFile::new().unwrap();
    let up = Updater::new(
        f.path().join("geoip"),
        GeoDb::empty(),
        cfg("http://127.0.0.1:1".into()),
    );
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Io(_)), "{r:?}");
}

// ------------------------------------------------------------ files, meta, versions

#[tokio::test]
async fn part_leftovers_are_cleaned_at_startup_unless_another_instance_runs() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("GeoLite2-Country.mmdb.part"), b"half").unwrap();
    std::fs::write(p.join("meta.json.part"), b"{").unwrap();
    std::fs::write(p.join("GeoLite2-Country.mmdb"), good()).unwrap();
    let db = GeoDb::load_dir(p);
    let _svc = GeoService::new(p, db.clone(), ServiceConfig::default());
    assert_eq!(files_in(p), vec!["GeoLite2-Country.mmdb"]);
    assert!(db.has(Edition::Country));

    // a fresh lock means another process may be mid-download: its .part must survive
    std::fs::write(p.join("update.lock"), b"4242").unwrap();
    std::fs::write(p.join("GeoLite2-ASN.mmdb.part"), b"in progress").unwrap();
    let _svc = GeoService::new(p, db, ServiceConfig::default());
    assert!(p.join("GeoLite2-ASN.mmdb.part").exists());
}

#[tokio::test]
async fn two_instances_one_directory_lock_and_adoption() {
    let dir = tempfile::tempdir().unwrap();
    let v = Arc::new(Mutex::new((EPOCH_A, "v1")));
    let v2 = v.clone();
    let srv = Srv::start(move |r| {
        let (epoch, tag) = *v2.lock().unwrap();
        if r.inm.as_deref() == Some(&format!("\"{tag}\"")) {
            return status("304 Not Modified", &format!("ETag: \"{tag}\"\r\n"));
        }
        let mut a = vec![Act::Sleep(300)]; // keep the first updater busy
        a.extend(ok(
            &testkit::build(Edition::Country, epoch),
            Some(tag),
            "application/octet-stream",
        ));
        a
    })
    .await;
    let (db_a, db_b) = (GeoDb::empty(), GeoDb::empty());
    let a = Updater::new(dir.path(), db_a.clone(), cfg(srv.base()));
    let b = Updater::new(dir.path(), db_b.clone(), cfg(srv.base()));
    let (ra, rb) = tokio::join!(
        a.check(&DirectDial, &[Edition::Country], "direct", &no_cb),
        async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            b.check(&DirectDial, &[Edition::Country], "direct", &no_cb)
                .await
        }
    );
    assert_eq!(ra.updated.len(), 1, "{ra:?}");
    assert!(matches!(rb.errors[0].1, GeoError::Locked), "{rb:?}");
    assert_eq!(
        srv.hits(),
        1,
        "the second instance never touched the network"
    );
    assert!(!dir.path().join("update.lock").exists(), "lock released");
    assert_eq!(
        files_in(dir.path()),
        vec!["GeoLite2-Country.mmdb", "meta.json"]
    );

    // B's next pass adopts the file A installed, without downloading it again.
    let rb = b
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(rb.errors.is_empty(), "{rb:?}");
    assert!(db_b.has(Edition::Country), "adopted from disk");
    assert_eq!(db_b.build_epoch(), Some(EPOCH_A));
    assert_eq!(srv.hits(), 2, "one conditional request, answered 304");

    // A newer version installed by A is adopted by B too.
    *v.lock().unwrap() = (EPOCH_B, "v2");
    let ra = a
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(ra.updated, vec![(Edition::Country, EPOCH_B)], "{ra:?}");
    let rb = b
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(rb.errors.is_empty() && rb.updated.is_empty(), "{rb:?}");
    assert_eq!(db_b.build_epoch(), Some(EPOCH_B));
}

#[tokio::test]
async fn stale_lock_from_a_crashed_instance_is_taken_over() {
    let srv = Srv::start(|_| ok(&good(), Some("v1"), "application/octet-stream")).await;
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("update.lock");
    std::fs::write(&lock, b"1").unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&lock).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 3600))
        .unwrap();
    drop(f);
    let up = Updater::new(dir.path(), GeoDb::empty(), cfg(srv.base()));
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(r.updated.len(), 1, "{r:?}");
}

#[tokio::test]
async fn corrupt_meta_costs_only_a_redownload_and_no_etag_is_not_an_update() {
    let dir = tempfile::tempdir().unwrap();
    let srv = Srv::start(|_| ok(&good(), None, "application/octet-stream")).await; // no ETag at all
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(srv.base()));
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(r.updated.len(), 1, "{r:?}");

    // garbage meta.json
    std::fs::write(dir.path().join("meta.json"), b"{{{ not json \xff\xfe").unwrap();
    assert!(Meta::load(dir.path()).editions.is_empty());
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    // the same file arrives again (no tag to revalidate with): not an update, nothing swapped
    assert!(r.updated.is_empty() && r.errors.is_empty(), "{r:?}");
    assert_eq!(r.unchanged, vec![Edition::Country]);
    assert!(db.has(Edition::Country));
    assert_eq!(srv.hits(), 2);
    let m = Meta::load(dir.path());
    assert!(m.last_checked.is_some(), "meta is healthy again: {m:?}");
    assert_eq!(
        files_in(dir.path()),
        vec!["GeoLite2-Country.mmdb", "meta.json"]
    );

    // a truncated (zero-length) meta behaves the same
    std::fs::write(dir.path().join("meta.json"), b"").unwrap();
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(r.errors.is_empty());
}

#[tokio::test]
async fn older_build_is_refused_and_far_future_build_is_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let ver = Arc::new(Mutex::new(EPOCH_B));
    let v2 = ver.clone();
    let srv = Srv::start(move |_| {
        ok(
            &testkit::build(Edition::Country, *v2.lock().unwrap()),
            None,
            "application/octet-stream",
        )
    })
    .await;
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(srv.base()));
    assert_eq!(
        up.check(&DirectDial, &[Edition::Country], "direct", &no_cb)
            .await
            .updated
            .len(),
        1
    );
    *ver.lock().unwrap() = EPOCH_A; // rollback attack / stale CDN
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Stale), "{r:?}");
    assert_eq!(db.build_epoch(), Some(EPOCH_B));
    // a build date years in the future would block every later update: refused
    *ver.lock().unwrap() = 4_000_000_000;
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Invalid(_)), "{r:?}");
    assert_eq!(db.build_epoch(), Some(EPOCH_B));
}

#[tokio::test]
async fn superseded_previous_file_is_pruned_after_a_week() {
    let srv = Srv::start(|_| {
        ok(
            &testkit::build(Edition::Country, EPOCH_B),
            Some("v2"),
            "application/octet-stream",
        )
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("GeoLite2-Country.mmdb"), good()).unwrap();
    std::fs::write(p.join("GeoLite2-Country.mmdb.prev"), good()).unwrap();
    let db = GeoDb::load_dir(p);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let mut m = Meta::default();
    m.editions.insert(
        "GeoLite2-Country".into(),
        crate::meta::EditionMeta {
            updated_at: now - 8 * 86_400,
            build_epoch: EPOCH_A,
            ..Default::default()
        },
    );
    m.save(p).unwrap();
    let up = Updater::new(p, db, cfg(srv.base()));
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(r.updated.len(), 1, "{r:?}");
    // the install itself just made a fresh .prev (the 8-day-old one was pruned first)
    assert!(p.join("GeoLite2-Country.mmdb.prev").exists());
    let mut m = Meta::load(p);
    m.editions.get_mut("GeoLite2-Country").unwrap().updated_at = now - 8 * 86_400;
    m.save(p).unwrap();
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(r.errors.is_empty(), "{r:?}");
    assert!(!p.join("GeoLite2-Country.mmdb.prev").exists(), "pruned");
}

// ------------------------------------------------------------ mirrors and file names

#[tokio::test]
async fn mirror_fallback_file_overrides_and_etag_origin() {
    let primary = Srv::start(|_| status("503 Service Unavailable", "")).await;
    let seen = Arc::new(Mutex::new(vec![]));
    let seen2 = seen.clone();
    let mirror = Srv::start(move |r| {
        seen2.lock().unwrap().push((r.path.clone(), r.inm.clone()));
        if r.path == "/country-v2.mmdb" {
            ok(&good(), Some("W/mirror"), "application/octet-stream")
        } else {
            status("404 Not Found", "")
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let mut c = cfg(primary.base());
    c.mirrors = vec![Source {
        base_url: mirror.base(),
        editions: vec![Edition::Country],
    }];
    c.files.insert(Edition::Country, "country-v2.mmdb".into());
    let up = Updater::new(dir.path(), db.clone(), c);
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert_eq!(r.updated.len(), 1, "{r:?}");
    assert_eq!(primary.hits(), 1);
    let m = Meta::load(dir.path());
    let em = m.edition(Edition::Country).unwrap();
    assert_eq!(em.origin.as_deref(), Some(mirror.base().as_str()));

    // next pass: primary still down, the mirror is asked conditionally with ITS tag
    let r = up
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(r.errors.is_empty() && r.unchanged.len() == 1, "{r:?}");
    assert!(
        primary
            .reqs
            .lock()
            .unwrap()
            .iter()
            .all(|(_, inm)| inm.is_none()),
        "a mirror's tag is never sent to the primary"
    );

    // both down: the primary's error is the one reported
    let down = Srv::start(|_| status("500 Internal Server Error", "")).await;
    let mut c = cfg(primary.base());
    c.mirrors = vec![Source {
        base_url: down.base(),
        editions: vec![],
    }];
    let dir2 = tempfile::tempdir().unwrap();
    let up2 = Updater::new(dir2.path(), GeoDb::empty(), c);
    let r = up2
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(matches!(r.errors[0].1, GeoError::Http(503)), "{r:?}");

    // a mirror serving an older build than ours is "nothing new", not an error
    let old = Srv::start(|_| {
        ok(
            &testkit::build(Edition::Country, EPOCH_A),
            Some("W/o"),
            "application/octet-stream",
        )
    })
    .await;
    let newer = testkit::build(Edition::Country, EPOCH_B);
    std::fs::write(dir2.path().join("GeoLite2-Country.mmdb"), newer).unwrap();
    let db3 = GeoDb::load_dir(dir2.path());
    let mut c = cfg(primary.base());
    c.mirrors = vec![Source {
        base_url: old.base(),
        editions: vec![],
    }];
    let up3 = Updater::new(dir2.path(), db3.clone(), c);
    let r = up3
        .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
        .await;
    assert!(r.errors.is_empty() && r.unchanged.len() == 1, "{r:?}");
    assert_eq!(db3.build_epoch(), Some(EPOCH_B));
}

// ------------------------------------------------------------ concurrency

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lookups_never_fail_while_updates_install() {
    let dir = tempfile::tempdir().unwrap();
    let ver = Arc::new(AtomicUsize::new(0));
    let v2 = ver.clone();
    let srv = Srv::start(move |_| {
        let n = v2.load(SeqCst) as u64;
        ok(
            &testkit::build(Edition::Country, EPOCH_A + n * 3600),
            None,
            "application/octet-stream",
        )
    })
    .await;
    let db = GeoDb::empty();
    let up = Updater::new(dir.path(), db.clone(), cfg(srv.base()));
    assert_eq!(
        up.check(&DirectDial, &[Edition::Country], "direct", &no_cb)
            .await
            .updated
            .len(),
        1
    );
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let readers: Vec<_> = (0..3)
        .map(|_| {
            let (db, stop) = (db.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut n = 0u64;
                while !stop.load(SeqCst) {
                    assert_eq!(
                        db.lookup(ip("8.8.8.8"))
                            .country
                            .expect("answers during install")
                            .code,
                        "US"
                    );
                    n += 1;
                }
                n
            })
        })
        .collect();
    for i in 1..=15 {
        ver.store(i, SeqCst);
        let r = up
            .check(&DirectDial, &[Edition::Country], "direct", &no_cb)
            .await;
        assert_eq!(r.updated.len(), 1, "pass {i}: {r:?}");
    }
    stop.store(true, SeqCst);
    let total: u64 = readers.into_iter().map(|h| h.join().unwrap()).sum();
    assert!(total > 100);
    assert_eq!(db.build_epoch(), Some(EPOCH_A + 15 * 3600));
}

// ------------------------------------------------------------ service: offline, backoff

struct Env2 {
    settings: GeoSettings,
}
#[async_trait::async_trait]
impl Env for Env2 {
    fn settings(&self) -> GeoSettings {
        self.settings
    }
    async fn dialer(&self, _via: Via) -> Result<Arc<dyn Dial>> {
        Ok(Arc::new(DirectDial))
    }
    fn emit(&self, _ev: GeoEvent) {}
}

fn env() -> Arc<Env2> {
    Arc::new(Env2 {
        settings: GeoSettings {
            auto_update: true,
            via: Via::Direct,
            asn: false,
            city: false,
        },
    })
}

fn svc_cfg(base: String, retry_base_ms: u64, retry_max_ms: u64) -> ServiceConfig {
    ServiceConfig {
        updater: cfg(base),
        startup_delay: Duration::from_millis(10),
        interval: Duration::from_secs(3600),
        retry_base: Duration::from_millis(retry_base_ms),
        retry_max: Duration::from_millis(retry_max_ms),
        not_ready_poll: Duration::from_millis(50),
    }
}

#[tokio::test]
async fn first_run_offline_shows_error_never_a_country_and_backs_off() {
    let dir = tempfile::tempdir().unwrap();
    let db = GeoDb::empty();
    let svc = GeoService::new(
        dir.path(),
        db.clone(),
        svc_cfg("http://127.0.0.1:1".into(), 150, 400),
    );
    let c = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env(), c.clone());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let st = svc.status();
    assert_eq!(st.state, GeoState::Error, "{st:?}");
    assert!(st.error.is_some() && st.version.is_none() && st.editions.is_empty());
    assert!(
        db.lookup(ip("8.8.8.8")).country.is_none(),
        "never fabricated"
    );
    assert!(db.country_of(ip("1.1.1.1")).is_none());
    c.cancel();
    h.await.unwrap();
}

#[tokio::test]
async fn failures_back_off_with_jitter_and_retry_after_is_honoured() {
    // plain 500: attempts at ~0, 150, +300, +400... (>= base, doubling, capped): bounded count
    let srv = Srv::start(|_| status("500 Internal Server Error", "")).await;
    let dir = tempfile::tempdir().unwrap();
    let svc = GeoService::new(dir.path(), GeoDb::empty(), svc_cfg(srv.base(), 200, 800));
    let c = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env(), c.clone());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    c.cancel();
    h.await.unwrap();
    let n = srv.hits();
    // schedule (min, jitter only adds): 10, +200, +400, +800 -> at most 4 in 1.5 s, at least 2
    assert!((2..=4).contains(&n), "attempts: {n}");

    // 429 + Retry-After: 2 s is a floor even though retry_base is 50 ms
    let srv = Srv::start(|_| status("429 Too Many Requests", "Retry-After: 2\r\n")).await;
    let dir = tempfile::tempdir().unwrap();
    let svc = GeoService::new(dir.path(), GeoDb::empty(), svc_cfg(srv.base(), 50, 100));
    let c = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env(), c.clone());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(srv.hits(), 1, "no retry before Retry-After");
    assert_eq!(svc.status().state, GeoState::Error);
    c.cancel();
    h.await.unwrap();
}

#[tokio::test]
async fn service_with_a_locked_directory_is_not_an_error() {
    let srv = Srv::start(|_| ok(&good(), Some("v1"), "application/octet-stream")).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("update.lock"), b"9999").unwrap(); // another instance, fresh
    let svc = GeoService::new(dir.path(), GeoDb::empty(), svc_cfg(srv.base(), 100, 200));
    let c = tokio_util::sync::CancellationToken::new();
    let h = svc.spawn(env(), c.clone());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(srv.hits(), 0);
    assert_ne!(svc.status().state, GeoState::Error);
    // the other instance finishes and releases: we proceed
    std::fs::remove_file(dir.path().join("update.lock")).unwrap();
    for _ in 0..100 {
        if svc.status().state == GeoState::Ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(svc.status().state, GeoState::Ready);
    c.cancel();
    h.await.unwrap();
}

// ------------------------------------------------------------ performance (manual)

/// `GEO_BENCH_DIR=<dir with real GeoLite2-*.mmdb> cargo test -p cirquora-geo --release --
/// --ignored --nocapture bench`
#[test]
#[ignore]
fn bench_real_databases() {
    let Ok(d) = std::env::var("GEO_BENCH_DIR") else {
        eprintln!("GEO_BENCH_DIR not set");
        return;
    };
    let rss = || -> u64 {
        let o = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse::<u64>()
            .unwrap_or(0)
    };
    let r0 = rss();
    for set in [
        &[Edition::Country, Edition::Asn][..],
        &[Edition::Country, Edition::Asn, Edition::City][..],
    ] {
        let t0 = std::time::Instant::now();
        let db = GeoDb::empty();
        for e in set {
            let bytes = std::fs::read(std::path::Path::new(&d).join(e.file_name())).unwrap();
            let t = std::time::Instant::now();
            db.install(validate(bytes, *e, true).unwrap());
            eprintln!("{:?}: validate+verify {:?}", e, t.elapsed());
        }
        eprintln!(
            "load {:?}: {:?}, RSS +{} MB",
            set,
            t0.elapsed(),
            (rss() - r0) / 1024
        );
        let mut x: u32 = 0x9e3779b9;
        let n = 200_000;
        let t = std::time::Instant::now();
        let mut hits = 0;
        for _ in 0..n {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let a = IpAddr::from(std::net::Ipv4Addr::from(x));
            if db.lookup(a).country.is_some() {
                hits += 1;
            }
        }
        let el = t.elapsed();
        eprintln!(
            "lookup: {n} random IPv4 in {:?} = {:?}/lookup ({hits} with country)",
            el,
            el / n
        );
    }
}
