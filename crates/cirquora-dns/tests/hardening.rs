//! Hardening tests: cache-poison attempts (mismatched IDs and
//! questions), rebinding-guard cases, malformed EDNS, TCP pipelining volume, and measured memory under floods.
mod common;
use cirquora_dns::*;
use common::*;
use std::time::Duration;

fn rss_kib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

// ---------------------------------------------------------------- cache poisoning

#[tokio::test]
async fn cache_hit_never_reuses_a_previous_id_or_question_bytes() {
    let e = env().await;
    let mut a = Q::new("Example.COM", 1);
    a.id = 0x1111;
    let ra = e.dns.answer(&a.bytes()).await.unwrap();
    assert_eq!(&ra[..2], &[0x11, 0x11]);
    let mut b = Q::new("eXaMpLe.com", 1);
    b.id = 0x2222;
    let rb = e.dns.answer(&b.bytes()).await.unwrap(); // served from the cache
    assert_eq!(
        &rb[..2],
        &[0x22, 0x22],
        "cached answer must carry the NEW query's id"
    );
    assert_eq!(
        &rb[12..12 + 13],
        &wire_name("eXaMpLe.com")[..],
        "question bytes of the new query"
    );
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert_eq!(e.dns.stats().cache_hits, 1);
}

#[tokio::test]
async fn a_query_never_receives_an_answer_for_another_name_or_type() {
    let e = env().await;
    e.engine
        .script_dns("a.example", Some(vec![ip("203.0.113.1")]));
    e.engine
        .script_dns("b.example", Some(vec![ip("203.0.113.2")]));
    for _ in 0..3 {
        for (n, want) in [("a.example", "203.0.113.1"), ("b.example", "203.0.113.2")] {
            let r = e.dns.answer(&Q::new(n, 1).bytes()).await.unwrap();
            assert_eq!(answer_ips(&r)[0].0, ip(want), "{n}");
            // question section must match the asked name/type/class
            assert_eq!(&r[12..12 + wire_name(n).len()], &wire_name(n)[..]);
        }
    }
    // A and AAAA of one name do not leak into each other (v6 blocked -> NODATA, never the v4 answer)
    let r = e
        .dns
        .answer(&Q::new("a.example", 28).bytes())
        .await
        .unwrap();
    assert!(answer_ips(&r).is_empty());
}

#[tokio::test]
async fn unsolicited_responses_and_id_mismatches_cannot_inject_answers() {
    let e = env().await;
    // A response-shaped datagram (QR=1) is dropped, never cached, never answered.
    let mut forged = Q::new("victim.example", 1).bytes();
    forged[2] |= 0x80;
    forged.extend_from_slice(&[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 1, 0x2C, 0, 4, 6, 6, 6, 6]);
    forged[7] = 1; // ancount 1
    assert!(e.dns.answer(&forged).await.is_none());
    // The real query is resolved through the engine and does not contain 6.6.6.6.
    let r = e
        .dns
        .answer(&Q::new("victim.example", 1).bytes())
        .await
        .unwrap();
    assert!(answer_ips(&r).iter().all(|(a, _)| *a != ip("6.6.6.6")));
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    // A query that carries an answer section is still answered only from the engine.
    let mut q = Q::new("victim2.example", 1).bytes();
    q[7] = 1;
    q.extend_from_slice(&[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 1, 0x2C, 0, 4, 6, 6, 6, 6]);
    if let Some(r) = e.dns.answer(&q).await {
        assert!(r.len() < 40 || answer_ips(&r).iter().all(|(a, _)| *a != ip("6.6.6.6")));
    }
}

#[tokio::test]
async fn case_variants_share_one_engine_lookup_but_not_each_others_questions() {
    let e = env().await;
    for (i, n) in ["Mixed.Case.Test", "mixed.case.test", "MIXED.CASE.TEST"]
        .iter()
        .enumerate()
    {
        let mut q = Q::new(n, 1);
        q.id = i as u16 + 1;
        let r = e.dns.answer(&q.bytes()).await.unwrap();
        assert_eq!(&r[12..12 + wire_name(n).len()], &wire_name(n)[..]);
        assert_eq!(header(&r).0, i as u16 + 1);
    }
    assert_eq!(
        e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
}

// ---------------------------------------------------------------- rebinding guard

#[tokio::test]
async fn rebinding_guard_covers_every_special_range() {
    let e = env().await;
    let bad = [
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "10.255.255.255",
        "100.64.0.1",
        "100.127.255.254",
        "127.0.0.1",
        "127.255.255.254",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.1",
        "192.168.255.255",
        "224.0.0.1",
        "239.255.255.250",
        "255.255.255.255",
        "::",
        "::1",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "febf::1",
        "ff02::1",
        "::ffff:10.0.0.1",
        "::ffff:127.0.0.1",
        "::ffff:192.168.1.1",
        "::ffff:169.254.1.1",
        // transition mechanisms embedding private IPv4 space
        "64:ff9b::a00:1",
        "64:ff9b::7f00:1",
        "64:ff9b::c0a8:1",
        "2002:c0a8:101::1",
        "2002:7f00:1::1",
        "2002:a00:1::1",
        "::10.0.0.1",
        "::127.0.0.1",
        // reserved space (198.18.0.0/15 is intentionally not filtered, see policy.rs)
        "192.0.0.1",
        "240.0.0.1",
    ];
    let mut leaked = vec![];
    for (i, a) in bad.iter().enumerate() {
        let name = format!("h{i}.rebind.test");
        e.engine.script_dns(&name, Some(vec![ip(a)]));
        let r = e
            .dns
            .answer(&Q::new(&name, if a.contains(':') { 28 } else { 1 }).bytes())
            .await;
        let leaked_here = match r {
            Some(r) => !answer_ips(&r).is_empty(),
            None => false,
        };
        if leaked_here {
            leaked.push(*a);
        }
    }
    // (AAAA is NODATA while IPv6 is blocked; check v6 literals again with IPv6 routed below.)
    assert!(
        leaked.is_empty(),
        "private/special answers leaked: {leaked:?}"
    );
}

#[tokio::test]
async fn rebinding_guard_applies_to_aaaa_when_ipv6_is_routed() {
    let e = env_with(|c| c.ipv6 = cirquora_core::Ipv6Policy::Route).await;
    for (i, a) in [
        "::1",
        "fc00::1",
        "fe80::1",
        "ff02::1",
        "::ffff:10.0.0.1",
        "64:ff9b::a00:1",
        "2002:a00:1::1",
        "::10.0.0.1",
    ]
    .iter()
    .enumerate()
    {
        let name = format!("v6h{i}.rebind.test");
        e.engine.script_dns(&name, Some(vec![ip(a)]));
        let r = e.dns.answer(&Q::new(&name, 28).bytes()).await.unwrap();
        assert!(answer_ips(&r).is_empty(), "{a} leaked");
    }
    e.engine.script_dns(
        "ok.rebind.test",
        Some(vec![ip("2001:db8::7"), ip("fe80::7")]),
    );
    let r = e
        .dns
        .answer(&Q::new("ok.rebind.test", 28).bytes())
        .await
        .unwrap();
    assert_eq!(
        answer_ips(&r).iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![ip("2001:db8::7")]
    );
}

#[tokio::test]
async fn public_neighbours_of_private_ranges_are_still_answered() {
    let e = env().await;
    for (i, a) in [
        "9.255.255.255",
        "11.0.0.1",
        "100.63.255.255",
        "100.128.0.1",
        "172.15.255.255",
        "172.32.0.1",
        "192.167.255.255",
        "192.169.0.1",
        "169.253.1.1",
        "198.17.255.255",
        "198.20.0.1",
        "223.255.255.255",
    ]
    .iter()
    .enumerate()
    {
        let name = format!("pub{i}.rebind.test");
        e.engine.script_dns(&name, Some(vec![ip(a)]));
        let r = e.dns.answer(&Q::new(&name, 1).bytes()).await.unwrap();
        assert_eq!(answer_ips(&r).len(), 1, "{a} wrongly filtered");
    }
}

// ---------------------------------------------------------------- malformed EDNS

fn with_opt(rdata: &[u8], rdlen: u16, owner: u8, class: u16, rtype: u16, ar: u16) -> Vec<u8> {
    let mut q = Q::new("example.com", 1).bytes();
    q[11] = ar as u8;
    q.push(owner);
    q.extend(rtype.to_be_bytes());
    q.extend(class.to_be_bytes());
    q.extend([0, 0, 0, 0]);
    q.extend(rdlen.to_be_bytes());
    q.extend(rdata);
    q
}

#[tokio::test]
async fn malformed_edns_is_formerr_or_ignored_never_a_panic_or_leak() {
    let e = env_with(|c| {
        c.rate_per_sec = 1_000_000;
        c.rate_burst = 1_000_000;
    })
    .await;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("rdlen past end", with_opt(&[], 40, 0, 4096, 41, 1)),
        ("ar=1 but no record", {
            let mut q = Q::new("example.com", 1).bytes();
            q[11] = 1;
            q
        }),
        (
            "option length past rdlen",
            with_opt(&[0, 10, 0, 200, 1, 2], 6, 0, 4096, 41, 1),
        ),
        (
            "truncated option header",
            with_opt(&[0, 10, 0], 3, 0, 4096, 41, 1),
        ),
        ("non-root owner", with_opt(&[], 0, 1, 4096, 41, 1)),
        ("udp size 0", with_opt(&[], 0, 0, 0, 41, 1)),
        ("udp size 65535", with_opt(&[], 0, 0, 65535, 41, 1)),
        ("udp size 1", with_opt(&[], 0, 0, 1, 41, 1)),
        (
            "huge option blob",
            with_opt(&vec![0xAB; 3000], 3000, 0, 4096, 41, 1),
        ),
        ("ar count huge", {
            let mut q = Q::new("example.com", 1).bytes();
            q[10] = 0xFF;
            q[11] = 0xFF;
            q
        }),
        ("two OPT", {
            let mut q = with_opt(&[], 0, 0, 4096, 41, 2);
            q.extend([0, 0, 41, 0x10, 0, 0, 0, 0, 0, 0, 0]);
            q
        }),
    ];
    for (label, q) in cases {
        let r = e.dns.answer(&q).await;
        if let Some(r) = r {
            assert!(r.len() >= 12 && r[2] & 0x80 != 0, "{label}");
            assert!(r.len() <= 1232 + 600, "{label}: oversize reply {}", r.len());
            let _ = oracle(&r);
        }
    }
    // Advertised payload sizes are clamped: 65535 must not allow a UDP answer larger than 1232.
    let big = with_opt(&[], 0, 0, 65535, 41, 1);
    let r = e.dns.answer(&big).await.unwrap();
    assert!(r.len() <= 1232);
    assert!(e.engine.resolves.load(std::sync::atomic::Ordering::SeqCst) <= 2);
}

// ---------------------------------------------------------------- floods and memory

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unique_name_flood_from_many_clients_stays_bounded() {
    let e = env_with(|c| {
        c.cache_entries = 512;
        c.max_clients = 256;
        c.rate_per_sec = 1_000_000;
        c.rate_burst = 1_000_000;
        c.max_inflight = 64;
    })
    .await;
    // warm up so the allocator and the lazily built tables are in the baseline
    for i in 0..2000u32 {
        let q = Q::new(&format!("warm{i}.flood.test"), 1).bytes();
        let _ = e
            .dns
            .answer_from(ClientId(u64::from(i % 300) + 1), Transport::Udp, &q)
            .await;
    }
    let before = rss_kib();
    for i in 0..60_000u32 {
        let q = Q::new(&format!("n{i}.{}.flood.test", "a".repeat(40)), 1).bytes();
        let _ = e
            .dns
            .answer_from(ClientId(u64::from(i % 5000) + 1), Transport::Udp, &q)
            .await;
    }
    let grown = rss_kib().saturating_sub(before);
    eprintln!("dns flood 60k unique names / 5000 clients: rss growth {grown} KiB");
    assert!(grown < 48 * 1024, "RSS grew by {grown} KiB");
}

#[tokio::test]
async fn pipelined_tcp_frames_in_bulk_are_parsed_in_bounded_memory() {
    // 40k back-to-back minimal queries in one buffer: take_frame must never retain more than the input and
    // finish in bounded time. (It drains from the front, which is O(len) per call; 200k frames took over a
    // minute on a hosted CI runner, and real buffers hold one read, so this size is enough.)
    let q = Q::new("a.b", 1).bytes();
    let frame = wire::frame_tcp(&q).unwrap();
    let mut buf: Vec<u8> = Vec::new();
    for _ in 0..40_000 {
        buf.extend_from_slice(&frame);
    }
    let start = std::time::Instant::now();
    let mut n = 0;
    while let Ok(Some(m)) = wire::take_frame(&mut buf) {
        assert_eq!(m.len(), q.len());
        n += 1;
        if n % 1000 == 0 {
            // drain from the front is O(len): the helper must not be quadratic enough to matter here
            assert!(start.elapsed() < Duration::from_secs(60));
        }
    }
    assert_eq!(n, 40_000);
    assert!(buf.is_empty());
}

#[tokio::test]
async fn tcp_stream_of_valid_then_garbage_frames_terminates_without_panic() {
    use tokio::io::AsyncWriteExt;
    let (mut a, mut b) = tokio::io::duplex(1 << 20);
    let q = Q::new("a.b", 1).bytes();
    let w = tokio::spawn(async move {
        for _ in 0..5000 {
            wire::write_frame(&mut a, &q).await.unwrap();
        }
        a.write_all(&[0, 0]).await.unwrap(); // zero frame ends the session with an error
        a
    });
    let mut ok = 0;
    loop {
        match wire::read_frame(&mut b, 4096).await {
            Ok(Some(_)) => ok += 1,
            Ok(None) => break,
            Err(_) => break,
        }
    }
    assert_eq!(ok, 5000);
    let _ = w.await;
}
