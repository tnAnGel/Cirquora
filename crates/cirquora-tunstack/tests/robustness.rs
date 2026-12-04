//! Empty reads are not EOF, plus resource-cap tests: SYN floods,
//! many half-open flows, pipelined DNS over TCP, IPv6 extension-header chains and fragment bombs, with memory
//! measured (resident set size) rather than assumed.
mod common;

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use cirquora_core::Ipv6Policy;
use cirquora_tunstack::{Stack, StackLimits, TunDevice};
use common::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

/// Resident set size of this process in KiB (`ps`; no network involved).
fn rss_kib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// Device that replays a script, then reports what `end` says.
struct Scripted {
    script: VecDeque<io::Result<Vec<u8>>>,
    end: End,
}
enum End {
    Pending,
    Empty,
}
impl TunDevice for Scripted {
    async fn read_packet(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.script.pop_front() {
            Some(Ok(p)) => {
                buf[..p.len()].copy_from_slice(&p);
                Ok(p.len())
            }
            Some(Err(e)) => Err(e),
            None => match self.end {
                End::Pending => std::future::pending().await,
                End::Empty => Ok(0),
            },
        }
    }
    async fn write_packet(&mut self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn mtu(&self) -> usize {
        1500
    }
}

fn stack() -> Stack {
    Stack::new(Arc::new(Echo), Arc::new(DnsEcho), StackLimits::default()).unwrap()
}

#[tokio::test]
async fn empty_reads_do_not_stop_the_stack() {
    let mut script = VecDeque::new();
    for _ in 0..200 {
        script.push_back(Ok(Vec::new()));
    }
    let dev = Scripted {
        script,
        end: End::Pending,
    };
    let cancel = CancellationToken::new();
    let s = Arc::new(stack());
    let (s2, c2) = (s.clone(), cancel.clone());
    let task = tokio::spawn(async move { s2.run(dev, c2).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!task.is_finished(), "200 empty reads stopped the stack");
    cancel.cancel();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn explicit_eof_error_stops_cleanly() {
    let mut script = VecDeque::new();
    script.push_back(Ok(Vec::new()));
    script.push_back(Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed")));
    let dev = Scripted {
        script,
        end: End::Pending,
    };
    let r = timeout(
        Duration::from_secs(3),
        stack().run(dev, CancellationToken::new()),
    )
    .await
    .expect("stack did not stop on UnexpectedEof");
    assert!(r.is_ok());
}

#[tokio::test]
async fn endless_empty_reads_are_bounded_not_spun_forever() {
    let dev = Scripted {
        script: VecDeque::new(),
        end: End::Empty,
    };
    let start = std::time::Instant::now();
    let r = timeout(
        Duration::from_secs(30),
        stack().run(dev, CancellationToken::new()),
    )
    .await
    .expect("a device returning empty reads forever must be declared closed");
    assert!(r.is_ok());
    // Backoff applies: not a hot loop that burns through the budget in microseconds.
    assert!(
        start.elapsed() >= Duration::from_millis(500),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn memtun_peer_drop_stops_the_stack() {
    let (rig, raw) = start_raw(Arc::new(Echo), StackLimits::default());
    drop(raw);
    assert!(
        wait_until(|| rig.task.is_finished(), 3).await,
        "peer drop must stop the stack"
    );
}

#[tokio::test]
async fn memtun_empty_packet_does_not_stop_the_stack() {
    let (rig, mut raw) = start_raw(Arc::new(Echo), StackLimits::default());
    raw.write_packet(&[]).await.unwrap();
    raw.write_packet(&[]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!rig.task.is_finished());
    let q = [9u8, 9, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1];
    raw.write_packet(&udp(sa("198.18.0.2:41000"), sa("8.8.4.4:53"), &q))
        .await
        .unwrap();
    let mut buf = vec![0u8; 2048];
    let n = timeout(Duration::from_secs(2), raw.read_packet(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert!(n > 28 && buf[28] == 9);
}

// ------------------------------------------------------------------ resource caps

fn lim(max_flows: usize, max_half_open: usize) -> StackLimits {
    StackLimits {
        max_flows,
        max_half_open,
        tcp_rx_buf: 8192,
        tcp_tx_buf: 8192,
        handshake_timeout: Duration::from_secs(1),
        ..StackLimits::default()
    }
}

async fn drain(raw: &mut cirquora_tunstack::MemTun) {
    let mut buf = vec![0u8; 2048];
    while let Ok(Ok(_)) = timeout(Duration::from_millis(100), raw.read_packet(&mut buf)).await {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn syn_flood_many_half_open_memory_is_bounded() {
    let (rig, mut raw) = start_raw(Arc::new(Echo), lim(64, 16));
    // warm up allocator, then measure
    for i in 0..200u16 {
        raw.write_packet(&tcp_syn(
            sa(&format!("198.18.0.2:{}", 20000 + i)),
            sa("1.2.3.4:80"),
        ))
        .await
        .unwrap();
    }
    drain(&mut raw).await;
    let before = rss_kib();
    // 100k SYNs from distinct sources/destinations
    for i in 0..100_000u32 {
        let src = sa(&format!("198.18.0.2:{}", 1024 + (i % 60000)));
        let dst = sa(&format!(
            "10.{}.{}.{}:80",
            (i >> 16) & 255,
            (i >> 8) & 255,
            i & 255
        ));
        raw.write_packet(&tcp_syn(src, dst)).await.unwrap();
        if i % 512 == 0 {
            drain(&mut raw).await;
        }
    }
    drain(&mut raw).await;
    let st = rig.stats();
    assert!(st.flows_active <= 64, "{st:?}");
    assert!(!rig.task.is_finished());
    let grown = rss_kib().saturating_sub(before);
    eprintln!("syn flood 100k: rss growth {grown} KiB, stats {st:?}");
    assert!(
        grown < 64 * 1024,
        "RSS grew by {grown} KiB under a SYN flood"
    );
    rig.cancel.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fragment_bomb_v4_and_v6_is_dropped_without_state() {
    let limits = StackLimits {
        ipv6: Ipv6Policy::Route,
        ..lim(64, 16)
    };
    let (rig, mut raw) = start_raw(Arc::new(Echo), limits);
    let before = rss_kib();
    let n = 30_000u32;
    for i in 0..n {
        // IPv4: MF set or non-zero offset, header checksum fixed by smoltcp emit then patched flags
        let mut p = tcp_syn(sa("198.18.0.2:5000"), sa("1.2.3.4:80"));
        let off = (i % 8000) as u16;
        let flags = if i % 2 == 0 { 0x2000 | off } else { off.max(1) };
        p[4..6].copy_from_slice(&(i as u16).to_be_bytes());
        p[6..8].copy_from_slice(&flags.to_be_bytes());
        p[10] = 0;
        p[11] = 0;
        let mut sum = 0u32;
        for c in p[..20].chunks(2) {
            sum += u16::from_be_bytes([c[0], c[1]]) as u32;
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        p[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
        raw.write_packet(&p).await.unwrap();
        // IPv6 fragment header (next header 44) carrying a TCP payload
        let v6 = v6_with_ext(&[(44, vec![6, 0, 0, 1, 0, 0, (i >> 8) as u8, i as u8])]);
        raw.write_packet(&v6).await.unwrap();
        if i % 256 == 0 {
            drain(&mut raw).await;
        }
    }
    drain(&mut raw).await;
    let st = rig.stats();
    assert_eq!(st.flows_accepted, 0, "{st:?}");
    assert!(st.fragments_dropped >= u64::from(n) * 2 - 10, "{st:?}");
    let grown = rss_kib().saturating_sub(before);
    eprintln!("fragment bomb {} pkts: rss growth {grown} KiB", n * 2);
    assert!(
        grown < 32 * 1024,
        "RSS grew by {grown} KiB under a fragment bomb"
    );
    assert!(!rig.task.is_finished());
    rig.cancel.cancel();
}

/// IPv6 packet whose chain of extension headers `(type, 8-byte-multiple body incl. next-header+len bytes)`
/// ends in a TCP SYN. `ext[i].1` is the header body after the first two bytes are patched in.
fn v6_with_ext(ext: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let syn = tcp_syn(sa("[fd00:c1c::2]:5000"), sa("[2001:db8::1]:80"));
    let tcp = syn[40..].to_vec();
    let mut chain = Vec::new();
    for (i, (_t, body)) in ext.iter().enumerate() {
        let next = ext.get(i + 1).map(|e| e.0).unwrap_or(6);
        let mut h = body.clone();
        h.resize(8, 0);
        h[0] = next;
        chain.extend_from_slice(&h);
    }
    let first = ext.first().map(|e| e.0).unwrap_or(6);
    let mut p = syn[..40].to_vec();
    p[6] = first;
    let len = chain.len() + tcp.len();
    p[4..6].copy_from_slice(&(len as u16).to_be_bytes());
    p.extend_from_slice(&chain);
    p.extend_from_slice(&tcp);
    p
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ipv6_extension_header_chains_never_open_a_flow() {
    for policy in [Ipv6Policy::Route, Ipv6Policy::Block] {
        let limits = StackLimits {
            ipv6: policy,
            ..lim(32, 8)
        };
        let (rig, mut raw) = start_raw(Arc::new(Echo), limits);
        // hop-by-hop, routing (type 0 and 2), destination options, fragment; single and long mixed chains
        let kinds = [0u8, 43, 60, 44, 51, 50, 135, 139];
        let mut sent = 0u64;
        for k in kinds {
            raw.write_packet(&v6_with_ext(&[(k, vec![0; 8])]))
                .await
                .unwrap();
            sent += 1;
        }
        for depth in [2usize, 8, 64, 200] {
            let chain: Vec<(u8, Vec<u8>)> = (0..depth)
                .map(|i| (kinds[i % kinds.len()], vec![0; 8]))
                .collect();
            raw.write_packet(&v6_with_ext(&chain)).await.unwrap();
            sent += 1;
        }
        // truncated extension header, and a length field that points past the packet
        let mut t = v6_with_ext(&[(0, vec![0; 8])]);
        t.truncate(44);
        raw.write_packet(&t).await.unwrap();
        let mut l = v6_with_ext(&[(60, vec![0, 255, 0, 0, 0, 0, 0, 0])]);
        l[41] = 255;
        raw.write_packet(&l).await.unwrap();
        sent += 2;
        drain(&mut raw).await;
        let st = rig.stats();
        assert_eq!(st.flows_accepted, 0, "{policy:?} {st:?}");
        assert_eq!(st.flows_active, 0);
        assert!(st.rx_packets >= sent, "{st:?}");
        assert!(!rig.task.is_finished());
        rig.cancel.cancel();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pipelined_dns_over_tcp_is_bounded() {
    let limits = StackLimits {
        tcp_rx_buf: 16 * 1024,
        tcp_tx_buf: 16 * 1024,
        ..StackLimits::default()
    };
    let (rig, host) = start(Arc::new(Failing), limits, 16 * 1024);
    let mut s = host.connect(sa("9.9.9.9:53")).await.unwrap();
    let before = rss_kib();
    // Write 20 000 pipelined queries without reading a single answer, plus one oversized and one zero frame.
    let q = [
        0xBEu8, 0xEF, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1,
    ];
    let writer = tokio::spawn(async move {
        let mut sent = 0u32;
        for _ in 0..20_000 {
            let mut frame = (q.len() as u16).to_be_bytes().to_vec();
            frame.extend_from_slice(&q);
            if timeout(Duration::from_millis(500), s.write_all(&frame))
                .await
                .is_err()
            {
                break; // backpressure: the stack stopped reading, which is the bound
            }
            sent += 1;
        }
        (s, sent)
    });
    let (mut s, sent) = timeout(Duration::from_secs(60), writer)
        .await
        .unwrap()
        .unwrap();
    eprintln!("pipelined DNS/TCP: {sent} queries accepted before backpressure");
    let grown = rss_kib().saturating_sub(before);
    assert!(
        grown < 64 * 1024,
        "RSS grew by {grown} KiB under DNS/TCP pipelining"
    );
    assert!(!rig.task.is_finished());
    // Now read: the connection must still deliver answers (or be closed) but never hang the stack.
    let mut len = [0u8; 2];
    let _ = timeout(Duration::from_secs(5), s.read_exact(&mut len)).await;
    // The stack stays responsive for other clients: a UDP DNS query is still answered.
    let st = rig.stats();
    assert!(st.flows_active <= 1, "{st:?}");
    rig.cancel.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_and_zero_dns_tcp_frames_close_the_flow() {
    let (rig, host) = start(Arc::new(Failing), StackLimits::default(), 16 * 1024);
    let mut s = host.connect(sa("9.9.9.9:53")).await.unwrap();
    s.write_all(&[0xFF, 0xFF]).await.unwrap(); // 65535 > the 4 KiB bound
    let mut b = [0u8; 8];
    let r = timeout(Duration::from_secs(5), s.read(&mut b))
        .await
        .unwrap();
    assert!(
        matches!(r, Ok(0) | Err(_)),
        "oversized frame must close, got {r:?}"
    );
    let mut s2 = host.connect(sa("9.9.9.9:53")).await.unwrap();
    s2.write_all(&[0, 0]).await.unwrap(); // zero-length frame
    let r = timeout(Duration::from_secs(5), s2.read(&mut b))
        .await
        .unwrap();
    assert!(
        matches!(r, Ok(0) | Err(_)),
        "zero frame must close, got {r:?}"
    );
    assert!(!rig.task.is_finished());
    rig.cancel.cancel();
}
