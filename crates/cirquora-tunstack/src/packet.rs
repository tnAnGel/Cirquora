//! Pure, panic-free packet classification and construction (the fuzzable surface).
//!
//! Every inbound packet is classified here BEFORE it reaches smoltcp: checksums are verified, fragments,
//! ICMP, non-DNS UDP and (by policy) IPv6 are dropped with a reason that the stack counts.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use cirquora_core::Ipv6Policy;
use smoltcp::phy::ChecksumCapabilities;
use smoltcp::wire::{
    IpAddress, IpProtocol, Ipv4Packet, Ipv4Repr, Ipv6Packet, Ipv6Repr, TcpPacket, UdpPacket,
    UdpRepr, IPV4_HEADER_LEN, IPV6_HEADER_LEN, UDP_HEADER_LEN,
};

/// Identity of a TCP flow as seen from the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub src: SocketAddr,
    pub dst: SocketAddr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    Malformed,
    BadChecksum,
    Fragment,
    TtlExpired,
    Udp,
    Icmp,
    Ipv6Blocked,
    OtherProtocol,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Hand to the TCP engine. `syn` is true for a connection-opening segment (SYN without ACK/RST).
    Tcp {
        key: FlowKey,
        syn: bool,
    },
    /// A DNS query datagram (UDP port 53). `payload` is the DNS message.
    Dns {
        src: SocketAddr,
        dst: SocketAddr,
        payload: Vec<u8>,
    },
    Drop(DropReason),
}

/// Maximum DNS-over-UDP query size we accept.
pub const MAX_DNS_QUERY: usize = 4096;

fn bad_addr_v4(a: Ipv4Addr) -> bool {
    a.is_unspecified() || a.is_multicast() || a.is_broadcast()
}

fn bad_addr_v6(a: Ipv6Addr) -> bool {
    a.is_unspecified() || a.is_multicast()
}

/// Classify one inbound IP packet. Never panics, allocates only for accepted DNS payloads.
pub fn classify(buf: &[u8], ipv6: Ipv6Policy) -> Verdict {
    match buf.first().map(|b| b >> 4) {
        Some(4) => classify_v4(buf),
        Some(6) => {
            if ipv6 == Ipv6Policy::Block {
                return Verdict::Drop(DropReason::Ipv6Blocked);
            }
            classify_v6(buf)
        }
        _ => Verdict::Drop(DropReason::Malformed),
    }
}

fn classify_v4(buf: &[u8]) -> Verdict {
    use DropReason::*;
    let Ok(ip) = Ipv4Packet::new_checked(buf) else {
        return Verdict::Drop(Malformed);
    };
    if !ip.verify_checksum() {
        return Verdict::Drop(BadChecksum);
    }
    if ip.more_frags() || ip.frag_offset() != 0 {
        return Verdict::Drop(Fragment);
    }
    if ip.hop_limit() == 0 {
        return Verdict::Drop(TtlExpired);
    }
    let (src, dst) = (ip.src_addr(), ip.dst_addr());
    let payload = ip.payload();
    match ip.next_header() {
        IpProtocol::Tcp => {
            if bad_addr_v4(src) || bad_addr_v4(dst) {
                return Verdict::Drop(Malformed);
            }
            tcp_verdict(payload, IpAddr::V4(src), IpAddr::V4(dst))
        }
        IpProtocol::Udp => udp_verdict(
            payload,
            IpAddr::V4(src),
            IpAddr::V4(dst),
            bad_addr_v4(src) || bad_addr_v4(dst),
        ),
        IpProtocol::Icmp => Verdict::Drop(Icmp),
        _ => Verdict::Drop(OtherProtocol),
    }
}

fn classify_v6(buf: &[u8]) -> Verdict {
    use DropReason::*;
    let Ok(ip) = Ipv6Packet::new_checked(buf) else {
        return Verdict::Drop(Malformed);
    };
    if ip.hop_limit() == 0 {
        return Verdict::Drop(TtlExpired);
    }
    let (src, dst) = (ip.src_addr(), ip.dst_addr());
    let bad = bad_addr_v6(src) || bad_addr_v6(dst);
    let payload = ip.payload();
    match ip.next_header() {
        IpProtocol::Tcp => {
            if bad {
                return Verdict::Drop(Malformed);
            }
            tcp_verdict(payload, IpAddr::V6(src), IpAddr::V6(dst))
        }
        IpProtocol::Udp => udp_verdict(payload, IpAddr::V6(src), IpAddr::V6(dst), bad),
        IpProtocol::Icmpv6 => Verdict::Drop(Icmp),
        // Fragment header and any other extension header: not supported, dropped (bounded, no reassembly).
        IpProtocol::HopByHop
        | IpProtocol::Ipv6Route
        | IpProtocol::Ipv6Frag
        | IpProtocol::Ipv6Opts => Verdict::Drop(Fragment),
        _ => Verdict::Drop(OtherProtocol),
    }
}

fn tcp_verdict(payload: &[u8], src: IpAddr, dst: IpAddr) -> Verdict {
    let Ok(tcp) = TcpPacket::new_checked(payload) else {
        return Verdict::Drop(DropReason::Malformed);
    };
    if tcp.src_port() == 0 || tcp.dst_port() == 0 {
        return Verdict::Drop(DropReason::Malformed);
    }
    if !tcp.verify_checksum(&IpAddress::from(src), &IpAddress::from(dst)) {
        return Verdict::Drop(DropReason::BadChecksum);
    }
    let syn = tcp.syn() && !tcp.ack() && !tcp.rst() && !tcp.fin();
    Verdict::Tcp {
        key: FlowKey {
            src: SocketAddr::new(src, tcp.src_port()),
            dst: SocketAddr::new(dst, tcp.dst_port()),
        },
        syn,
    }
}

fn udp_verdict(payload: &[u8], src: IpAddr, dst: IpAddr, bad_addr: bool) -> Verdict {
    let Ok(udp) = UdpPacket::new_checked(payload) else {
        return Verdict::Drop(DropReason::Malformed);
    };
    if udp.dst_port() != 53 || udp.src_port() == 0 || bad_addr {
        return Verdict::Drop(DropReason::Udp);
    }
    // A zero UDP checksum is legal over IPv4 only.
    let zero_ok = src.is_ipv4();
    let cks_ok = if udp.checksum() == 0 {
        zero_ok
    } else {
        udp.verify_checksum(&IpAddress::from(src), &IpAddress::from(dst))
    };
    if !cks_ok {
        return Verdict::Drop(DropReason::BadChecksum);
    }
    let data = udp.payload();
    if data.is_empty() || data.len() > MAX_DNS_QUERY {
        return Verdict::Drop(DropReason::Udp);
    }
    Verdict::Dns {
        src: SocketAddr::new(src, udp.src_port()),
        dst: SocketAddr::new(dst, udp.dst_port()),
        payload: data.to_vec(),
    }
}

/// Build the IP packet carrying a UDP answer from `from` to `to`. `None` if it would exceed `mtu`
/// (we never fragment) or the address families differ.
pub fn build_udp(from: SocketAddr, to: SocketAddr, data: &[u8], mtu: usize) -> Option<Vec<u8>> {
    let caps = ChecksumCapabilities::default();
    let udp_len = UDP_HEADER_LEN + data.len();
    let repr = UdpRepr {
        src_port: from.port(),
        dst_port: to.port(),
    };
    match (from.ip(), to.ip()) {
        (IpAddr::V4(s), IpAddr::V4(d)) => {
            let total = IPV4_HEADER_LEN + udp_len;
            if total > mtu || total > u16::MAX as usize {
                return None;
            }
            let ip_repr = Ipv4Repr {
                src_addr: s,
                dst_addr: d,
                next_header: IpProtocol::Udp,
                payload_len: udp_len,
                hop_limit: 64,
            };
            let mut buf = vec![0u8; total];
            let mut ip = Ipv4Packet::new_unchecked(&mut buf[..]);
            ip_repr.emit(&mut ip, &caps);
            let mut udp = UdpPacket::new_unchecked(ip.payload_mut());
            repr.emit(
                &mut udp,
                &IpAddress::from(s),
                &IpAddress::from(d),
                data.len(),
                |p| p.copy_from_slice(data),
                &caps,
            );
            Some(buf)
        }
        (IpAddr::V6(s), IpAddr::V6(d)) => {
            let total = IPV6_HEADER_LEN + udp_len;
            if total > mtu || udp_len > u16::MAX as usize {
                return None;
            }
            let ip_repr = Ipv6Repr {
                src_addr: s,
                dst_addr: d,
                next_header: IpProtocol::Udp,
                payload_len: udp_len,
                hop_limit: 64,
            };
            let mut buf = vec![0u8; total];
            let mut ip = Ipv6Packet::new_unchecked(&mut buf[..]);
            ip_repr.emit(&mut ip);
            let mut udp = UdpPacket::new_unchecked(ip.payload_mut());
            repr.emit(
                &mut udp,
                &IpAddress::from(s),
                &IpAddress::from(d),
                data.len(),
                |p| p.copy_from_slice(data),
                &caps,
            );
            Some(buf)
        }
        _ => None,
    }
}
