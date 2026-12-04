mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use cirquora_core::{Ipv6Policy, Result as CResult};
use cirquora_engine::BoxStream;
use cirquora_tunstack::{FlowHandler, StackLimits, TcpFlowInfo, TunDevice};
use common::*;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

fn small() -> StackLimits {
    StackLimits {
        tcp_rx_buf: 16 * 1024,
        tcp_tx_buf: 16 * 1024,
        ..StackLimits::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn echo_many_megabytes_with_half_close() {
    let (rig, host) = start(Arc::new(Echo), StackLimits::default(), 64 * 1024);
    let s = host.connect(sa("93.184.216.34:443")).await.unwrap();
    let data = pattern(8 * 1024 * 1024, 7);
    let got = timeout(Duration::from_secs(60), roundtrip(s, data.clone()))
        .await
        .expect("echo timed out");
    assert_eq!(got.len(), data.len());
    assert!(got == data, "payload corrupted");
    assert!(
        wait_until(|| rig.stats().flows_active == 0, 10).await,
        "flow not reaped: {:?}",
        rig.stats()
    );
    assert_eq!(rig.stats().flows_accepted, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_thousand_concurrent_flows() {
    let limits = StackLimits {
        max_flows: 1100,
        max_half_open: 1100,
        tcp_rx_buf: 8192,
        tcp_tx_buf: 8192,
        ..StackLimits::default()
    };
    let (rig, host) = start(Arc::new(Echo), limits, 8192);
    let host = Arc::new(host);
    let mut tasks = Vec::new();
    for i in 0..1000u32 {
        let h = host.clone();
        tasks.push(tokio::spawn(async move {
            let dst = format!(
                "10.{}.{}.{}:{}",
                i % 200,
                (i / 200) % 250,
                7,
                1000 + (i % 50)
            );
            let s = h.connect(dst.parse().unwrap()).await.unwrap();
            let data = pattern(3000 + (i as usize % 5000), i as u8);
            let got = roundtrip(s, data.clone()).await;
            assert!(got == data, "flow {i} corrupted");
        }));
    }
    for t in tasks {
        timeout(Duration::from_secs(120), t)
            .await
            .expect("flow timeout")
            .unwrap();
    }
    let st = rig.stats();
    assert_eq!(st.flows_accepted, 1000, "{st:?}");
    assert!(
        wait_until(|| rig.stats().flows_active == 0, 20).await,
        "leaked flows: {:?}",
        rig.stats()
    );
    assert!(
        wait_until(|| host.open_sockets() == 0, 20).await,
        "client leaked sockets"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handler_error_resets_the_client() {
    let (rig, host) = start(Arc::new(Failing), small(), 16 * 1024);
    // The handshake completes locally before the handler runs, so the RST is observed either as a refused
    // connect (it overtook the host's view of ESTABLISHED) or as a reset on first read. Never EOF/success.
    match host.connect(sa("1.2.3.4:80")).await {
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::ConnectionRefused),
        Ok(mut s) => {
            let mut buf = [0u8; 16];
            let r = timeout(Duration::from_secs(5), s.read(&mut buf))
                .await
                .expect("no reaction");
            let e = r.expect_err("expected a reset, not EOF");
            assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
        }
    }
    assert!(wait_until(|| rig.stats().handler_errors == 1, 2).await);
}

/// Upstream that records what it receives and answers a fixed string after the client half-closed.
struct Reply {
    got: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
}
#[async_trait]
impl FlowHandler for Reply {
    async fn on_tcp(&self, _f: TcpFlowInfo) -> CResult<BoxStream> {
        let (a, b) = duplex(4096);
        let tx = self.got.clone();
        tokio::spawn(async move {
            let (mut r, mut w) = tokio::io::split(b);
            let mut all = Vec::new();
            r.read_to_end(&mut all).await.unwrap(); // returns only once the client half-closed
            let _ = tx.send(all);
            w.write_all(b"done").await.unwrap();
            w.shutdown().await.unwrap();
        });
        Ok(Box::new(a))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn half_close_client_to_upstream_then_reply() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (_rig, host) = start(Arc::new(Reply { got: tx }), small(), 16 * 1024);
    let mut s = host.connect(sa("9.9.9.9:25")).await.unwrap();
    s.write_all(b"hello upstream").await.unwrap();
    s.shutdown().await.unwrap(); // FIN, but we can still read
    let mut reply = Vec::new();
    timeout(Duration::from_secs(5), s.read_to_end(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply, b"done");
    assert_eq!(rx.recv().await.unwrap(), b"hello upstream");
}

/// Upstream closes first; the client must still be able to send afterwards.
struct ServerCloses {
    got: tokio::sync::mpsc::UnboundedSender<usize>,
}
#[async_trait]
impl FlowHandler for ServerCloses {
    async fn on_tcp(&self, _f: TcpFlowInfo) -> CResult<BoxStream> {
        let (a, b) = duplex(4096);
        let tx = self.got.clone();
        tokio::spawn(async move {
            let (mut r, mut w) = tokio::io::split(b);
            w.write_all(b"bye").await.unwrap();
            w.shutdown().await.unwrap();
            let mut all = Vec::new();
            r.read_to_end(&mut all).await.unwrap();
            let _ = tx.send(all.len());
        });
        Ok(Box::new(a))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn half_close_upstream_to_client_keeps_reverse_direction() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (_rig, host) = start(Arc::new(ServerCloses { got: tx }), small(), 16 * 1024);
    let s = host.connect(sa("9.9.9.9:25")).await.unwrap();
    let (mut r, mut w) = tokio::io::split(s);
    let mut got = Vec::new();
    timeout(Duration::from_secs(5), r.read_to_end(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, b"bye");
    w.write_all(&pattern(5000, 1)).await.unwrap();
    w.shutdown().await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap(),
        5000
    );
}

/// Upstream that does not read until released: the client's writes must stall (bounded buffers).
struct Gate {
    open: Arc<tokio::sync::Notify>,
    seen: Arc<AtomicUsize>,
}
#[async_trait]
impl FlowHandler for Gate {
    async fn on_tcp(&self, _f: TcpFlowInfo) -> CResult<BoxStream> {
        let (a, b) = duplex(16 * 1024);
        let (open, seen) = (self.open.clone(), self.seen.clone());
        tokio::spawn(async move {
            open.notified().await;
            let mut b = b;
            let mut buf = vec![0u8; 8192];
            loop {
                match b.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        seen.fetch_add(n, Ordering::Relaxed);
                    }
                }
            }
        });
        Ok(Box::new(a))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backpressure_stalls_writer_and_bounds_memory() {
    let open = Arc::new(tokio::sync::Notify::new());
    let seen = Arc::new(AtomicUsize::new(0));
    let (_rig, host) = start(
        Arc::new(Gate {
            open: open.clone(),
            seen: seen.clone(),
        }),
        small(),
        16 * 1024,
    );
    let mut s = host.connect(sa("5.6.7.8:80")).await.unwrap();
    let chunk = vec![0xABu8; 4096];
    let mut written = 0usize;
    // Keep writing until a write blocks for 500 ms.
    loop {
        match timeout(Duration::from_millis(500), s.write(&chunk)).await {
            Ok(Ok(n)) => written += n,
            Ok(Err(e)) => panic!("{e}"),
            Err(_) => break,
        }
        assert!(
            written < 4 * 1024 * 1024,
            "writer never stalled: unbounded buffering"
        );
    }
    // client 16K + stack rx 16K + stack->upstream copy buffer 16K + duplex 16K, well under 1 MiB.
    assert!(
        written < 256 * 1024,
        "buffered {written} bytes before stalling"
    );
    // Release the upstream: everything written so far must arrive.
    open.notify_one();
    s.shutdown().await.unwrap();
    assert!(
        wait_until(|| seen.load(Ordering::Relaxed) == written, 10).await,
        "seen {} of {written}",
        seen.load(Ordering::Relaxed)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn flow_limit_is_enforced_with_rst_and_recovers() {
    let limits = StackLimits {
        max_flows: 10,
        ..small()
    };
    let (rig, host) = start(Arc::new(Echo), limits, 16 * 1024);
    let mut open = Vec::new();
    for i in 0..10 {
        open.push(
            host.connect(sa(&format!("10.0.0.{}:80", i + 1)))
                .await
                .unwrap(),
        );
    }
    let err = timeout(Duration::from_secs(5), host.connect(sa("10.0.1.1:80")))
        .await
        .unwrap()
        .err()
        .expect("11th flow must be refused");
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionRefused);
    assert!(rig.stats().flows_rejected_limit >= 1);
    assert!(rig.stats().flows_active <= 10);
    // Free one flow (graceful close both ways) and a new connection works again.
    let mut s = open.remove(0);
    s.shutdown().await.unwrap();
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).await.unwrap();
    drop(s);
    let mut ok = false;
    for _ in 0..50 {
        if let Ok(Ok(c)) = timeout(Duration::from_secs(2), host.connect(sa("10.0.1.2:80"))).await {
            drop(c);
            ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        ok,
        "no recovery after a flow was released: {:?}",
        rig.stats()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_flows_are_reset() {
    let limits = StackLimits {
        idle_timeout: Duration::from_millis(600),
        ..small()
    };
    let (rig, host) = start(Arc::new(Echo), limits, 16 * 1024);
    let mut s = host.connect(sa("10.1.1.1:80")).await.unwrap();
    let mut buf = [0u8; 4];
    let e = timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .expect("not reset")
        .expect_err("expected reset");
    assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
    assert!(rig.stats().idle_timeouts >= 1);
    drop(s);
    assert!(wait_until(|| rig.stats().flows_active == 0, 5).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn udp_dns_is_answered_other_udp_and_icmp_are_dropped() {
    let (rig, mut raw) = start_raw(Arc::new(Echo), small());
    let me = sa("198.18.0.2:40000");
    // DNS query to an arbitrary resolver
    let q = [
        0x12u8, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 3, b'f', b'o', b'o', 0, 0, 1, 0, 1,
    ];
    raw.write_packet(&udp(me, sa("8.8.8.8:53"), &q))
        .await
        .unwrap();
    let mut buf = vec![0u8; 2048];
    let n = timeout(Duration::from_secs(3), raw.read_packet(&mut buf))
        .await
        .expect("no dns reply")
        .unwrap();
    let pkt = &buf[..n];
    use smoltcp::wire::{Ipv4Packet, UdpPacket};
    let ip = Ipv4Packet::new_checked(pkt).unwrap();
    assert!(ip.verify_checksum());
    assert_eq!(
        ip.src_addr(),
        "8.8.8.8".parse::<std::net::Ipv4Addr>().unwrap()
    );
    assert_eq!(
        ip.dst_addr(),
        "198.18.0.2".parse::<std::net::Ipv4Addr>().unwrap()
    );
    let u = UdpPacket::new_checked(ip.payload()).unwrap();
    assert_eq!((u.src_port(), u.dst_port()), (53, 40000));
    assert_eq!(&u.payload()[..2], &[0x12, 0x34]);
    assert_eq!(u.payload()[2] & 0x80, 0x80);
    assert_eq!(rig.stats().dns_udp_queries, 1);

    // Non-DNS UDP (QUIC, NTP, DoH-over-QUIC...) and ICMP echo: dropped and counted, nothing comes back.
    for port in [443u16, 123, 853, 5353, 1900] {
        raw.write_packet(&udp(me, sa(&format!("1.1.1.1:{port}")), b"payload"))
            .await
            .unwrap();
    }
    raw.write_packet(&icmp_echo(
        "198.18.0.2".parse().unwrap(),
        "1.1.1.1".parse().unwrap(),
    ))
    .await
    .unwrap();
    assert!(
        wait_until(
            || rig.stats().blocked_udp_packets == 5 && rig.stats().blocked_icmp_packets == 1,
            3
        )
        .await,
        "{:?}",
        rig.stats()
    );
    assert!(
        timeout(Duration::from_millis(300), raw.read_packet(&mut buf))
            .await
            .is_err(),
        "unexpected reply to blocked traffic"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dns_over_tcp_is_answered_locally() {
    // Failing handler proves that port 53 never reaches the flow handler.
    let (_rig, host) = start(Arc::new(Failing), small(), 16 * 1024);
    let mut s = host.connect(sa("9.9.9.9:53")).await.unwrap();
    let q = [
        0xBEu8, 0xEF, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1,
    ];
    for _ in 0..2 {
        // two sequential queries on one connection
        s.write_all(&(q.len() as u16).to_be_bytes()).await.unwrap();
        s.write_all(&q).await.unwrap();
        let mut len = [0u8; 2];
        timeout(Duration::from_secs(3), s.read_exact(&mut len))
            .await
            .unwrap()
            .unwrap();
        let mut ans = vec![0u8; u16::from_be_bytes(len) as usize];
        s.read_exact(&mut ans).await.unwrap();
        assert_eq!(&ans[..2], &[0xBE, 0xEF]);
        assert_eq!(ans[2] & 0x80, 0x80);
    }
}

/// UDP-sized answer through `answer`, a 900-byte answer through `answer_tcp`.
struct BigTcp;

#[async_trait]
impl cirquora_tunstack::DnsHandler for BigTcp {
    async fn answer(&self, mut q: Vec<u8>) -> Option<Vec<u8>> {
        q[2] |= 0x82; // QR + TC
        Some(q)
    }
    async fn answer_tcp(&self, mut q: Vec<u8>) -> Option<Vec<u8>> {
        q[2] |= 0x80;
        q.resize(900, 0xAB);
        Some(q)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dns_over_tcp_uses_answer_tcp_for_large_answers() {
    let limits = small();
    let (a, b) = cirquora_tunstack::MemTun::pair(limits.mtu, 4096);
    let stack = Arc::new(
        cirquora_tunstack::Stack::new(Arc::new(Failing), Arc::new(BigTcp), limits).unwrap(),
    );
    let cancel = tokio_util::sync::CancellationToken::new();
    let (s2, c2) = (stack.clone(), cancel.clone());
    let task = tokio::spawn(async move { s2.run(a, c2).await });
    let host = cirquora_tunstack::testkit::ClientHost::start(b, 16 * 1024);
    let mut s = host.connect(sa("9.9.9.9:53")).await.unwrap();
    let q = [
        0xBEu8, 0xEF, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1,
    ];
    s.write_all(&(q.len() as u16).to_be_bytes()).await.unwrap();
    s.write_all(&q).await.unwrap();
    let mut len = [0u8; 2];
    timeout(Duration::from_secs(3), s.read_exact(&mut len))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(u16::from_be_bytes(len), 900);
    let mut ans = vec![0u8; 900];
    timeout(Duration::from_secs(3), s.read_exact(&mut ans))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ans[2] & 0x82, 0x80, "TC must not be set over TCP");
    cancel.cancel();
    let _ = task.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ipv6_is_blocked_by_default() {
    let (rig, mut raw) = start_raw(Arc::new(Echo), small());
    let syn = tcp_syn(sa("[fd00:c1c::2]:50000"), sa("[2001:db8::1]:443"));
    raw.write_packet(&syn).await.unwrap();
    assert!(wait_until(|| rig.stats().blocked_ipv6_packets == 1, 3).await);
    let mut buf = vec![0u8; 2048];
    assert!(
        timeout(Duration::from_millis(300), raw.read_packet(&mut buf))
            .await
            .is_err(),
        "reply to blocked IPv6"
    );
    assert_eq!(rig.stats().flows_accepted, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ipv6_route_policy_carries_tcp() {
    let limits = StackLimits {
        ipv6: Ipv6Policy::Route,
        ..small()
    };
    let (rig, host) = start(Arc::new(Echo), limits, 16 * 1024);
    let s = host.connect(sa("[2001:db8::1]:443")).await.unwrap();
    let data = pattern(200_000, 3);
    assert!(roundtrip(s, data.clone()).await == data);
    assert_eq!(rig.stats().blocked_ipv6_packets, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fragments_and_bad_checksums_are_dropped() {
    let (rig, mut raw) = start_raw(Arc::new(Echo), small());
    let mut syn = tcp_syn(sa("198.18.0.2:50001"), sa("1.2.3.4:80"));
    // corrupt the TCP checksum
    let mut bad = syn.clone();
    let n = bad.len();
    bad[n - 1 - 4] ^= 0xFF; // inside options: breaks the TCP checksum, IP header intact
    raw.write_packet(&bad).await.unwrap();
    // set MF flag on an otherwise valid packet and fix the header checksum
    syn[6] |= 0x20;
    syn[10] = 0;
    syn[11] = 0;
    let mut sum = 0u32;
    for c in syn[..20].chunks(2) {
        sum += u16::from_be_bytes([c[0], c[1]]) as u32;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    syn[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
    raw.write_packet(&syn).await.unwrap();
    assert!(
        wait_until(
            || rig.stats().bad_checksum_packets == 1 && rig.stats().fragments_dropped == 1,
            3
        )
        .await,
        "{:?}",
        rig.stats()
    );
    assert_eq!(rig.stats().flows_accepted, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn syn_flood_is_bounded() {
    let limits = StackLimits {
        max_half_open: 8,
        max_flows: 64,
        ..small()
    };
    let (rig, mut raw) = start_raw(Arc::new(Echo), limits);
    for i in 0..500u16 {
        raw.write_packet(&tcp_syn(
            sa(&format!("198.18.0.2:{}", 30000 + i)),
            sa("1.2.3.4:80"),
        ))
        .await
        .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let st = rig.stats();
    assert!(
        st.flows_active <= 8,
        "half-open flows exceeded the bound: {st:?}"
    );
    assert!(st.syn_dropped >= 400, "{st:?}");
    // they time out and are reaped
    let limits_timeout = rig.stack.limits().handshake_timeout;
    assert!(
        wait_until(
            || rig.stats().flows_active == 0,
            limits_timeout.as_secs() + 5
        )
        .await
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_stops_the_stack() {
    let (rig, _host) = start(Arc::new(Echo), small(), 16 * 1024);
    rig.cancel.cancel();
    assert!(timeout(Duration::from_secs(2), rig.task)
        .await
        .unwrap()
        .unwrap()
        .is_ok());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fd_backed_device_works_end_to_end() {
    use cirquora_tunstack::{FdFraming, FdTun, Stack};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;
    let (a, b) = UnixDatagram::pair().unwrap();
    let (fa, fb) = (OwnedFd::from(a), OwnedFd::from(b));
    for f in [&fa, &fb] {
        rustix::net::sockopt::set_socket_send_buffer_size(f, 1 << 20).unwrap();
        rustix::net::sockopt::set_socket_recv_buffer_size(f, 1 << 20).unwrap();
    }
    let dev_stack = FdTun::new(fa, FdFraming::Raw, 1500).unwrap();
    let dev_host = FdTun::new(fb, FdFraming::Raw, 1500).unwrap();
    let stack = Arc::new(Stack::new(Arc::new(Echo), Arc::new(DnsEcho), small()).unwrap());
    let cancel = tokio_util::sync::CancellationToken::new();
    let (s2, c2) = (stack.clone(), cancel.clone());
    tokio::spawn(async move { s2.run(dev_stack, c2).await });
    let host = cirquora_tunstack::testkit::ClientHost::start(dev_host, 16 * 1024);
    let s = host.connect(sa("1.1.1.1:443")).await.unwrap();
    let data = pattern(300_000, 9);
    assert!(
        timeout(Duration::from_secs(30), roundtrip(s, data.clone()))
            .await
            .unwrap()
            == data
    );
    cancel.cancel();
}
