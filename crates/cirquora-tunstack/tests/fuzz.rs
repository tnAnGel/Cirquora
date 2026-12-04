mod common;

use std::sync::Arc;
use std::time::Duration;

use cirquora_core::Ipv6Policy;
use cirquora_tunstack::packet::classify;
use cirquora_tunstack::{StackLimits, TunDevice};
use common::*;
use proptest::prelude::*;
use smoltcp::wire::TcpControl;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        tcp_syn(sa("198.18.0.2:5000"), sa("1.2.3.4:80")),
        tcp_syn(sa("[fd00:c1c::2]:5000"), sa("[2001:db8::1]:80")),
        udp(
            sa("198.18.0.2:5000"),
            sa("8.8.8.8:53"),
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        ),
        udp(sa("198.18.0.2:5000"), sa("8.8.8.8:443"), b"quic"),
        icmp_echo("198.18.0.2".parse().unwrap(), "1.1.1.1".parse().unwrap()),
    ]
}

fn mutate(mut p: Vec<u8>, flips: Vec<(usize, u8)>, cut: Option<usize>) -> Vec<u8> {
    for (i, v) in flips {
        if !p.is_empty() {
            let n = p.len();
            p[i % n] ^= v;
        }
    }
    if let Some(c) = cut {
        let n = p.len();
        p.truncate(c % (n + 1));
    }
    p
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    #[test]
    fn classify_never_panics_on_random_bytes(data in proptest::collection::vec(any::<u8>(), 0..2100)) {
        for pol in [Ipv6Policy::Block, Ipv6Policy::Route] {
            let _ = classify(&data, pol);
        }
    }

    #[test]
    fn classify_never_panics_on_mutated_packets(
        which in 0usize..5,
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..12),
        cut in proptest::option::of(any::<usize>()),
        version in proptest::option::of(4u8..=6),
    ) {
        let mut p = mutate(seeds()[which].clone(), flips, cut);
        if let (Some(v), Some(b)) = (version, p.first_mut()) {
            *b = (*b & 0x0f) | (v << 4);
        }
        for pol in [Ipv6Policy::Block, Ipv6Policy::Route] {
            let _ = classify(&p, pol);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    /// A running stack fed with garbage stays alive, keeps its bounds, and still serves a normal flow afterwards.
    #[test]
    fn stack_survives_garbage(
        pkts in proptest::collection::vec(
            (0usize..5, proptest::collection::vec((any::<usize>(), any::<u8>()), 0..8), proptest::option::of(any::<usize>()),
             proptest::option::of(proptest::collection::vec(any::<u8>(), 0..200))), 50..300),
        route6 in any::<bool>(),
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        rt.block_on(async move {
            let limits = StackLimits {
                max_flows: 32, max_half_open: 8, tcp_rx_buf: 8192, tcp_tx_buf: 8192,
                ipv6: if route6 { Ipv6Policy::Route } else { Ipv6Policy::Block },
                handshake_timeout: Duration::from_secs(1),
                ..StackLimits::default()
            };
            let (rig, mut raw) = start_raw(Arc::new(Echo), limits);
            let sd = seeds();
            for (which, flips, cut, rnd) in pkts {
                let p = match rnd { Some(r) => r, None => mutate(sd[which].clone(), flips, cut) };
                raw.write_packet(&p).await.unwrap();
            }
            // drain whatever the stack answered so the pair never blocks
            let mut buf = vec![0u8; 2048];
            while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(200), raw.read_packet(&mut buf)).await {
                if n == 0 { break; }
            }
            assert!(!rig.task.is_finished(), "stack task died");
            let st = rig.stats();
            assert!(st.flows_active <= 32, "{st:?}");
            // And it must still work: a real TCP flow through a host on a fresh stack-attached pair is not possible on the
            // same raw end, so check liveness with a DNS query.
            let q = [9u8, 9, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1];
            raw.write_packet(&udp(sa("198.18.0.2:41000"), sa("8.8.4.4:53"), &q)).await.unwrap();
            let mut ok = false;
            while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(2), raw.read_packet(&mut buf)).await {
                if n > 28 && buf[28] == 9 && buf[29] == 9 { ok = true; break; }
            }
            assert!(ok, "stack stopped answering after garbage: {:?}", rig.stats());
            rig.cancel.cancel();
        });
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Valid-checksum TCP segments with random flags/seq/ack against live flows: exercises smoltcp's state
    /// machine (not just our pre-filter). The stack must not panic, stay bounded and stay responsive.
    #[test]
    fn stack_survives_random_valid_tcp(
        segs in proptest::collection::vec(
            (0u16..4, 0u8..5, any::<i32>(), proptest::option::of(any::<i32>()), proptest::collection::vec(any::<u8>(), 0..300)), 50..400),
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        rt.block_on(async move {
            let limits = StackLimits { max_flows: 16, max_half_open: 8, tcp_rx_buf: 8192, tcp_tx_buf: 8192,
                handshake_timeout: Duration::from_secs(1), ..StackLimits::default() };
            let (rig, mut raw) = start_raw(Arc::new(Echo), limits);
            for i in 0..4u16 {
                raw.write_packet(&tcp_syn(sa(&format!("198.18.0.2:{}", 6000 + i)), sa("1.2.3.4:80"))).await.unwrap();
            }
            for (flow, ctl, seq, ack, payload) in segs {
                let control = [TcpControl::None, TcpControl::Psh, TcpControl::Syn, TcpControl::Fin, TcpControl::Rst][ctl as usize];
                let p = tcp_seg(sa(&format!("198.18.0.2:{}", 6000 + flow)), sa("1.2.3.4:80"), control, seq, ack, &payload);
                raw.write_packet(&p).await.unwrap();
            }
            let mut buf = vec![0u8; 2048];
            while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(200), raw.read_packet(&mut buf)).await {
                if n == 0 { break; }
            }
            assert!(!rig.task.is_finished(), "stack task died");
            assert!(rig.stats().flows_active <= 16);
            let q = [7u8, 7, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1];
            raw.write_packet(&udp(sa("198.18.0.2:41000"), sa("8.8.4.4:53"), &q)).await.unwrap();
            let mut ok = false;
            while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(2), raw.read_packet(&mut buf)).await {
                if n > 28 && buf[28] == 7 && buf[29] == 7 { ok = true; break; }
            }
            assert!(ok, "stack unresponsive after random TCP: {:?}", rig.stats());
            rig.cancel.cancel();
        });
    }
}
