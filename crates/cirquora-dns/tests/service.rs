mod common;
use cirquora_core::{CountryCode, GeoPolicy, Ipv6Policy};
use cirquora_dns::*;
use cirquora_engine::TorEngine;
use common::*;
use std::sync::Arc;
use std::time::Duration;

const A: u16 = 1;
const PTR: u16 = 12;
const AAAA: u16 = 28;

#[tokio::test]
async fn golden_a_answer_bytes() {
    let e = env().await;
    e.engine
        .script_dns("example.com", Some(vec![ip("93.184.216.34")]));
    let r = e
        .dns
        .answer(&Q::new("example.com", A).bytes())
        .await
        .unwrap();
    #[rustfmt::skip]
    let expect: Vec<u8> = [
        &[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0][..],            // header QR RD RA
        &[7, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 3, b'c', b'o', b'm', 0, 0, 1, 0, 1], // question
        &[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 0x01, 0x2C, 0, 4, 93, 184, 216, 34], // answer, ttl 300
    ].concat();
    assert_eq!(r, expect);
    assert_eq!(answer_ips(&r), vec![(ip("93.184.216.34"), 300)]);
}

#[tokio::test]
async fn question_case_is_echoed_verbatim_and_lookup_is_case_insensitive() {
    let e = env().await;
    e.engine
        .script_dns("example.com", Some(vec![ip("93.184.216.34")]));
    let q = Q::new("ExAmPlE.CoM", A).bytes();
    let r = e.dns.answer(&q).await.unwrap();
    assert_eq!(&r[12..12 + 17], &q[12..12 + 17], "0x20 case preserved");
    assert_eq!(answer_ips(&r).len(), 1);
}

#[tokio::test]
async fn aaaa_is_nodata_when_ipv6_blocked_and_never_asks_tor() {
    let e = env().await; // default policy: Block
    let r = e
        .dns
        .answer(&Q::new("example.com", AAAA).bytes())
        .await
        .unwrap();
    let h = header(&r);
    assert_eq!(
        (h.1 & 0xF, h.3, h.4),
        (0, 0, 1),
        "NOERROR, no answers, SOA in authority"
    );
    let p = oracle(&r);
    assert_eq!(p.name_servers.len(), 1);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[tokio::test]
async fn aaaa_answered_when_ipv6_routed_and_families_are_split() {
    let e = env_with(|c| c.ipv6 = Ipv6Policy::Route).await;
    e.engine.script_dns(
        "dual.example",
        Some(vec![ip("203.0.113.5"), ip("2001:db8::5")]),
    );
    let a = e
        .dns
        .answer(&Q::new("dual.example", A).bytes())
        .await
        .unwrap();
    let aaaa = e
        .dns
        .answer(&Q::new("dual.example", AAAA).bytes())
        .await
        .unwrap();
    assert_eq!(answer_ips(&a)[0].0, ip("203.0.113.5"));
    assert_eq!(answer_ips(&aaaa)[0].0, ip("2001:db8::5"));
    assert_eq!(answer_ips(&a).len() + answer_ips(&aaaa).len(), 2);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one engine lookup serves both families"
    );
    // v4-only name asked for AAAA: NODATA, not NXDOMAIN
    e.engine
        .script_dns("v4only.example", Some(vec![ip("203.0.113.6")]));
    let r = e
        .dns
        .answer(&Q::new("v4only.example", AAAA).bytes())
        .await
        .unwrap();
    assert_eq!((rcode(&r), header(&r).3), (0, 0));
}

#[tokio::test]
async fn nxdomain_comes_from_engine_not_found() {
    let e = env().await;
    e.engine.script_dns("nope.example", None);
    let r = e
        .dns
        .answer(&Q::new("nope.example", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 3);
    assert_eq!(header(&r).4, 1, "SOA for negative caching");
}

#[tokio::test]
async fn ptr_via_engine_and_unsupported_engines_give_nxdomain() {
    let e = env().await;
    e.engine
        .script_ptr(ip("93.184.216.34"), vec!["host.example.com".into()]);
    let r = e
        .dns
        .answer(&Q::new("34.216.184.93.in-addr.arpa", PTR).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 0);
    let p = oracle(&r);
    match &p.answers[0].rdata {
        simple_dns::rdata::RData::PTR(n) => assert_eq!(n.0.to_string(), "host.example.com"),
        other => panic!("{other:?}"),
    }
    // unknown reverse name: engine NotFound -> NXDOMAIN
    let r = e
        .dns
        .answer(&Q::new("35.216.184.93.in-addr.arpa", PTR).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 3);
    // malformed reverse name
    let r = e
        .dns
        .answer(&Q::new("x.in-addr.arpa", PTR).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 3);
}

mod noptr {
    use async_trait::async_trait;
    use cirquora_core::*;
    use cirquora_engine::*;
    use tokio::sync::watch;
    /// Engine that implements nothing of DNS (uses the trait defaults).
    pub struct Bare;
    #[async_trait]
    impl TorEngine for Bare {
        fn kind(&self) -> EngineKind {
            EngineKind::Mock
        }
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn state(&self) -> watch::Receiver<EngineState> {
            watch::channel(EngineState::Ready).1
        }
        async fn connect(&self, _: &TargetAddr, _: &StreamOptions) -> Result<BoxStream> {
            Err(CirquoraError::Engine("no".into()))
        }
        async fn refresh_circuits(&self) -> Result<()> {
            Ok(())
        }
        async fn available_countries(&self) -> Result<Vec<CountryCode>> {
            Ok(vec![])
        }
        async fn probe_exit(&self, _: &StreamOptions) -> Result<ExitInfo> {
            Err(CirquoraError::Engine("no".into()))
        }
    }
}

#[tokio::test]
async fn engine_without_dns_support_fails_closed() {
    let cfg = DnsConfig::new(Arc::new(FixedIsolation(opts("k"))));
    let dns = DnsService::new(Arc::new(noptr::Bare), cfg).unwrap();
    let r = dns.answer(&Q::new("example.com", A).bytes()).await.unwrap();
    assert_eq!(rcode(&r), 2, "A: SERVFAIL, no fallback");
    let r = dns
        .answer(&Q::new("34.216.184.93.in-addr.arpa", PTR).bytes())
        .await
        .unwrap();
    assert_eq!(
        rcode(&r),
        3,
        "PTR on an engine without reverse support: NXDOMAIN"
    );
}

#[tokio::test]
async fn other_types_nodata_meta_types_notimp_and_odd_classes_refused() {
    let e = env().await;
    for t in [15u16, 16, 65, 48, 43, 46, 2, 5, 6, 33, 99, 400] {
        let r = e
            .dns
            .answer(&Q::new("example.com", t).bytes())
            .await
            .unwrap();
        assert_eq!(
            (rcode(&r), header(&r).3, header(&r).4),
            (0, 0, 1),
            "type {t}"
        );
    }
    for t in [255u16, 252, 251, 253, 254, 250, 249] {
        let r = e
            .dns
            .answer(&Q::new("example.com", t).bytes())
            .await
            .unwrap();
        assert_eq!(rcode(&r), 4, "type {t}");
    }
    let mut q = Q::new("example.com", A);
    q.qclass = 3; // CH
    assert_eq!(rcode(&e.dns.answer(&q.bytes()).await.unwrap()), 5);
    q.qclass = 0x1234;
    assert_eq!(rcode(&e.dns.answer(&q.bytes()).await.unwrap()), 5);
    let mut q = Q::new("example.com", A);
    q.flags |= 5 << 11; // UPDATE
    assert_eq!(rcode(&e.dns.answer(&q.bytes()).await.unwrap()), 4);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "none of these reached Tor"
    );
}

#[tokio::test]
async fn malformed_input_gets_formerr_or_silence() {
    let e = env().await;
    assert!(e.dns.answer(&[]).await.is_none());
    assert!(e.dns.answer(&[1, 2, 3]).await.is_none());
    assert!(e.dns.answer(&[0; 11]).await.is_none());
    // a response must never be answered
    let mut resp = Q::new("example.com", A).bytes();
    resp[2] |= 0x80;
    assert!(e.dns.answer(&resp).await.is_none());
    // qdcount 0 / 2
    let mut q = Q::new("example.com", A).bytes();
    q[5] = 0;
    let r = e.dns.answer(&q).await.unwrap();
    assert_eq!((rcode(&r), r.len()), (1, 12));
    assert_eq!(&r[..2], &[0x12, 0x34], "id echoed");
    q[5] = 2;
    assert_eq!(rcode(&e.dns.answer(&q).await.unwrap()), 1);
    // truncated question
    let q = Q::new("example.com", A).bytes();
    assert_eq!(rcode(&e.dns.answer(&q[..q.len() - 3]).await.unwrap()), 1);
    // compression pointer inside the question
    let mut p = vec![
        0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0x0C, 0, 1, 0, 1,
    ];
    assert_eq!(rcode(&e.dns.answer(&p).await.unwrap()), 1);
    // reserved label type
    p[12] = 0x80;
    assert_eq!(rcode(&e.dns.answer(&p).await.unwrap()), 1);
    // two OPT records
    let mut q = Q::new("example.com", A).edns(1232).bytes();
    q[11] = 2;
    let opt = q[q.len() - 11..].to_vec();
    q.extend(opt);
    assert_eq!(rcode(&e.dns.answer(&q).await.unwrap()), 1);
    // oversize
    assert!(e.dns.answer(&vec![0u8; 5000]).await.is_none());
    // absurd counts
    let mut q = Q::new("example.com", A).bytes();
    q[6] = 0xFF;
    q[7] = 0xFF;
    assert_eq!(rcode(&e.dns.answer(&q).await.unwrap()), 1);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[tokio::test]
async fn non_host_names_are_not_resolved() {
    let e = env().await;
    // label with a space and with a high byte, via raw wire
    for bad in [&b"a b"[..], &[0xC3, 0xA9][..], b"a/b"] {
        let mut q = Q::new("x", A).bytes();
        q.truncate(12);
        q.push(bad.len() as u8);
        q.extend(bad);
        q.extend([3, b'c', b'o', b'm', 0, 0, 1, 0, 1]);
        let r = e.dns.answer(&q).await.unwrap();
        assert_eq!(rcode(&r), 3);
    }
    // IP literal as a name
    let r = e.dns.answer(&Q::new("1.2.3.4", A).bytes()).await.unwrap();
    assert_eq!(rcode(&r), 3);
    // root
    let r = e.dns.answer(&Q::new(".", A).bytes()).await.unwrap();
    assert_eq!((rcode(&r), header(&r).3), (0, 0));
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

// ---- EDNS0 / truncation / TCP ----

#[tokio::test]
async fn edns_opt_is_returned_and_dnssec_bits_are_not_echoed() {
    let e = env().await;
    let mut q = Q::new("example.com", A).edns(4096);
    q.edns = Some((4096, 0, true)); // DO set
    let r = e.dns.answer(&q.bytes()).await.unwrap();
    assert_eq!(header(&r).5, 1);
    let opt = &r[r.len() - 11..];
    assert_eq!(opt[0], 0, "root owner");
    assert_eq!(&opt[1..3], &[0, 41]);
    assert_eq!(
        u16::from_be_bytes([opt[3], opt[4]]),
        1232,
        "our payload size"
    );
    assert_eq!(
        &opt[5..9],
        &[0, 0, 0, 0],
        "no ext rcode, version 0, DO not echoed"
    );
    assert_eq!(header(&r).1 & 0x0020, 0, "AD never set");
    let p = oracle(&r);
    assert!(p.opt().is_some());
}

#[tokio::test]
async fn unsupported_edns_version_gets_badvers() {
    let e = env().await;
    let mut q = Q::new("example.com", A);
    q.edns = Some((1232, 1, false));
    let r = e.dns.answer(&q.bytes()).await.unwrap();
    assert_eq!(rcode(&r), 0, "low 4 bits");
    assert_eq!(r[r.len() - 11 + 5], 1, "extended rcode 1 => BADVERS (16)");
    assert_eq!(header(&r).3, 0);
}

fn long_name() -> String {
    let l = "a".repeat(61);
    format!("{l}.{l}.{l}.{}", "b".repeat(61))
}

#[tokio::test]
async fn udp_truncation_and_tcp_not_truncated() {
    let e = env().await;
    let name = long_name();
    let ips: Vec<_> = (1..=16).map(|i| ip(&format!("203.0.113.{i}"))).collect();
    e.engine.script_dns(&name, Some(ips));
    // no EDNS: 512 limit => TC
    let r = e.dns.answer(&Q::new(&name, A).bytes()).await.unwrap();
    let h = header(&r);
    assert_ne!(h.1 & 0x0200, 0, "TC set");
    assert_eq!((h.3, h.4), (0, 0));
    assert!(r.len() <= 512);
    assert_eq!(e.dns.stats().truncated, 1);
    // EDNS 1232 fits
    let r = e
        .dns
        .answer(&Q::new(&name, A).edns(1232).bytes())
        .await
        .unwrap();
    assert_eq!(header(&r).1 & 0x0200, 0);
    assert_eq!(header(&r).3, 16);
    assert!(r.len() <= 1232);
    // advertised 4096 is capped at 1232, advertised 100 is raised to 512
    let r = e
        .dns
        .answer(&Q::new(&name, A).edns(100).bytes())
        .await
        .unwrap();
    assert_ne!(header(&r).1 & 0x0200, 0);
    // TCP
    let r = e
        .dns
        .answer_from(
            ClientId::ANONYMOUS,
            Transport::Tcp,
            &Q::new(&name, A).bytes(),
        )
        .await
        .unwrap();
    assert_eq!((header(&r).1 & 0x0200, header(&r).3), (0, 16));
}

#[tokio::test]
async fn tcp_framing_helpers() {
    let m = Q::new("example.com", A).bytes();
    let f = wire::frame_tcp(&m).unwrap();
    assert_eq!(&f[..2], &(m.len() as u16).to_be_bytes());
    let mut buf = f[..5].to_vec();
    assert_eq!(wire::take_frame(&mut buf), Ok(None));
    buf.extend(&f[5..]);
    buf.extend(&f); // a second frame glued behind
    assert_eq!(wire::take_frame(&mut buf).unwrap().unwrap(), m);
    assert_eq!(wire::take_frame(&mut buf).unwrap().unwrap(), m);
    assert!(buf.is_empty());
    assert_eq!(wire::take_frame(&mut vec![0, 0, 1]), Err(()));
    assert!(wire::frame_tcp(&vec![0u8; 65_536]).is_none());
    // async side
    let (mut a, mut b) = tokio::io::duplex(1024);
    wire::write_frame(&mut a, &m).await.unwrap();
    assert_eq!(wire::read_frame(&mut b, 4096).await.unwrap().unwrap(), m);
    drop(a);
    assert_eq!(
        wire::read_frame(&mut b, 4096).await.unwrap(),
        None,
        "clean EOF"
    );
    let (mut a, mut b) = tokio::io::duplex(1024);
    tokio::io::AsyncWriteExt::write_all(&mut a, &[0, 0])
        .await
        .unwrap();
    assert!(
        wire::read_frame(&mut b, 4096).await.is_err(),
        "zero-length frame"
    );
    let (mut a, mut b) = tokio::io::duplex(1024);
    tokio::io::AsyncWriteExt::write_all(&mut a, &[0xFF, 0xFF])
        .await
        .unwrap();
    assert!(
        wire::read_frame(&mut b, 4096).await.is_err(),
        "over the bound"
    );
}

// ---- local names ----

#[tokio::test]
async fn local_names_never_reach_tor_and_are_reported() {
    let e = env().await;
    for n in [
        "printer",
        "nas.local",
        "x.lan",
        "a.home.arpa",
        "foo.onion",
        "a.invalid",
    ] {
        let r = e.dns.answer(&Q::new(n, A).bytes()).await.unwrap();
        assert_eq!(rcode(&r), 3, "{n}");
    }
    let r = e
        .dns
        .answer(&Q::new("1.1.168.192.in-addr.arpa", PTR).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 3);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    let hooked = e.blocked.lock().unwrap().clone();
    assert_eq!(hooked.len(), 7);
    assert_eq!(hooked[0].name, "printer");
    assert_eq!(hooked[0].reason, BlockReason::SingleLabel);
    assert_eq!(hooked[1].reason, BlockReason::PrivateSuffix);
    assert_eq!(hooked[4].reason, BlockReason::Onion);
    assert_eq!(hooked[6].reason, BlockReason::PrivateReverse);
    assert_eq!(hooked[6].qtype, PTR);
    assert_eq!(e.dns.stats().blocked_local, 7);
}

#[tokio::test]
async fn extra_suffixes_and_localhost() {
    let e = env_with(|c| {
        c.extra_blocked_suffixes = vec![".Corp.Example.".into()];
        c.ipv6 = Ipv6Policy::Route;
    })
    .await;
    let r = e
        .dns
        .answer(&Q::new("db.corp.example", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 3);
    assert_eq!(e.blocked.lock().unwrap()[0].reason, BlockReason::Configured);
    let r = e
        .dns
        .answer(&Q::new("foo.localhost", A).bytes())
        .await
        .unwrap();
    assert_eq!(answer_ips(&r)[0].0, ip("127.0.0.1"));
    let r = e
        .dns
        .answer(&Q::new("localhost", AAAA).bytes())
        .await
        .unwrap();
    assert_eq!(answer_ips(&r)[0].0, ip("::1"));
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[tokio::test]
async fn private_answers_from_an_exit_are_dropped() {
    let e = env().await;
    e.engine.script_dns(
        "evil.example",
        Some(vec![ip("192.168.1.10"), ip("127.0.0.1")]),
    );
    let r = e
        .dns
        .answer(&Q::new("evil.example", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 3);
    assert_eq!(e.dns.stats().filtered_answers, 2);
    e.engine.script_dns(
        "mixed.example",
        Some(vec![ip("10.0.0.1"), ip("203.0.113.9")]),
    );
    let r = e
        .dns
        .answer(&Q::new("mixed.example", A).bytes())
        .await
        .unwrap();
    assert_eq!(answer_ips(&r), vec![(ip("203.0.113.9"), 300)]);
}

// ---- failures fail closed ----

#[tokio::test]
async fn engine_failures_become_servfail() {
    let e = env().await;
    e.engine.set_fail_resolve(true);
    let r = e
        .dns
        .answer(&Q::new("example.com", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 2);
    assert_eq!(header(&r).3, 0);
    // engine crashed / not ready
    let e2 = env().await;
    e2.engine.stop().await.unwrap();
    let r = e2
        .dns
        .answer(&Q::new("example.com", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 2);
    // strict geo policy that cannot be met: still SERVFAIL, never a direct lookup
    let e3 = env_with(|c| {
        c.isolation = Arc::new(FixedIsolation(cirquora_engine::StreamOptions {
            isolation: cirquora_engine::IsolationKey("k".into()),
            geo: GeoPolicy {
                allow: vec![CountryCode::new("JP").unwrap()],
                exclude: vec![],
                strict: true,
            },
        }));
    })
    .await;
    let r = e3
        .dns
        .answer(&Q::new("example.com", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 2);
    assert_eq!(e3.dns.stats().servfail, 1);
}

#[tokio::test(start_paused = true)]
async fn lookup_timeout_is_servfail() {
    let e = env_with(|c| c.resolve_timeout = Duration::from_secs(2)).await;
    e.engine.set_resolve_delay(Duration::from_secs(60));
    let r = e
        .dns
        .answer(&Q::new("slow.example", A).bytes())
        .await
        .unwrap();
    assert_eq!(rcode(&r), 2);
    assert_eq!(e.dns.inflight_len(), 0);
}

// ---- cache ----

#[tokio::test(start_paused = true)]
async fn cache_serves_remaining_ttl_and_expires() {
    let e = env().await;
    let q = Q::new("example.com", A).bytes();
    let ttl0 = answer_ips(&e.dns.answer(&q).await.unwrap())[0].1;
    assert_eq!(ttl0, 300);
    tokio::time::advance(Duration::from_secs(100)).await;
    let ttl1 = answer_ips(&e.dns.answer(&q).await.unwrap())[0].1;
    assert_eq!(ttl1, 200, "remaining lifetime, not the original");
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert_eq!(e.dns.stats().cache_hits, 1);
    tokio::time::advance(Duration::from_secs(201)).await;
    let ttl2 = answer_ips(&e.dns.answer(&q).await.unwrap())[0].1;
    assert_eq!(ttl2, 300);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn negative_answers_are_cached_and_failures_only_briefly() {
    let e = env().await;
    e.engine.script_dns("nope.example", None);
    let q = Q::new("nope.example", A).bytes();
    assert_eq!(rcode(&e.dns.answer(&q).await.unwrap()), 3);
    assert_eq!(rcode(&e.dns.answer(&q).await.unwrap()), 3);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    tokio::time::advance(Duration::from_secs(61)).await;
    assert_eq!(rcode(&e.dns.answer(&q).await.unwrap()), 3);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        2
    );

    e.engine.set_fail_resolve(true);
    let f = Q::new("flaky.example", A).bytes();
    assert_eq!(rcode(&e.dns.answer(&f).await.unwrap()), 2);
    assert_eq!(rcode(&e.dns.answer(&f).await.unwrap()), 2);
    let n = e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(n, 3, "second SERVFAIL came from the failure cache");
    e.engine.set_fail_resolve(false);
    tokio::time::advance(Duration::from_secs(6)).await;
    assert_eq!(
        rcode(&e.dns.answer(&f).await.unwrap()),
        0,
        "recovers after failure_ttl"
    );
}

#[tokio::test(start_paused = true)]
async fn ttl_is_clamped_to_30s_and_1h() {
    let lo = env_with(|c| {
        c.positive_ttl = Duration::from_secs(1);
        c.negative_ttl = Duration::ZERO;
    })
    .await;
    let r = lo
        .dns
        .answer(&Q::new("example.com", A).bytes())
        .await
        .unwrap();
    assert_eq!(answer_ips(&r)[0].1, 30);
    let hi = env_with(|c| c.positive_ttl = Duration::from_secs(86_400 * 7)).await;
    let r = hi
        .dns
        .answer(&Q::new("example.com", A).bytes())
        .await
        .unwrap();
    assert_eq!(answer_ips(&r)[0].1, 3600);
}

#[tokio::test]
async fn cache_is_bounded() {
    let e = env_with(|c| {
        c.cache_entries = 8;
        c.rate_per_sec = 10_000;
        c.rate_burst = 10_000;
    })
    .await;
    for i in 0..200 {
        let r = e
            .dns
            .answer(&Q::new(&format!("h{i}.example.com"), A).bytes())
            .await
            .unwrap();
        assert_eq!(rcode(&r), 0);
        assert!(e.dns.cache_len() <= 8);
    }
    assert_eq!(e.dns.inflight_len(), 0);
    assert_eq!(e.dns.cache_len(), 8);
}

#[tokio::test]
async fn cache_is_per_isolation_key() {
    struct PerClient;
    impl IsolationProvider for PerClient {
        fn options(&self, c: ClientId, _: &str) -> cirquora_engine::StreamOptions {
            opts(&format!("lane-{}", c.0))
        }
    }
    let e = env_with(|c| c.isolation = Arc::new(PerClient)).await;
    let q = Q::new("example.com", A).bytes();
    for c in [1u64, 2, 1, 2] {
        e.dns
            .answer_from(ClientId(c), Transport::Udp, &q)
            .await
            .unwrap();
    }
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "one lookup per lane, shared cache entries only within a lane"
    );
}

// ---- coalescing, concurrency, rate limit ----

#[tokio::test(start_paused = true)]
async fn identical_inflight_lookups_are_coalesced() {
    let e = env().await;
    e.engine.set_resolve_delay(Duration::from_millis(200));
    let q = Q::new("example.com", A).bytes();
    let mut hs = vec![];
    for _ in 0..20 {
        let dns = e.dns.clone();
        let q = q.clone();
        hs.push(tokio::spawn(async move { dns.answer(&q).await.unwrap() }));
    }
    for h in hs {
        assert_eq!(rcode(&h.await.unwrap()), 0);
    }
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    let s = e.dns.stats();
    assert_eq!((s.engine_resolves, s.coalesced), (1, 19));
    assert_eq!(e.dns.inflight_len(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_first_caller_does_not_strand_the_others() {
    let e = env().await;
    e.engine.set_resolve_delay(Duration::from_millis(200));
    let q = Q::new("example.com", A).bytes();
    let dns = e.dns.clone();
    let q2 = q.clone();
    let first = tokio::spawn(async move { dns.answer(&q2).await });
    tokio::time::advance(Duration::from_millis(10)).await;
    let dns = e.dns.clone();
    let q3 = q.clone();
    let second = tokio::spawn(async move { dns.answer(&q3).await.unwrap() });
    tokio::time::advance(Duration::from_millis(10)).await;
    first.abort();
    assert_eq!(rcode(&second.await.unwrap()), 0);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn concurrency_is_bounded_excess_gets_servfail() {
    let e = env_with(|c| {
        c.max_inflight = 2;
        c.rate_burst = 1000;
        c.rate_per_sec = 1000;
    })
    .await;
    e.engine.set_resolve_delay(Duration::from_millis(100));
    let mut hs = vec![];
    for i in 0..5 {
        let dns = e.dns.clone();
        let q = Q::new(&format!("h{i}.example.com"), A).bytes();
        hs.push(tokio::spawn(async move { dns.answer(&q).await.unwrap() }));
    }
    let mut rc: Vec<u16> = vec![];
    for h in hs {
        rc.push(rcode(&h.await.unwrap()));
    }
    rc.sort();
    assert_eq!(rc, vec![0, 0, 2, 2, 2]);
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    assert_eq!(e.dns.stats().busy, 3);
}

#[tokio::test(start_paused = true)]
async fn per_client_rate_limit_refills_and_isolates_clients() {
    let e = env_with(|c| {
        c.rate_per_sec = 2;
        c.rate_burst = 3;
        c.max_clients = 4;
    })
    .await;
    let q = Q::new("example.com", A).bytes();
    let ask = |c: u64| {
        let dns = e.dns.clone();
        let q = q.clone();
        async move {
            rcode(
                &dns.answer_from(ClientId(c), Transport::Udp, &q)
                    .await
                    .unwrap(),
            )
        }
    };
    assert_eq!([ask(1).await, ask(1).await, ask(1).await], [0, 0, 0]);
    assert_eq!(ask(1).await, 5, "REFUSED when over the burst");
    assert_eq!(ask(2).await, 0, "other clients unaffected");
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(ask(1).await, 0, "refilled");
    assert_eq!(e.dns.stats().rate_limited, 1);
    // the client table is bounded: flooding with new ids cannot grow it past max_clients,
    // and once it is full of active clients new ones are refused (fail closed)
    for c in 10..14 {
        let _ = ask(c).await;
    }
    assert_eq!(ask(99).await, 5);
}

#[test]
fn config_validation() {
    let bad = |f: &dyn Fn(&mut DnsConfig)| {
        let mut c = DnsConfig::new(Arc::new(FixedIsolation(opts("k"))));
        f(&mut c);
        DnsService::new(Arc::new(noptr::Bare), c).is_err()
    };
    assert!(bad(&|c| c.cache_entries = 0));
    assert!(bad(&|c| c.max_inflight = 0));
    assert!(bad(&|c| c.rate_per_sec = 0));
    assert!(bad(&|c| c.max_clients = 0));
    assert!(bad(&|c| c.resolve_timeout = Duration::ZERO));
    assert!(!bad(&|_| {}));
}
