#![allow(dead_code)]
//! Shared helpers for the integration tests.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use cirquora_core::{CirquoraError, Result as CResult};
use cirquora_engine::BoxStream;
use cirquora_tunstack::testkit::ClientHost;
use cirquora_tunstack::{DnsHandler, FlowHandler, MemTun, Stack, StackLimits, TcpFlowInfo};
use smoltcp::phy::ChecksumCapabilities;
use smoltcp::wire::{
    IpAddress, IpProtocol, Ipv4Packet, Ipv4Repr, Ipv6Packet, Ipv6Repr, TcpControl, TcpPacket,
    TcpRepr, TcpSeqNumber,
};
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

/// Upstream that echoes everything and closes when the client half-closes.
pub struct Echo;

#[async_trait]
impl FlowHandler for Echo {
    async fn on_tcp(&self, _f: TcpFlowInfo) -> CResult<BoxStream> {
        let (a, b) = duplex(64 * 1024);
        tokio::spawn(async move {
            let (mut r, mut w) = tokio::io::split(b);
            let _ = tokio::io::copy(&mut r, &mut w).await;
            let _ = w.shutdown().await;
        });
        Ok(Box::new(a))
    }
}

pub struct Failing;

#[async_trait]
impl FlowHandler for Failing {
    async fn on_tcp(&self, _f: TcpFlowInfo) -> CResult<BoxStream> {
        Err(CirquoraError::Engine("boom".into()))
    }
}

/// Answers every query with the query itself, QR bit set.
pub struct DnsEcho;

#[async_trait]
impl DnsHandler for DnsEcho {
    async fn answer(&self, mut q: Vec<u8>) -> Option<Vec<u8>> {
        if q.len() >= 3 {
            q[2] |= 0x80;
        }
        Some(q)
    }
}

pub struct Rig {
    pub stack: Arc<Stack>,
    pub cancel: CancellationToken,
    pub task: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Rig {
    pub fn stats(&self) -> cirquora_tunstack::StatsSnapshot {
        self.stack.stats().snapshot()
    }
}

/// Stack on one end of a MemTun pair; returns the raw other end.
pub fn start_raw(handler: Arc<dyn FlowHandler>, limits: StackLimits) -> (Rig, MemTun) {
    let (a, b) = MemTun::pair(limits.mtu, 4096);
    let stack = Arc::new(Stack::new(handler, Arc::new(DnsEcho), limits).unwrap());
    let cancel = CancellationToken::new();
    let (s, c) = (stack.clone(), cancel.clone());
    let task = tokio::spawn(async move { s.run(a, c).await });
    (
        Rig {
            stack,
            cancel,
            task,
        },
        b,
    )
}

/// Stack plus a simulated host behind the TUN.
pub fn start(
    handler: Arc<dyn FlowHandler>,
    limits: StackLimits,
    host_buf: usize,
) -> (Rig, ClientHost) {
    let (rig, peer) = start_raw(handler, limits);
    (rig, ClientHost::start(peer, host_buf))
}

pub fn sa(s: &str) -> SocketAddr {
    s.parse().unwrap()
}

pub fn pattern(n: usize, seed: u8) -> Vec<u8> {
    let mut x = seed as u32 | 0x100;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 24) as u8
        })
        .collect()
}

pub async fn wait_until(mut f: impl FnMut() -> bool, secs: u64) -> bool {
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    while tokio::time::Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    f()
}

/// Echo `data` through a flow in one go (concurrent writer and reader), then half-close and expect EOF.
pub async fn roundtrip(s: cirquora_tunstack::core::SocketStream, data: Vec<u8>) -> Vec<u8> {
    let (mut r, mut w) = tokio::io::split(s);
    let d = data.clone();
    let writer = tokio::spawn(async move {
        w.write_all(&d).await.unwrap();
        w.shutdown().await.unwrap();
        w
    });
    let mut got = Vec::with_capacity(data.len());
    r.read_to_end(&mut got).await.unwrap();
    let _w = writer.await.unwrap();
    got
}

// ---------------------------------------------------------------- raw packet builders

pub fn v4_packet(
    src: std::net::Ipv4Addr,
    dst: std::net::Ipv4Addr,
    proto: IpProtocol,
    payload: &[u8],
) -> Vec<u8> {
    let repr = Ipv4Repr {
        src_addr: src,
        dst_addr: dst,
        next_header: proto,
        payload_len: payload.len(),
        hop_limit: 64,
    };
    let mut buf = vec![0u8; 20 + payload.len()];
    let mut p = Ipv4Packet::new_unchecked(&mut buf[..]);
    repr.emit(&mut p, &ChecksumCapabilities::default());
    p.payload_mut().copy_from_slice(payload);
    buf
}

pub fn tcp_syn(src: SocketAddr, dst: SocketAddr) -> Vec<u8> {
    let repr = TcpRepr {
        src_port: src.port(),
        dst_port: dst.port(),
        control: TcpControl::Syn,
        seq_number: TcpSeqNumber(1000),
        ack_number: None,
        window_len: 8192,
        window_scale: None,
        max_seg_size: Some(1460),
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload: &[],
    };
    let mut seg = vec![0u8; repr.buffer_len()];
    let mut t = TcpPacket::new_unchecked(&mut seg[..]);
    repr.emit(
        &mut t,
        &IpAddress::from(src.ip()),
        &IpAddress::from(dst.ip()),
        &ChecksumCapabilities::default(),
    );
    match (src.ip(), dst.ip()) {
        (IpAddr::V4(s), IpAddr::V4(d)) => v4_packet(s, d, IpProtocol::Tcp, &seg),
        (IpAddr::V6(s), IpAddr::V6(d)) => {
            let r = Ipv6Repr {
                src_addr: s,
                dst_addr: d,
                next_header: IpProtocol::Tcp,
                payload_len: seg.len(),
                hop_limit: 64,
            };
            let mut buf = vec![0u8; 40 + seg.len()];
            let mut p = Ipv6Packet::new_unchecked(&mut buf[..]);
            r.emit(&mut p);
            p.payload_mut().copy_from_slice(&seg);
            buf
        }
        _ => panic!("mixed families"),
    }
}

pub fn udp(src: SocketAddr, dst: SocketAddr, data: &[u8]) -> Vec<u8> {
    use smoltcp::wire::{UdpPacket, UdpRepr};
    let repr = UdpRepr {
        src_port: src.port(),
        dst_port: dst.port(),
    };
    let mut seg = vec![0u8; 8 + data.len()];
    let mut u = UdpPacket::new_unchecked(&mut seg[..]);
    repr.emit(
        &mut u,
        &IpAddress::from(src.ip()),
        &IpAddress::from(dst.ip()),
        data.len(),
        |p| p.copy_from_slice(data),
        &ChecksumCapabilities::default(),
    );
    match (src.ip(), dst.ip()) {
        (IpAddr::V4(s), IpAddr::V4(d)) => v4_packet(s, d, IpProtocol::Udp, &seg),
        _ => panic!("v4 only"),
    }
}

pub fn icmp_echo(src: std::net::Ipv4Addr, dst: std::net::Ipv4Addr) -> Vec<u8> {
    // type 8 code 0, checksum computed by hand
    let mut m = vec![8u8, 0, 0, 0, 0, 1, 0, 1, b'p', b'i', b'n', b'g'];
    let mut sum: u32 = 0;
    for c in m.chunks(2) {
        sum += u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]) as u32;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    let ck = !(sum as u16);
    m[2..4].copy_from_slice(&ck.to_be_bytes());
    v4_packet(src, dst, IpProtocol::Icmp, &m)
}

/// IPv4 TCP segment with valid checksums and arbitrary control bits / numbers (state-machine fuzzing).
pub fn tcp_seg(
    src: SocketAddr,
    dst: SocketAddr,
    control: TcpControl,
    seq: i32,
    ack: Option<i32>,
    payload: &[u8],
) -> Vec<u8> {
    let repr = TcpRepr {
        src_port: src.port(),
        dst_port: dst.port(),
        control,
        seq_number: TcpSeqNumber(seq),
        ack_number: ack.map(TcpSeqNumber),
        window_len: 4096,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload,
    };
    let mut seg = vec![0u8; repr.buffer_len()];
    let mut t = TcpPacket::new_unchecked(&mut seg[..]);
    repr.emit(
        &mut t,
        &IpAddress::from(src.ip()),
        &IpAddress::from(dst.ip()),
        &ChecksumCapabilities::default(),
    );
    match (src.ip(), dst.ip()) {
        (IpAddr::V4(s), IpAddr::V4(d)) => v4_packet(s, d, IpProtocol::Tcp, &seg),
        _ => panic!("v4 only"),
    }
}
