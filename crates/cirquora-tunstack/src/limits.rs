//! Resource limits and counters of the stack.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cirquora_core::Ipv6Policy;

/// Hard bounds. Worst-case memory is about `max_flows * (tcp_rx_buf + tcp_tx_buf)` plus small constant overheads
/// (`16 MiB` of that is pre-reserved by nothing: buffers are allocated lazily by the allocator when touched).
#[derive(Clone, Debug)]
pub struct StackLimits {
    /// TUN MTU. Our TCP MSS is `mtu - 40` (IPv4) / `mtu - 60` (IPv6) (MSS clamping: we never advertise more).
    pub mtu: usize,
    /// Maximum simultaneous TCP flows (including half-open and closing). Excess SYNs are answered with RST.
    pub max_flows: usize,
    /// Maximum flows still in the handshake (SYN-flood bound). Excess SYNs are silently dropped.
    pub max_half_open: usize,
    /// Per-flow smoltcp receive buffer (client -> us), also the advertised window ceiling.
    pub tcp_rx_buf: usize,
    /// Per-flow smoltcp send buffer (us -> client).
    pub tcp_tx_buf: usize,
    /// Handshake must finish within this time or the half-open flow is dropped.
    pub handshake_timeout: Duration,
    /// The flow handler (outbound connect) must answer within this time, else RST.
    pub connect_timeout: Duration,
    /// A flow without any traffic in either direction for this long is reset.
    pub idle_timeout: Duration,
    /// A flow the application side has already released (closing) is reset after this long.
    pub closing_timeout: Duration,
    /// Maximum simultaneous UDP/53 queries being answered; excess queries are dropped (counted).
    pub max_dns_inflight: usize,
    /// Timeout for one DNS answer.
    pub dns_timeout: Duration,
    /// IPv6 handling: `Block` drops and counts everything, `Route` carries TCP over IPv6 like IPv4.
    pub ipv6: Ipv6Policy,
    /// Address of the stack on the TUN interface (any destination is accepted regardless; this is only the gateway).
    pub local_v4: Ipv4Addr,
    pub local_v6: Ipv6Addr,
}

impl Default for StackLimits {
    fn default() -> Self {
        Self {
            mtu: 1500,
            max_flows: 1024,
            max_half_open: 256,
            tcp_rx_buf: 32 * 1024,
            tcp_tx_buf: 32 * 1024,
            handshake_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(300),
            closing_timeout: Duration::from_secs(15),
            max_dns_inflight: 64,
            dns_timeout: Duration::from_secs(10),
            ipv6: Ipv6Policy::Block,
            local_v4: Ipv4Addr::new(198, 18, 0, 1),
            local_v6: Ipv6Addr::new(0xfd00, 0xc1c, 0, 0, 0, 0, 0, 1),
        }
    }
}

impl StackLimits {
    pub fn validate(&self) -> Result<(), String> {
        if !(576..=9000).contains(&self.mtu) {
            return Err(format!("mtu {} out of range 576..=9000", self.mtu));
        }
        if self.max_flows == 0 || self.max_flows > 1_000_000 {
            return Err("max_flows must be 1..=1_000_000".into());
        }
        if self.max_half_open == 0 {
            return Err("max_half_open must be > 0".into());
        }
        if self.tcp_rx_buf < 2048
            || self.tcp_tx_buf < 2048
            || self.tcp_rx_buf > (1 << 30)
            || self.tcp_tx_buf > (1 << 30)
        {
            return Err("tcp buffers must be 2 KiB..=1 GiB".into());
        }
        if self.max_dns_inflight == 0 {
            return Err("max_dns_inflight must be > 0".into());
        }
        Ok(())
    }
}

macro_rules! stats {
    ($($(#[$m:meta])* $name:ident),* $(,)?) => {
        /// Live counters (lock-free). Take a [`StatsSnapshot`] to read them consistently enough for display.
        #[derive(Default)]
        pub struct StackStats { $($(#[$m])* pub $name: AtomicU64,)* }
        /// Plain copy of [`StackStats`].
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct StatsSnapshot { $($(#[$m])* pub $name: u64,)* }
        impl StackStats {
            pub fn snapshot(&self) -> StatsSnapshot {
                StatsSnapshot { $($name: self.$name.load(Ordering::Relaxed),)* }
            }
        }
    };
}

stats! {
    /// Packets read from the device.
    rx_packets,
    /// Packets written to the device.
    tx_packets,
    rx_bytes,
    tx_bytes,
    /// UDP datagrams (other than DNS) dropped: the UDP block policy.
    blocked_udp_packets,
    /// ICMP / ICMPv6 packets dropped (no echo to arbitrary hosts).
    blocked_icmp_packets,
    /// IPv6 packets dropped by `Ipv6Policy::Block`.
    blocked_ipv6_packets,
    /// IP packets of other protocols dropped.
    blocked_other_packets,
    /// Truncated / inconsistent / unparsable packets.
    malformed_packets,
    bad_checksum_packets,
    /// IP fragments (dropped: no reassembly, see crate docs) and IPv6 packets with extension headers.
    fragments_dropped,
    ttl_expired_packets,
    flows_accepted,
    /// SYNs answered with RST because `max_flows` was reached.
    flows_rejected_limit,
    /// SYNs silently dropped because `max_half_open` was reached.
    syn_dropped,
    handshake_timeouts,
    idle_timeouts,
    /// Flows reset because the handler failed or timed out.
    handler_errors,
    /// Currently tracked flows (gauge).
    flows_active,
    dns_udp_queries,
    dns_tcp_queries,
    /// UDP DNS queries dropped (in-flight limit, oversize query/answer, no answer).
    dns_dropped,
}
