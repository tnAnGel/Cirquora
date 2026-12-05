mod common;

use cirquora_core::{ProtectionState, SystemState};
use cirquora_engine::TargetAddr;
use cirquora_netd::Posture;
use cirquora_system::SystemEvent;
use cirquora_tunstack::testkit::ClientHost;
use cirquora_tunstack::TunDevice;
use common::*;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn roundtrip(host: &ClientHost, dst: SocketAddr, data: &[u8]) -> Vec<u8> {
    let s = host.connect(dst).await.expect("tcp connect");
    let (mut r, mut w) = tokio::io::split(s);
    let d = data.to_vec();
    let wr = tokio::spawn(async move {
        w.write_all(&d).await.unwrap();
        w.shutdown().await.unwrap();
        w
    });
    let mut got = vec![];
    tokio::time::timeout(Duration::from_secs(20), r.read_to_end(&mut got))
        .await
        .expect("echo timed out")
        .expect("read");
    let _ = wr.await;
    got
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_pipeline_bytes_are_echoed_through_lanes() {
    let rig = Rig::new(true);
    rig.up().await;
    let st = rig.ctl.status();
    assert_eq!(st.state, SystemState::Connected);
    assert_eq!(
        st.protection,
        ProtectionState::Armed,
        "measured, not assumed"
    );
    assert_eq!(st.lanes_alive, 8);
    assert_eq!(rig.mock.state().fw, Posture::Armed);

    let peer = rig
        .tun
        .next_peer(Duration::from_secs(5))
        .await
        .expect("tun peer");
    let host = ClientHost::start(peer, 64 * 1024);

    // 1 MiB through a real lane (MockEngine echo upstream), unknown name -> connected by IP.
    let data: Vec<u8> = (0..1_000_000u32).map(|i| (i * 7 + 3) as u8).collect();
    let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
    let got = roundtrip(&host, dst, &data).await;
    assert!(got == data, "payload corrupted");
    assert!(rig.tor.targets().contains(&TargetAddr::Ip(dst)));
    let f = rig.ctl.flow_stats();
    assert_eq!((f.accepted, f.by_ip), (1, 1), "{f:?}");
    let st = rig.ctl.status();
    assert!(
        st.bytes_out >= 1_000_000 && st.bytes_in >= 1_000_000,
        "{st:?}"
    );
    assert!(rig.mock.leaks().is_empty());
    assert_legal_chain(&rig.ev());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connects_by_name_when_dns_recorded_it() {
    let rig = Rig::new(true);
    rig.up().await;
    let peer = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let host = ClientHost::start(peer, 64 * 1024);
    // What the DNS handler records after answering `example.com` (see dns_through_the_tunnel for the wiring).
    let ip: Ipv4Addr = "93.184.216.34".parse().unwrap();
    rig.ctl.names().record(ip.into(), "example.com");
    let got = roundtrip(&host, SocketAddr::new(ip.into(), 443), b"hello by name").await;
    assert_eq!(got, b"hello by name");
    assert!(
        rig.tor
            .targets()
            .contains(&TargetAddr::Domain("example.com".into(), 443)),
        "the exit must resolve the name: {:?}",
        rig.tor.targets()
    );
    assert_eq!(rig.ctl.flow_stats().by_name, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dns_through_the_tunnel_resolves_via_tor_records_names_and_counts_udp() {
    let rig = Rig::new(true);
    rig.up().await;
    let mut raw = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    rig.tor
        .fault
        .inner
        .script_dns("example.com", Some(vec!["93.184.216.34".parse().unwrap()]));
    let me = SocketAddrV4::new(Ipv4Addr::new(198, 18, 0, 2), 40000);
    // DNS to an arbitrary resolver address is intercepted and answered locally.
    let q = dns_query("example.com", 0x4242, 1);
    raw.write_packet(&udp_packet(
        me,
        SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), 53),
        &q,
    ))
    .await
    .unwrap();
    let mut buf = vec![0u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(5), raw.read_packet(&mut buf))
        .await
        .expect("no DNS reply")
        .unwrap();
    let (from, to, payload) = parse_udp(&buf[..n]).expect("udp reply");
    assert_eq!(from.port(), 53);
    assert_eq!(to, me);
    assert_eq!(&payload[..2], &[0x42, 0x42]);
    assert!(
        payload.windows(4).any(|w| w == [93, 184, 216, 34]),
        "answer carries the IP"
    );
    assert_eq!(
        rig.ctl
            .names()
            .lookup("93.184.216.34".parse().unwrap())
            .as_deref(),
        Some("example.com"),
        "answered A record fed the reverse map"
    );
    assert!(
        rig.tor
            .fault
            .inner
            .resolves
            .load(std::sync::atomic::Ordering::SeqCst)
            >= 1
    );

    // Non-DNS UDP (QUIC-like) is dropped and counted; status exposes the counter.
    for p in [443u16, 3478, 5353, 123] {
        raw.write_packet(&udp_packet(
            me,
            SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), p),
            b"quic",
        ))
        .await
        .unwrap();
    }
    let st = rig
        .ctl
        .wait_for(Duration::from_secs(5), |s| s.blocked_udp_packets >= 4)
        .await
        .expect("blocked udp counter");
    assert!(st.blocked_udp_packets >= 4);
    assert!(rig.mock.leaks().is_empty());
}

/// Asserts that nothing is carried to `dst`. Depending on timing the reset arrives before the client's local
/// handshake finishes (`connect` fails with refused/reset) or right after it (the read fails or ends).
async fn assert_flow_refused(host: &ClientHost, dst: std::net::SocketAddr) {
    match host.connect(dst).await {
        Err(e) => assert!(
            matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::ConnectionReset
            ),
            "unexpected connect error: {e:?}"
        ),
        Ok(s) => {
            let (mut r, _w) = tokio::io::split(s);
            let mut b = [0u8; 1];
            let res = tokio::time::timeout(Duration::from_secs(5), r.read(&mut b))
                .await
                .unwrap();
            assert!(
                res.is_err() || res.unwrap() == 0,
                "flow must be reset/closed"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn private_destinations_are_never_carried() {
    let rig = Rig::new(true);
    rig.up().await;
    let peer = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let host = ClientHost::start(peer, 16 * 1024);
    // No direct fallback and no Tor for LAN addresses: the flow is refused.
    assert_flow_refused(&host, "192.168.1.10:80".parse().unwrap()).await;
    assert!(rig.ctl.flow_stats().refused_lan >= 1);
    assert!(rig
        .tor
        .targets()
        .iter()
        .all(|t| !format!("{t}").contains("192.168")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lanes_die_degraded_then_blocked_then_recovery_with_hysteresis() {
    let rig = Rig::new(true);
    rig.up().await;
    assert_eq!(
        rig.ops("unblock"),
        1,
        "the first unblock happened on connect"
    );

    // 3 of 8 lanes die for good -> Degraded, still carrying.
    rig.block_lanes(3);
    let st = rig
        .wait_state(10, |s| {
            matches!(
                s,
                SystemState::Degraded {
                    lanes_up: 5,
                    lanes_total: 8
                }
            )
        })
        .await;
    assert_eq!(st.protection, ProtectionState::Armed);
    assert_eq!(rig.mock.state().fw, Posture::Armed, "still permitted");

    // Everything dies -> Blocked, helper `block` called, protection Blocking{since}.
    rig.block_lanes(8);
    // The state flips to Blocked a moment before the protection does: wait for both.
    let st = rig
        .ctl
        .wait_for(Duration::from_secs(10), |s| {
            s.state == SystemState::Blocked
                && matches!(s.protection, ProtectionState::Blocking { .. })
        })
        .await
        .unwrap_or_else(|| panic!("not blocked: {:?}", rig.ctl.status()));
    assert!(
        matches!(st.protection, ProtectionState::Blocking { .. }),
        "{:?}",
        st.protection
    );
    assert_eq!(
        rig.mock.state().fw,
        Posture::Blocking,
        "netd block was applied"
    );
    assert!(rig.ops("block") >= 1);
    assert!(!rig.mock.direct_permitted());
    let blocked = rig
        .wait_events(1, |e| {
            matches!(
                e,
                SystemEvent::Blocked {
                    network_blocked: true,
                    ..
                }
            )
        })
        .await;
    assert_eq!(blocked, 1);
    // Flows are refused while blocked (the gate is closed before anything else).
    let peer = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let host = ClientHost::start(peer, 16 * 1024);
    assert_flow_refused(&host, "93.184.216.34:443".parse().unwrap()).await;
    assert!(rig.ctl.flow_stats().refused_gate >= 1);

    // Recovery: unblock only after >= 1 live lane for `recovery_stable` AND a fresh probe.
    let unblocks_before = rig.ops("unblock");
    rig.unblock_lanes(8);
    let t0 = tokio::time::Instant::now();
    let mut first_alive = None;
    loop {
        if first_alive.is_none() && rig.ctl.status().lanes_alive >= 1 {
            first_alive = Some(tokio::time::Instant::now());
        }
        if rig.count_ev(|e| matches!(e, SystemEvent::Unblocked)) >= 2 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "never recovered");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let waited = first_alive.expect("a lane came back").elapsed();
    assert!(
        waited >= Duration::from_millis(40),
        "hysteresis: unblock came only {waited:?} after the first live lane"
    );
    assert_eq!(
        rig.ops("unblock"),
        unblocks_before + 1,
        "exactly one unblock"
    );
    rig.wait_connected().await;
    assert_eq!(rig.ctl.status().protection, ProtectionState::Armed);
    assert!(rig.mock.leaks().is_empty());
    assert_legal_chain(&rig.ev());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_crash_blocks_immediately_and_the_engine_is_restarted() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.tor.fault.inner.crash("tor process died");
    rig.wait_state(5, |s| *s == SystemState::Blocked).await;
    assert_eq!(rig.mock.state().fw, Posture::Blocking);
    assert!(
        rig.wait_events(
            1,
            |e| matches!(e, SystemEvent::Blocked { reason, .. } if reason.contains("engine"))
        )
        .await
            >= 1
    );
    // The controller restarts the engine; lanes re-establish; the tunnel is permitted again.
    rig.wait_connected().await;
    assert_eq!(rig.mock.state().fw, Posture::Armed);
    assert!(rig.mock.leaks().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failing_liveness_probe_alone_blocks_and_flapping_does_not_reopen() {
    let rig = Rig::new(true);
    rig.up().await;
    let unblocks = rig.ops("unblock");
    rig.tor.fault.fail_all(true);
    rig.wait_state(10, |s| *s == SystemState::Blocked).await;
    // Flap Tor faster than the probe interval: 12 toggles must not produce 6 block/unblock cycles. (Flapping
    // faster than the probe resolution is by nature invisible; the hysteresis bounds the damage.)
    for _ in 0..6 {
        rig.tor.fault.fail_all(false);
        tokio::time::sleep(Duration::from_millis(15)).await;
        rig.tor.fault.fail_all(true);
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    // 6 block/unblock cycles would be a storm; the hysteresis keeps it to one or two re-opens.
    assert!(
        rig.ops("unblock") <= unblocks + 2,
        "at most two re-opens during the storm, got {}",
        rig.ops("unblock") - unblocks
    );
    rig.tor.fault.fail_all(false);
    rig.wait_connected().await;
    assert!(
        rig.ops("block") <= 3,
        "no block/unblock storm: {} blocks",
        rig.ops("block")
    );
    assert!(rig.mock.leaks().is_empty());
}
