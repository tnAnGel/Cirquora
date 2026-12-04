mod common;
use cirquora_dns::*;
use common::*;
use proptest::prelude::*;

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Arbitrary bytes: never panics; any reply is a plausible response (QR set, >= 12 bytes).
    #[test]
    fn arbitrary_bytes_never_panic(data in proptest::collection::vec(any::<u8>(), 0..600)) {
        let _ = wire::parse_query(&data);
        let r = rt().block_on(async {
            let e = env_with(|c| { c.rate_per_sec = 1_000_000; c.rate_burst = 1_000_000; }).await;
            e.dns.answer(&data).await
        });
        if let Some(r) = r {
            prop_assert!(r.len() >= 12);
            prop_assert!(r[2] & 0x80 != 0);
            prop_assert!(r.len() <= 65_535);
        }
    }

    /// A valid query with a few random byte flips / truncations: same guarantees.
    #[test]
    fn mutated_queries_never_panic(
        flips in proptest::collection::vec((0usize..64, any::<u8>()), 0..6),
        cut in 0usize..80,
        edns in any::<bool>(),
        qtype in any::<u16>(),
    ) {
        let mut q = Q::new("www.example.com", qtype);
        if edns { q = q.edns(1232); }
        let mut b = q.bytes();
        for (i, v) in flips { if let Some(x) = b.get_mut(i) { *x = v; } }
        b.truncate(b.len().saturating_sub(cut % 20));
        let r = rt().block_on(async {
            let e = env().await;
            e.dns.answer(&b).await
        });
        if let Some(r) = r {
            prop_assert!(r.len() >= 12 && r[2] & 0x80 != 0);
            // (the independent parser is not used here: it rejects unassigned QTYPEs by design,
            // see the wire module docs; well-formedness is asserted in the next property)
        }
    }

    /// Well-formed queries for arbitrary LDH names always yield a well-formed, id-matching response.
    #[test]
    fn valid_queries_get_wellformed_answers(
        labels in proptest::collection::vec("[a-z0-9_-]{1,20}", 1..5),
        qtype in prop::sample::select(vec![1u16, 28, 12, 15, 16, 65, 255]),
        id in any::<u16>(),
    ) {
        let name = labels.join(".");
        let mut q = Q::new(&name, qtype);
        q.id = id;
        let r = rt().block_on(async {
            let e = env().await;
            e.dns.answer(&q.bytes()).await
        }).expect("a valid query always gets a reply");
        prop_assert_eq!(header(&r).0, id);
        prop_assert!(simple_dns::Packet::parse(&r).is_ok());
    }

    #[test]
    fn tcp_deframer_never_panics(data in proptest::collection::vec(any::<u8>(), 0..300)) {
        let mut buf = data;
        while let Ok(Some(m)) = wire::take_frame(&mut buf) {
            prop_assert!(!m.is_empty());
        }
    }
}
