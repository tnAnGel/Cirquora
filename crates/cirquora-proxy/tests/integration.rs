#![allow(clippy::field_reassign_with_default)]
use cirquora_core::{CirquoraError, CountryCode, GeoPolicy, ListenAuth, Protocol, ProxyConfig};
use cirquora_engine::{MockBehavior, MockEngine, TorEngine};
use cirquora_proxy::{ConnLimits, ProxyServer};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn engine() -> Arc<MockEngine> {
    let e = MockEngine::new(MockBehavior::default());
    e.start().await.unwrap();
    e
}

fn cfg(p: Protocol) -> ProxyConfig {
    ProxyConfig::new("t", 0, p)
}

fn auth_cfg(p: Protocol) -> ProxyConfig {
    let mut c = cfg(p);
    c.auth = Some(ListenAuth {
        username: "user".into(),
        secret_ref: "x".into(),
    });
    c
}

async fn start(
    c: ProxyConfig,
    e: Arc<MockEngine>,
    geo: GeoPolicy,
    limits: ConnLimits,
    secret: Option<&str>,
) -> ProxyServer {
    ProxyServer::start(c, e, geo, limits, secret.map(String::from))
        .await
        .unwrap()
}

async fn socks(addr: SocketAddr) -> TcpStream {
    TcpStream::connect(addr).await.unwrap()
}

async fn rd<const N: usize>(s: &mut TcpStream) -> [u8; N] {
    let mut b = [0u8; N];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
        .await
        .expect("timeout")
        .expect("read");
    b
}

async fn expect_closed(s: &mut TcpStream) {
    let mut b = [0u8; 16];
    let r = tokio::time::timeout(Duration::from_secs(5), s.read(&mut b))
        .await
        .expect("not closed in time");
    assert!(matches!(r, Ok(0) | Err(_)));
}

async fn no_auth_hello(s: &mut TcpStream) {
    s.write_all(&[5, 1, 0]).await.unwrap();
    assert_eq!(rd::<2>(s).await, [5, 0]);
}

fn domain_req(host: &str, port: u16) -> Vec<u8> {
    let mut v = vec![5, 1, 0, 3, host.len() as u8];
    v.extend_from_slice(host.as_bytes());
    v.extend_from_slice(&port.to_be_bytes());
    v
}

async fn echo_check(s: &mut TcpStream, data: &[u8]) {
    s.write_all(data).await.unwrap();
    let mut got = vec![0u8; data.len()];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, data);
}

#[tokio::test]
async fn socks5_domain_ipv4_ipv6_echo() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::default().allow_private_targets(true),
        None,
    )
    .await;
    let addr = srv.local_addr();

    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("example.onion", 80)).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 0]);
    echo_check(&mut s, b"hello domain").await;

    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&[5, 1, 0, 1, 10, 0, 0, 1, 0x01, 0xbb])
        .await
        .unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 0]);
    echo_check(&mut s, b"hello v4").await;

    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    let mut req = vec![5, 1, 0, 4];
    req.extend_from_slice(&[0; 15]);
    req.push(1);
    req.extend_from_slice(&443u16.to_be_bytes());
    s.write_all(&req).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 0]);
    echo_check(&mut s, b"hello v6").await;
    srv.shutdown().await;
}

#[tokio::test]
async fn socks5_auth_success_and_failure() {
    let e = engine().await;
    let srv = start(
        auth_cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::default(),
        Some("pw"),
    )
    .await;
    let addr = srv.local_addr();

    // no-auth only offered -> 0xFF
    let mut s = socks(addr).await;
    s.write_all(&[5, 1, 0]).await.unwrap();
    assert_eq!(rd::<2>(&mut s).await, [5, 0xFF]);
    expect_closed(&mut s).await;

    // wrong password
    let mut s = socks(addr).await;
    s.write_all(&[5, 1, 2]).await.unwrap();
    assert_eq!(rd::<2>(&mut s).await, [5, 2]);
    s.write_all(&[1, 4, b'u', b's', b'e', b'r', 3, b'b', b'a', b'd'])
        .await
        .unwrap();
    assert_eq!(rd::<2>(&mut s).await, [1, 1]);
    expect_closed(&mut s).await;

    // ok
    let mut s = socks(addr).await;
    s.write_all(&[5, 2, 0, 2]).await.unwrap();
    assert_eq!(rd::<2>(&mut s).await, [5, 2]);
    s.write_all(&[1, 4, b'u', b's', b'e', b'r', 2, b'p', b'w'])
        .await
        .unwrap();
    assert_eq!(rd::<2>(&mut s).await, [1, 0]);
    s.write_all(&domain_req("a.example", 1)).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 0]);
    echo_check(&mut s, b"authed").await;
    srv.shutdown().await;
}

#[tokio::test]
async fn socks5_bad_version_bind_udp_atyp() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let addr = srv.local_addr();

    let mut s = socks(addr).await;
    s.write_all(&[4, 1, 0, 80, 1, 2, 3, 4, 0]).await.unwrap();
    expect_closed(&mut s).await;

    for cmd in [2u8, 3u8] {
        let mut s = socks(addr).await;
        no_auth_hello(&mut s).await;
        let mut r = domain_req("x.example", 80);
        r[1] = cmd;
        s.write_all(&r).await.unwrap();
        assert_eq!(rd::<10>(&mut s).await[..2], [5, 7]);
        expect_closed(&mut s).await;
    }

    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&[5, 1, 0, 9, 0, 0]).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 8]);
    srv.shutdown().await;
}

#[tokio::test]
async fn socks5_engine_failure_reply() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e.clone(),
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    e.set_fail_connect(true);
    let mut s = socks(srv.local_addr()).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    let r = rd::<10>(&mut s).await;
    assert_eq!(r[0], 5);
    assert_eq!(r[1], 1);
    assert_eq!(srv.stats().connect_failures, 1);
    srv.shutdown().await;
}

#[tokio::test]
async fn sec_strict_geo_fails_closed_and_live_update() {
    let e = engine().await;
    let jp = GeoPolicy {
        allow: vec![CountryCode::new("JP").unwrap()],
        exclude: vec![],
        strict: true,
    };
    let srv = start(
        cfg(Protocol::Socks5),
        e.clone(),
        jp,
        ConnLimits::default(),
        None,
    )
    .await;
    let addr = srv.local_addr();
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 2]); // not allowed by ruleset
    assert_eq!(e.connects.load(std::sync::atomic::Ordering::SeqCst), 0);

    // Live relax -> new connections succeed.
    srv.set_geo(GeoPolicy::default());
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 0]);
    srv.shutdown().await;
}

#[tokio::test]
async fn sec_non_strict_policy_failure_is_host_unreachable() {
    let e = engine().await;
    let geo = GeoPolicy {
        allow: vec![CountryCode::new("JP").unwrap()],
        exclude: vec![],
        strict: false,
    };
    let srv = start(cfg(Protocol::Socks5), e, geo, ConnLimits::default(), None).await;
    let mut s = socks(srv.local_addr()).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 4]);
    srv.shutdown().await;
}

async fn http_req(addr: SocketAddr, req: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        let mut b = [0u8; 512];
        loop {
            match s.read(&mut b).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    out.extend_from_slice(&b[..n]);
                    if out.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
            }
        }
    })
    .await;
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn http_connect_success_405_and_errors() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::HttpConnect),
        e.clone(),
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let addr = srv.local_addr();

    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(b"CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n")
        .await
        .unwrap();
    let ok = b"HTTP/1.1 200 Connection Established\r\n\r\n";
    let mut got = vec![0u8; ok.len()];
    s.read_exact(&mut got).await.unwrap();
    assert_eq!(got, ok);
    echo_check(&mut s, b"tunnel").await;
    drop(s);

    let r = http_req(
        addr,
        "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n",
    )
    .await;
    assert!(r.starts_with("HTTP/1.1 405"), "{r}");
    assert!(r.contains("Allow: CONNECT"));

    e.set_fail_connect(true);
    let r = http_req(addr, "CONNECT example.com:443 HTTP/1.1\r\n\r\n").await;
    assert!(r.starts_with("HTTP/1.1 502"), "{r}");
    srv.shutdown().await;
}

#[tokio::test]
async fn http_connect_auth() {
    let e = engine().await;
    let srv = start(
        auth_cfg(Protocol::HttpConnect),
        e,
        GeoPolicy::default(),
        ConnLimits::default(),
        Some("pw"),
    )
    .await;
    let addr = srv.local_addr();
    let r = http_req(addr, "CONNECT a.example:443 HTTP/1.1\r\n\r\n").await;
    assert!(r.starts_with("HTTP/1.1 407"), "{r}");
    assert!(r.contains("Proxy-Authenticate: Basic"));
    // user:bad
    let r = http_req(
        addr,
        "CONNECT a.example:443 HTTP/1.1\r\nProxy-Authorization: Basic dXNlcjpiYWQ=\r\n\r\n",
    )
    .await;
    assert!(r.starts_with("HTTP/1.1 407"), "{r}");
    // user:pw
    let r = http_req(
        addr,
        "CONNECT a.example:443 HTTP/1.1\r\nProxy-Authorization: Basic dXNlcjpwdw==\r\n\r\n",
    )
    .await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    srv.shutdown().await;
}

#[tokio::test]
async fn sec_http_smuggling_and_injection_rejected() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::HttpConnect),
        e.clone(),
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let addr = srv.local_addr();
    let cases = [
        "CONNECT a.example:443 HTTP/1.1\r\nContent-Length: 5\r\n\r\n",
        "CONNECT a.example:443 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
        "CONNECT a.example:443 HTTP/1.1\r\nX: a\r\n folded\r\n\r\n",
        "CONNECT a.example:443 HTTP/1.1\nHost: x\n\r\n\r\n",
        "CONNECT a.example:443 HTTP/1.1\r\nX: a\nInjected: 1\r\n\r\n",
        "CONNECT a.example:443  HTTP/1.1\r\n\r\n",
        "CONNECT a.example:443 HTTP/9.9\r\n\r\n",
        "CONNECT a.example HTTP/1.1\r\n\r\n",
        "CONNECT a.example:0 HTTP/1.1\r\n\r\n",
        "CONNECT a/b.example:80 HTTP/1.1\r\n\r\n",
        "CONNECT user@a.example:80 HTTP/1.1\r\n\r\n",
        "CONNECT a.example:80 HTTP/1.1\r\nBad Name: x\r\n\r\n",
        "CONNECT a.example:80 HTTP/1.1\r\nX: \u{e9}\r\n\r\n",
    ];
    for c in cases {
        let r = http_req(addr, c).await;
        assert!(r.starts_with("HTTP/1.1 400"), "case {c:?} -> {r:?}");
    }
    assert_eq!(e.connects.load(std::sync::atomic::Ordering::SeqCst), 0);
    // Oversized head -> 431
    let big = format!(
        "CONNECT a.example:80 HTTP/1.1\r\nX: {}\r\n\r\n",
        "a".repeat(20_000)
    );
    let r = http_req(addr, &big).await;
    assert!(r.starts_with("HTTP/1.1 431"), "{r}");
    srv.shutdown().await;
}

#[tokio::test]
async fn connection_limit_enforced() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::new(2, 100),
        None,
    )
    .await;
    let addr = srv.local_addr();
    let mut held = Vec::new();
    for _ in 0..2 {
        let mut s = socks(addr).await;
        no_auth_hello(&mut s).await;
        held.push(s);
    }
    let mut over = socks(addr).await;
    expect_closed(&mut over).await;
    assert_eq!(srv.stats().rejected_over_limit, 1);
    assert_eq!(srv.stats().active_connections, 2);
    drop(held);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(srv.stats().active_connections, 0);
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    srv.shutdown().await;
}

#[tokio::test]
async fn shared_global_limit_enforced() {
    let e = engine().await;
    let lim = ConnLimits::new(10, 1);
    let a = start(
        cfg(Protocol::Socks5),
        e.clone(),
        GeoPolicy::default(),
        lim.clone(),
        None,
    )
    .await;
    let b = start(cfg(Protocol::Socks5), e, GeoPolicy::default(), lim, None).await;
    let mut s1 = socks(a.local_addr()).await;
    no_auth_hello(&mut s1).await;
    let mut s2 = socks(b.local_addr()).await;
    expect_closed(&mut s2).await;
    assert_eq!(b.stats().rejected_over_limit, 1);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test]
async fn port_in_use_error() {
    let e = engine().await;
    let a = start(
        cfg(Protocol::Socks5),
        e.clone(),
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let c = cfg(Protocol::Socks5);
    let c = ProxyConfig {
        listen_port: a.local_addr().port(),
        ..c
    };
    let r = ProxyServer::start(c, e, GeoPolicy::default(), ConnLimits::default(), None).await;
    assert!(matches!(r, Err(CirquoraError::PortInUse(_))));
    a.shutdown().await;
}

#[tokio::test]
async fn sec_external_listener_requires_auth() {
    let e = engine().await;
    let mut c = cfg(Protocol::Socks5);
    c.listen_ip = "0.0.0.0".parse().unwrap();
    let r = ProxyServer::start(
        c.clone(),
        e.clone(),
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    assert!(matches!(r, Err(CirquoraError::InvalidConfig(_))));
    c.allow_external = true;
    let r = ProxyServer::start(c, e, GeoPolicy::default(), ConnLimits::default(), None).await;
    assert!(matches!(r, Err(CirquoraError::InvalidConfig(_))));
}

#[tokio::test]
async fn graceful_shutdown_releases_port_and_closes_connections() {
    let e = engine().await;
    let mut limits = ConnLimits::default();
    limits.shutdown_grace = Duration::from_millis(100);
    let srv = start(
        cfg(Protocol::Socks5),
        e.clone(),
        GeoPolicy::default(),
        limits,
        None,
    )
    .await;
    let addr = srv.local_addr();
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    rd::<10>(&mut s).await;
    srv.shutdown().await;
    expect_closed(&mut s).await;
    assert_eq!(srv.stats().active_connections, 0);
    // Port reusable immediately.
    let c = ProxyConfig {
        listen_port: addr.port(),
        ..cfg(Protocol::Socks5)
    };
    let again = ProxyServer::start(c, e, GeoPolicy::default(), ConnLimits::default(), None)
        .await
        .unwrap();
    again.shutdown().await;
    srv.shutdown().await; // idempotent
}

#[tokio::test]
async fn byte_counters_correct() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let mut s = socks(srv.local_addr()).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    rd::<10>(&mut s).await;
    echo_check(&mut s, &[7u8; 1000]).await;
    echo_check(&mut s, &[8u8; 234]).await;
    let st = srv.stats();
    assert_eq!(st.bytes_out, 1234);
    assert_eq!(st.bytes_in, 1234);
    assert_eq!(st.total_accepted, 1);
    assert_eq!(st.active_connections, 1);
    srv.shutdown().await;
}

#[tokio::test]
async fn handshake_timeout_closes_idle_client() {
    let e = engine().await;
    let mut l = ConnLimits::default();
    l.handshake_timeout = Duration::from_millis(150);
    let srv = start(cfg(Protocol::Socks5), e, GeoPolicy::default(), l, None).await;
    let mut s = socks(srv.local_addr()).await;
    expect_closed(&mut s).await;
    assert_eq!(srv.stats().handshake_failures, 1);
    srv.shutdown().await;
}

#[tokio::test]
async fn idle_timeout_closes_tunnel() {
    let e = engine().await;
    let mut l = ConnLimits::default();
    l.idle_timeout = Duration::from_millis(200);
    let srv = start(cfg(Protocol::Socks5), e, GeoPolicy::default(), l, None).await;
    let mut s = socks(srv.local_addr()).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    rd::<10>(&mut s).await;
    expect_closed(&mut s).await;
    srv.shutdown().await;
}

#[tokio::test]
async fn sec_fuzz_garbage_does_not_panic_or_hang() {
    let e = engine().await;
    for proto in [Protocol::Socks5, Protocol::HttpConnect] {
        let mut l = ConnLimits::default();
        l.handshake_timeout = Duration::from_millis(300);
        let srv = start(cfg(proto), e.clone(), GeoPolicy::default(), l, None).await;
        let addr = srv.local_addr();
        // deterministic xorshift
        let mut x: u64 = 0x9E3779B97F4A7C15;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for i in 0..60 {
            let len = if i % 10 == 0 {
                70_000
            } else {
                (next() % 300) as usize
            };
            let data: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let mut s = TcpStream::connect(addr).await.unwrap();
            let _ = s.write_all(&data).await;
            let _ = s.shutdown().await;
            let mut sink = [0u8; 256];
            let _ = tokio::time::timeout(Duration::from_secs(2), s.read(&mut sink)).await;
        }
        // Truncated valid-looking SOCKS prefixes
        for prefix in [
            &[5u8][..],
            &[5, 255, 0][..],
            &[5, 1, 0, 5, 1, 0, 3, 255][..],
        ] {
            let mut s = TcpStream::connect(addr).await.unwrap();
            let _ = s.write_all(prefix).await;
            drop(s);
        }
        // Server still healthy afterwards.
        if proto == Protocol::Socks5 {
            let mut s = socks(addr).await;
            no_auth_hello(&mut s).await;
            // zero-length domain -> general failure
            s.write_all(&[5, 1, 0, 3, 0, 0, 80]).await.unwrap();
            assert_eq!(rd::<10>(&mut s).await[..2], [5, 1]);
        } else {
            let r = http_req(addr, "CONNECT a.example:443 HTTP/1.1\r\n\r\n").await;
            assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        }
        srv.shutdown().await;
    }
}

#[tokio::test]
async fn sec_domain_not_resolved_locally_passed_verbatim() {
    // A name that cannot resolve locally must still succeed (engine handles it).
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let mut s = socks(srv.local_addr()).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("this-does-not-resolve.invalid", 80))
        .await
        .unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 0]);
    srv.shutdown().await;
}

#[tokio::test]
async fn sec_non_public_targets_are_refused_before_the_engine() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e.clone(),
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let addr = srv.local_addr();
    // IPv4 loopback / private / link-local, IPv6 loopback.
    for ip in [
        [127, 0, 0, 1],
        [10, 0, 0, 1],
        [192, 168, 1, 1],
        [169, 254, 169, 254],
    ] {
        let mut s = socks(addr).await;
        no_auth_hello(&mut s).await;
        let mut req = vec![5, 1, 0, 1];
        req.extend_from_slice(&ip);
        req.extend_from_slice(&80u16.to_be_bytes());
        s.write_all(&req).await.unwrap();
        assert_eq!(rd::<10>(&mut s).await[..2], [5, 2], "{ip:?}");
    }
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    let mut req = vec![5, 1, 0, 4];
    req.extend_from_slice(&[0; 15]);
    req.push(1);
    req.extend_from_slice(&80u16.to_be_bytes());
    s.write_all(&req).await.unwrap();
    assert_eq!(rd::<10>(&mut s).await[..2], [5, 2]);
    // Names.
    for name in [
        "localhost",
        "a.localhost",
        "printer.local",
        "svc.internal",
        "2130706433",
        "0x7f.1",
    ] {
        let mut s = socks(addr).await;
        no_auth_hello(&mut s).await;
        s.write_all(&domain_req(name, 80)).await.unwrap();
        assert_eq!(rd::<10>(&mut s).await[..2], [5, 2], "{name}");
    }
    assert_eq!(srv.stats().blocked_targets, 11);
    assert_eq!(
        srv.stats().connect_failures,
        0,
        "engine must not be reached"
    );
    srv.shutdown().await;

    // HTTP CONNECT -> 403.
    let srv = start(
        cfg(Protocol::HttpConnect),
        engine().await,
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    for t in [
        "127.0.0.1:80",
        "[::1]:80",
        "localhost:80",
        "10.1.1.1:443",
        "2130706433:80",
    ] {
        let r = http_req(srv.local_addr(), &format!("CONNECT {t} HTTP/1.1\r\n\r\n")).await;
        assert!(r.starts_with("HTTP/1.1 403"), "{t}: {r}");
    }
    srv.shutdown().await;
}

#[tokio::test]
async fn sec_failed_auth_is_delayed() {
    use cirquora_proxy::AuthThrottleConfig;
    let mut limits = ConnLimits::default();
    limits.auth_throttle = AuthThrottleConfig {
        base_delay: Duration::from_millis(150),
        max_delay: Duration::from_millis(150),
        ..AuthThrottleConfig::default()
    };
    let srv = start(
        auth_cfg(Protocol::Socks5),
        engine().await,
        GeoPolicy::default(),
        limits,
        Some("pw"),
    )
    .await;
    let mut s = socks(srv.local_addr()).await;
    s.write_all(&[5, 1, 2]).await.unwrap();
    assert_eq!(rd::<2>(&mut s).await, [5, 2]);
    let t0 = std::time::Instant::now();
    s.write_all(&[1, 4, b'u', b's', b'e', b'r', 3, b'b', b'a', b'd'])
        .await
        .unwrap();
    assert_eq!(rd::<2>(&mut s).await, [1, 1]);
    assert!(
        t0.elapsed() >= Duration::from_millis(140),
        "{:?}",
        t0.elapsed()
    );
    assert_eq!(srv.stats().auth_throttled, 1);
    srv.shutdown().await;
}

#[tokio::test]
async fn bulk_transfer_integrity_across_adaptive_buffer_growth() {
    let e = engine().await;
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::default(),
        None,
    )
    .await;
    let mut s = socks(srv.local_addr()).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    rd::<10>(&mut s).await;
    let data: Vec<u8> = (0..1_500_000u32)
        .map(|i| (i.wrapping_mul(31) >> 3) as u8)
        .collect();
    let (mut r, mut w) = s.into_split();
    let d2 = data.clone();
    let writer = tokio::spawn(async move {
        w.write_all(&d2).await.unwrap();
        w.shutdown().await.unwrap(); // half-close: reply must still arrive in full
        w
    });
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), r.read_to_end(&mut got))
        .await
        .expect("echo did not finish")
        .unwrap();
    writer.await.unwrap();
    assert_eq!(got.len(), data.len());
    assert!(got == data);
    srv.shutdown().await;
}

#[tokio::test]
async fn ipv6_loopback_listener_serves_and_port_is_released_immediately() {
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("IPv6 loopback unavailable; skipping");
        return;
    }
    let e = engine().await;
    let mut c = cfg(Protocol::Socks5);
    c.listen_ip = std::net::Ipv6Addr::LOCALHOST.into();
    let srv = start(c, e, GeoPolicy::default(), ConnLimits::default(), None).await;
    let addr = srv.local_addr();
    assert!(addr.is_ipv6());
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("x.example", 80)).await.unwrap();
    rd::<10>(&mut s).await;
    echo_check(&mut s, b"v6").await;
    // Live connection still open: stopping must free the port right away (no TIME_WAIT block).
    srv.shutdown().await;
    drop(s);
    let again = tokio::net::TcpListener::bind(addr).await;
    assert!(again.is_ok(), "port not released: {:?}", again.err());
}

#[tokio::test]
async fn socks5_client_close_during_dial_cancels_and_releases_permit() {
    let e = MockEngine::new(MockBehavior {
        connect_delay: Duration::from_secs(60),
        ..MockBehavior::default()
    });
    e.start().await.unwrap();
    let srv = start(
        cfg(Protocol::Socks5),
        e,
        GeoPolicy::default(),
        ConnLimits::new(1, 100),
        None,
    )
    .await;
    let addr = srv.local_addr();
    let mut s = socks(addr).await;
    no_auth_hello(&mut s).await;
    s.write_all(&domain_req("example.com", 80)).await.unwrap();
    // Wait until the dial is in flight, then hang up.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(srv.stats().active_connections, 1);
    drop(s);
    let mut released = false;
    for _ in 0..40 {
        if srv.stats().active_connections == 0 {
            released = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        released,
        "permit still held after client closed during dial"
    );
    // The single slot is usable again.
    let mut s2 = socks(addr).await;
    no_auth_hello(&mut s2).await;
    srv.shutdown().await;
}
