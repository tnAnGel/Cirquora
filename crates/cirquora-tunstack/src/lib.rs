//! Userspace TCP/IP stack for system mode.
//!
//! Reads raw IP packets from a [`TunDevice`], terminates every TCP flow locally and hands each accepted flow
//! to a [`FlowHandler`] (the orchestrator maps it to `LanePool::pick` + `engine.connect`), pumping bytes both
//! ways with half-close. DNS (port 53, UDP and TCP) goes to a [`DnsHandler`]. Everything else is policy:
//!
//! | traffic | behaviour | counter |
//! |---|---|---|
//! | TCP (any dst) | terminated locally, one flow per SYN | `flows_accepted` |
//! | UDP port 53 | answered by [`DnsHandler`] (bounded in-flight) | `dns_udp_queries` |
//! | TCP port 53 | length-prefixed DNS over TCP, never reaches the flow handler | `dns_tcp_queries` |
//! | other UDP | dropped | `blocked_udp_packets` |
//! | ICMP / ICMPv6 | dropped (no echo to arbitrary hosts, none to us) | `blocked_icmp_packets` |
//! | IPv6 | `Ipv6Policy::Block`: dropped; `Route`: TCP like IPv4 | `blocked_ipv6_packets` |
//! | IP fragments, IPv6 extension headers | dropped (no reassembly: see below) | `fragments_dropped` |
//! | bad IP/TCP/UDP checksum, TTL 0, runt/inconsistent | dropped | `bad_checksum_packets`, `ttl_expired_packets`, `malformed_packets` |
//!
//! # Why `smoltcp` directly (decision record)
//!
//! Evidence gathered 2026-12-04 from crates.io:
//!
//! | candidate | version / updated | licence | MSRV | notes |
//! |---|---|---|---|---|
//! | `smoltcp` | 0.14.0, 2026-08 | 0BSD (already in `deny.toml`) | 1.91 (workspace 1.94) | ~11.5M downloads, widely used, `no_std`-grade code, no `unsafe` needed by us |
//! | `ipstack` | 1.0.1, 2026-07 | Apache-2.0 | unstated | ~130k downloads, owns its own TCP state machine, tokio-native but young |
//! | `netstack-smoltcp` | 0.2.5, 2026-11 | MIT OR Apache-2.0 | 1.91 | ~260k downloads, is smoltcp plus a tokio wrapper pre-0.3 |
//!
//! `smoltcp` was chosen directly: the most mature and best-reviewed TCP implementation of the three, permissive
//! licence already allowed, MSRV fits. `netstack-smoltcp` adds an API we cannot bound the way this stack requires
//! (per-flow buffers, flow and half-open caps, our RST-on-handler-error and idle policy) and is a small pre-1.0
//! layer over the same engine; `ipstack` would mean trusting a younger TCP implementation. smoltcp is poll based, so this
//! crate adds the tokio integration: one driver task owns the interface, application tasks read and write
//! smoltcp's own socket buffers directly (single buffering; a full send buffer makes `poll_write` pending, an
//! unread receive buffer closes the TCP window = backpressure; wakers come from smoltcp).
//!
//! # Design notes and limits
//!
//! * **Any-IP**: the interface accepts every destination. For each SYN the driver creates a one-shot listening
//!   socket bound to exactly that destination, queues the SYN, and the flow is delivered when the handshake is
//!   complete. The local handshake therefore finishes *before* the handler runs; a handler error results in
//!   RST (the application sees connect succeed, then a reset; unavoidable without holding the SYN-ACK).
//! * **Bounds** ([`StackLimits`]): `max_flows` (excess SYN: RST), `max_half_open` (excess SYN: silently dropped,
//!   SYN-flood bound), handshake / handler / idle / closing timeouts, per-flow `tcp_rx_buf` + `tcp_tx_buf`
//!   (default 32 KiB + 32 KiB; worst case about `max_flows * 64 KiB` = 64 MiB at the default 1024 flows), RX queue
//!   cap, at most 64 in-flight DNS queries, DNS payload cap 4 KiB. No unbounded queue exists.
//! * **MSS / MTU**: MTU 1500 default; smoltcp advertises `MTU - 40` (`- 60` IPv6) and never sends larger
//!   segments, so the TUN never sees an oversize packet. UDP DNS answers larger than the MTU are dropped (we
//!   never fragment); the handler should truncate (TC bit).
//! * **Fragments**: dropped, not reassembled. TCP over a TUN with DF set and MSS clamped does not fragment, and
//!   reassembly is a classic memory/evasion surface. This is a documented compatibility trade-off.
//! * **Checksums** are verified before smoltcp sees a packet (kernels may hand a TUN packets with offloaded,
//!   not-yet-computed checksums; the privileged helper must therefore disable checksum offload on the TUN or
//!   the stack will count them as `bad_checksum_packets`).
//! * **Panics**: all parsing uses smoltcp's checked wire accessors; `proptest` fuzzing (random bytes, mutated
//!   packets, valid-checksum random TCP segments against live flows) found no panic.
//! * smoltcp quirk worked around: a socket closed while data is still queued ignores pure window updates in
//!   LAST-ACK and stalls for the 1 s zero-window probe. `shutdown` therefore defers the FIN until the send queue
//!   is fully acknowledged (`Core::flush_closes`).
//! * `unsafe`: none in this crate. The fd device uses `rustix` (safe API) and tokio `AsyncFd`.
//!
//! # Measured performance
//!
//! `cargo run --release -p cirquora-tunstack --example bench` (Apple M3 Max, 16 cores, macOS, tokio 4 workers,
//! 2026-12-04, 3 runs each). The path is host smoltcp -> in-memory device -> this stack -> echo handler -> back,
//! i.e. TWO smoltcp stacks on one machine; no real TUN, no Tor. Numbers are payload MB/s and a lower bound for
//! the stack alone, an upper bound for any real deployment (a real TUN adds a syscall per packet, Tor is far
//! slower):
//!
//! | per-flow buffers | one flow, 256 MiB up and 256 MiB echoed down |
//! |---|---|
//! | 32 KiB (default) | 875-896 MB/s per direction (1.75-1.79 GB/s total) |
//! | 64 KiB | 964-1053 MB/s per direction |
//! | 256 KiB | 1339-1385 MB/s per direction |
//!
//! | flow rate (connect, 100 B echo, close) | measured |
//! |---|---|
//! | 1 concurrent | 8.8-9.2k flows/s |
//! | 64 concurrent | 12.3-14.1k flows/s |
//!
//! Tests (`cargo test -p cirquora-tunstack`): 8 MiB echo with half-close, 1000 concurrent flows with data
//! integrity, RST on handler error, both half-close directions, backpressure (writer stalls, bounded buffering),
//! flow limit + recovery, idle reset, UDP/DNS dispatch, DNS over TCP, ICMP/UDP/IPv6/fragment/checksum policy,
//! SYN-flood bound, fd-backed device over a datagram socket pair, and proptest fuzzing.

pub mod core;
pub mod device;
pub mod handler;
pub mod limits;
pub mod packet;
pub mod stack;
pub mod testkit;

#[cfg(unix)]
pub use device::{FdFraming, FdTun};
pub use device::{MemTun, TunDevice};
pub use handler::{DnsHandler, FlowHandler, TcpFlowInfo};
pub use limits::{StackLimits, StackStats, StatsSnapshot};
pub use stack::{Stack, EMPTY_READS_BEFORE_BACKOFF, MAX_CONSECUTIVE_EMPTY_READS};
