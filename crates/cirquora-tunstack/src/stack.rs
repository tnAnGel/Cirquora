//! The driver: reads packets from the device, classifies them, runs the TCP engine, delivers flows.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp;
use smoltcp::wire::IpListenEndpoint;
use tokio::io::{copy_bidirectional_with_sizes, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Semaphore};
use tokio::time::{timeout, Instant as TokioInstant};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::core::{Core, FlowEntry, FlowMeta, Shared, SocketStream};
use crate::device::TunDevice;
use crate::handler::{DnsHandler, FlowHandler, TcpFlowInfo};
use crate::limits::{StackLimits, StackStats};
use crate::packet::{build_udp, classify, DropReason, FlowKey, Verdict};

const BATCH: usize = 32;
const SWEEP: Duration = Duration::from_millis(250);
const RX_QUEUE_CAP: usize = 1024;
/// After this many empty reads in a row the stack backs off by 1 ms per read.
pub const EMPTY_READS_BEFORE_BACKOFF: u32 = 64;
/// After this many empty reads in a row (no real packet between) the device is declared closed.
pub const MAX_CONSECUTIVE_EMPTY_READS: u32 = 5_000;

/// The userspace stack. Cheap to construct; `run` drives one device until it closes or is cancelled.
pub struct Stack {
    handler: Arc<dyn FlowHandler>,
    dns: Arc<dyn DnsHandler>,
    limits: StackLimits,
    stats: Arc<StackStats>,
    next_id: Arc<AtomicU64>,
}

enum Event {
    Packet(io::Result<usize>),
    Wake,
    Dns(Option<Vec<u8>>),
    Cancel,
}

impl Stack {
    pub fn new(
        handler: Arc<dyn FlowHandler>,
        dns: Arc<dyn DnsHandler>,
        limits: StackLimits,
    ) -> io::Result<Self> {
        limits
            .validate()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        Ok(Self {
            handler,
            dns,
            limits,
            stats: Arc::new(StackStats::default()),
            next_id: Arc::new(AtomicU64::new(1)),
        })
    }

    /// Live counters (e.g. `blocked_udp_packets`).
    pub fn stats(&self) -> Arc<StackStats> {
        self.stats.clone()
    }

    pub fn limits(&self) -> &StackLimits {
        &self.limits
    }

    /// Serve `device` until it reports EOF, `cancel` fires, or it fails. Open flows are reset on return.
    pub async fn run<D: TunDevice>(
        &self,
        mut device: D,
        cancel: CancellationToken,
    ) -> io::Result<()> {
        let mut limits = self.limits.clone();
        limits.mtu = limits.mtu.min(device.mtu());
        let shared = Shared::new(&limits, true, limits.local_v4, limits.local_v6);
        let (dns_tx, mut dns_rx) = mpsc::channel::<Vec<u8>>(256);
        let ctx = Ctx {
            shared: shared.clone(),
            handler: self.handler.clone(),
            dns: self.dns.clone(),
            limits: limits.clone(),
            stats: self.stats.clone(),
            next_id: self.next_id.clone(),
            dns_sem: Arc::new(Semaphore::new(limits.max_dns_inflight)),
            dns_tx,
        };
        let mut buf = vec![0u8; 65_536];
        let mut out: Vec<Vec<u8>> = Vec::new();
        let mut empty_reads = 0u32;
        let mut wake_at = TokioInstant::now() + SWEEP;
        let mut next_sweep = TokioInstant::now() + SWEEP;
        let result = loop {
            let ev = tokio::select! {
                biased;
                _ = cancel.cancelled() => Event::Cancel,
                r = device.read_packet(&mut buf) => Event::Packet(r),
                _ = shared.notify.notified() => Event::Wake,
                d = dns_rx.recv() => Event::Dns(d),
                _ = tokio::time::sleep_until(wake_at) => Event::Wake,
            };
            let mut batch: Vec<Vec<u8>> = Vec::new();
            match ev {
                Event::Cancel => break Ok(()),
                Event::Dns(Some(p)) => out.push(p),
                Event::Dns(None) | Event::Wake => {}
                Event::Packet(Ok(0)) => {
                    // Empty read: not EOF. Bounded spin protection: back off, and after a long run of
                    // nothing but empty reads treat the device as closed.
                    empty_reads += 1;
                    if empty_reads >= MAX_CONSECUTIVE_EMPTY_READS {
                        break Ok(());
                    }
                    if empty_reads >= EMPTY_READS_BEFORE_BACKOFF {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    } else {
                        tokio::task::yield_now().await;
                    }
                    continue;
                }
                Event::Packet(Err(e)) => match e.kind() {
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => {}
                    io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::NotConnected => break Ok(()),
                    _ => break Err(e),
                },
                Event::Packet(Ok(n)) => {
                    empty_reads = 0;
                    batch.push(buf[..n].to_vec());
                    while batch.len() < BATCH {
                        match device.read_packet(&mut buf).now_or_never() {
                            Some(Ok(n)) if n > 0 => batch.push(buf[..n].to_vec()),
                            _ => break,
                        }
                    }
                }
            }
            if !batch.is_empty() {
                ctx.ingest(batch);
            }
            // Run the engine and flush output until quiescent (bounded).
            let mut err = None;
            for _ in 0..16 {
                let (pkts, spawns) = ctx.cycle(&mut out);
                for (info, stream) in spawns {
                    ctx.spawn_flow(info, stream);
                }
                if pkts.is_empty() {
                    break;
                }
                if let Err(e) = ctx.write_all(&mut device, pkts).await {
                    err = Some(e);
                    break;
                }
            }
            if let Some(e) = err {
                break Err(e);
            }
            let now = TokioInstant::now();
            if now >= next_sweep {
                ctx.sweep();
                next_sweep = now + SWEEP;
            }
            wake_at = (now + ctx.next_delay()).min(next_sweep);
        };
        // Tear down: reset everything still open.
        {
            let mut core = shared.lock();
            let handles: Vec<SocketHandle> = core.flows.values().map(|f| f.handle).collect();
            for h in handles {
                core.sockets.get_mut::<tcp::Socket>(h).abort();
            }
        }
        result
    }
}

struct Ctx {
    shared: Arc<Shared>,
    handler: Arc<dyn FlowHandler>,
    dns: Arc<dyn DnsHandler>,
    limits: StackLimits,
    stats: Arc<StackStats>,
    next_id: Arc<AtomicU64>,
    dns_sem: Arc<Semaphore>,
    dns_tx: mpsc::Sender<Vec<u8>>,
}

fn inc(c: &AtomicU64) {
    c.fetch_add(1, Ordering::Relaxed);
}

enum Admit {
    /// Continue: queue the packet for the engine.
    Pass,
    /// Discard silently.
    Drop,
}

impl Ctx {
    fn count_drop(&self, r: DropReason) {
        let s = &self.stats;
        inc(match r {
            DropReason::Malformed => &s.malformed_packets,
            DropReason::BadChecksum => &s.bad_checksum_packets,
            DropReason::Fragment => &s.fragments_dropped,
            DropReason::TtlExpired => &s.ttl_expired_packets,
            DropReason::Udp => &s.blocked_udp_packets,
            DropReason::Icmp => &s.blocked_icmp_packets,
            DropReason::Ipv6Blocked => &s.blocked_ipv6_packets,
            DropReason::OtherProtocol => &s.blocked_other_packets,
        });
    }

    fn ingest(&self, batch: Vec<Vec<u8>>) {
        let mut core = self.shared.lock();
        let now = self.shared.smol_now();
        let now_ms = self.shared.now_ms();
        for pkt in batch {
            self.stats.rx_packets.fetch_add(1, Ordering::Relaxed);
            self.stats
                .rx_bytes
                .fetch_add(pkt.len() as u64, Ordering::Relaxed);
            match classify(&pkt, self.limits.ipv6) {
                Verdict::Drop(r) => self.count_drop(r),
                Verdict::Dns { src, dst, payload } => self.dns_udp(src, dst, payload),
                Verdict::Tcp { key, syn } => {
                    if syn && !core.flows.contains_key(&key) {
                        if let Admit::Drop = self.admit(&mut core, key, now, now_ms) {
                            continue;
                        }
                    }
                    if let Some(f) = core.flows.get(&key) {
                        f.meta.last_activity_ms.store(now_ms, Ordering::Relaxed);
                    }
                    if core.dev.rx.len() >= RX_QUEUE_CAP {
                        continue; // overload: drop (TCP will retransmit)
                    }
                    core.dev.rx.push_back(pkt);
                }
            }
        }
    }

    /// Create a per-SYN listener bound to exactly this destination. The SYN is queued right after everything
    /// earlier was processed, so the engine binds the listener to this very client.
    fn admit(
        &self,
        core: &mut Core,
        key: FlowKey,
        now: smoltcp::time::Instant,
        now_ms: u64,
    ) -> Admit {
        if core.flows.len() >= self.limits.max_flows {
            inc(&self.stats.flows_rejected_limit);
            return Admit::Pass; // no listener: the engine answers with RST
        }
        if core.pending.len() >= self.limits.max_half_open {
            inc(&self.stats.syn_dropped);
            return Admit::Drop;
        }
        drain_ingress(core, now);
        if !core.dev.rx.is_empty() {
            inc(&self.stats.syn_dropped);
            return Admit::Drop;
        }
        let mut sock = Core::new_tcp_socket(self.limits.tcp_rx_buf, self.limits.tcp_tx_buf);
        sock.set_timeout(Some(smoltcp::time::Duration::from_secs(60)));
        let ep = IpListenEndpoint {
            addr: Some(key.dst.ip().into()),
            port: key.dst.port(),
        };
        if sock.listen(ep).is_err() {
            inc(&self.stats.malformed_packets);
            return Admit::Drop;
        }
        let handle = core.sockets.add(sock);
        core.flows.insert(
            key,
            FlowEntry {
                handle,
                id: self.next_id.fetch_add(1, Ordering::Relaxed),
                meta: Arc::new(FlowMeta {
                    last_activity_ms: AtomicU64::new(now_ms),
                    released: Default::default(),
                }),
                dispatched: false,
                created_ms: now_ms,
            },
        );
        core.pending.push(key);
        Admit::Pass
    }

    /// Process queued ingress and egress; returns packets to write and newly accepted flows.
    fn cycle(&self, out: &mut Vec<Vec<u8>>) -> (Vec<Vec<u8>>, Vec<(TcpFlowInfo, SocketStream)>) {
        let mut spawns = Vec::new();
        let mut core = self.shared.lock();
        let now = self.shared.smol_now();
        core.poll(now);
        let now_ms = self.shared.now_ms();
        core.reap_closing(now_ms);
        let pending = std::mem::take(&mut core.pending);
        let mut keep = Vec::with_capacity(pending.len());
        for key in pending {
            let Some(e) = core.flows.get(&key) else {
                continue;
            };
            let (handle, created) = (e.handle, e.created_ms);
            let state = core.sockets.get::<tcp::Socket>(handle).state();
            match state {
                tcp::State::Listen | tcp::State::SynReceived => {
                    let age = now_ms.saturating_sub(created);
                    // A listener that survived its own SYN was ignored by the engine: drop it.
                    let stale_listen = state == tcp::State::Listen && age > 50;
                    if stale_listen || age > self.limits.handshake_timeout.as_millis() as u64 {
                        if !stale_listen {
                            inc(&self.stats.handshake_timeouts);
                        }
                        remove_flow(&mut core, key);
                    } else {
                        keep.push(key);
                    }
                }
                tcp::State::Closed => remove_flow(&mut core, key),
                _ => {
                    let Some(e) = core.flows.get_mut(&key) else {
                        continue;
                    };
                    e.dispatched = true;
                    let info = TcpFlowInfo {
                        id: e.id,
                        src: key.src,
                        dst: key.dst,
                        accepted_at: std::time::Instant::now(),
                    };
                    let stream =
                        SocketStream::new(self.shared.clone(), handle, e.meta.clone(), key);
                    inc(&self.stats.flows_accepted);
                    spawns.push((info, stream));
                }
            }
        }
        core.pending = keep;
        self.stats
            .flows_active
            .store(core.flows.len() as u64, Ordering::Relaxed);
        let mut pkts = std::mem::take(&mut core.dev.tx);
        drop(core);
        pkts.append(out);
        (pkts, spawns)
    }

    fn next_delay(&self) -> Duration {
        let mut core = self.shared.lock();
        let now = self.shared.smol_now();
        let Core { iface, sockets, .. } = &mut *core;
        match iface.poll_at(now, sockets) {
            Some(t) if t > now => Duration::from_micros((t - now).micros()),
            Some(_) => Duration::from_millis(1),
            None => SWEEP,
        }
        .min(SWEEP)
    }

    async fn write_all<D: TunDevice>(&self, dev: &mut D, pkts: Vec<Vec<u8>>) -> io::Result<()> {
        for p in pkts {
            match dev.write_packet(&p).await {
                Ok(()) => {
                    self.stats.tx_packets.fetch_add(1, Ordering::Relaxed);
                    self.stats
                        .tx_bytes
                        .fetch_add(p.len() as u64, Ordering::Relaxed);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::BrokenPipe
                            | io::ErrorKind::NotConnected
                            | io::ErrorKind::UnexpectedEof
                    ) =>
                {
                    return Err(e)
                }
                Err(e) => warn!("tun write failed: {e}"),
            }
        }
        Ok(())
    }

    /// Idle / closing timeouts and reaping of released flows.
    fn sweep(&self) {
        let mut core = self.shared.lock();
        let now_ms = self.shared.now_ms();
        let idle = self.limits.idle_timeout.as_millis() as u64;
        let closing = self.limits.closing_timeout.as_millis() as u64;
        let mut reap = Vec::new();
        let mut abort = Vec::new();
        for (key, e) in core.flows.iter() {
            if !e.dispatched {
                continue;
            }
            let state = core.sockets.get::<tcp::Socket>(e.handle).state();
            let released = e.meta.released.load(Ordering::Acquire);
            let quiet = now_ms.saturating_sub(e.meta.last_activity_ms.load(Ordering::Relaxed));
            if released
                && (state == tcp::State::Closed
                    || (state == tcp::State::TimeWait && quiet > crate::core::TIME_WAIT_GRACE_MS))
            {
                reap.push(*key);
            } else if released && quiet > closing {
                abort.push((e.handle, false));
            } else if !released && quiet > idle && state != tcp::State::Closed {
                abort.push((e.handle, true));
            }
        }
        for (h, count) in abort {
            core.sockets.get_mut::<tcp::Socket>(h).abort();
            if count {
                inc(&self.stats.idle_timeouts);
            }
        }
        for k in reap {
            remove_flow(&mut core, k);
        }
        self.stats
            .flows_active
            .store(core.flows.len() as u64, Ordering::Relaxed);
        drop(core);
        self.shared.notify.notify_one();
    }

    fn spawn_flow(&self, info: TcpFlowInfo, mut stream: SocketStream) {
        let handler = self.handler.clone();
        let dns = self.dns.clone();
        let stats = self.stats.clone();
        let connect_timeout = self.limits.connect_timeout;
        let dns_timeout = self.limits.dns_timeout;
        let idle = self.limits.idle_timeout;
        tokio::spawn(async move {
            if info.dst.port() == 53 {
                dns_over_tcp(&mut stream, dns.as_ref(), &stats, dns_timeout, idle).await;
                return;
            }
            debug!(flow = info.id, src = %info.src, dst = %info.dst, "tcp flow accepted");
            match timeout(connect_timeout, handler.on_tcp(info)).await {
                Ok(Ok(mut upstream)) => {
                    if copy_bidirectional_with_sizes(
                        &mut stream,
                        &mut upstream,
                        16 * 1024,
                        16 * 1024,
                    )
                    .await
                    .is_err()
                    {
                        stream.abort();
                    }
                }
                _ => {
                    inc(&stats.handler_errors);
                    stream.abort();
                }
            }
        });
    }

    fn dns_udp(&self, src: SocketAddr, dst: SocketAddr, payload: Vec<u8>) {
        let Ok(permit) = self.dns_sem.clone().try_acquire_owned() else {
            inc(&self.stats.dns_dropped);
            return;
        };
        inc(&self.stats.dns_udp_queries);
        let (dns, tx, stats) = (self.dns.clone(), self.dns_tx.clone(), self.stats.clone());
        let (mtu, to) = (self.limits.mtu, self.limits.dns_timeout);
        tokio::spawn(async move {
            let _permit = permit;
            match timeout(to, dns.answer(payload)).await {
                Ok(Some(ans)) => match build_udp(dst, src, &ans, mtu) {
                    Some(pkt) => {
                        let _ = tx.send(pkt).await;
                    }
                    None => inc(&stats.dns_dropped),
                },
                _ => inc(&stats.dns_dropped),
            }
        });
    }
}

fn drain_ingress(core: &mut Core, now: smoltcp::time::Instant) {
    use smoltcp::iface::PollIngressSingleResult as R;
    let Core {
        iface,
        sockets,
        dev,
        ..
    } = core;
    while !dev.rx.is_empty() {
        if let R::None = iface.poll_ingress_single(now, dev, sockets) {
            break;
        }
    }
}

fn remove_flow(core: &mut Core, key: FlowKey) {
    if let Some(e) = core.flows.remove(&key) {
        core.sockets.remove(e.handle);
    }
}

/// DNS over TCP (RFC 1035 section 4.2.2): 2-byte length prefix, sequential queries per connection.
async fn dns_over_tcp(
    s: &mut SocketStream,
    dns: &dyn DnsHandler,
    stats: &StackStats,
    to: Duration,
    idle: Duration,
) {
    let idle = idle.min(Duration::from_secs(30));
    loop {
        let mut len = [0u8; 2];
        match timeout(idle, s.read_exact(&mut len)).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                let _ = s.shutdown().await;
                return;
            }
            _ => {
                s.abort();
                return;
            }
        }
        let n = u16::from_be_bytes(len) as usize;
        if n == 0 || n > 4096 {
            s.abort();
            return;
        }
        let mut q = vec![0u8; n];
        if !matches!(timeout(idle, s.read_exact(&mut q)).await, Ok(Ok(_))) {
            s.abort();
            return;
        }
        inc(&stats.dns_tcp_queries);
        match timeout(to, dns.answer_tcp(q)).await {
            Ok(Some(a)) if a.len() <= u16::MAX as usize => {
                let mut msg = Vec::with_capacity(a.len() + 2);
                msg.extend_from_slice(&(a.len() as u16).to_be_bytes());
                msg.extend_from_slice(&a);
                if s.write_all(&msg).await.is_err() {
                    s.abort();
                    return;
                }
            }
            _ => {
                inc(&stats.dns_dropped);
                let _ = s.shutdown().await;
                return;
            }
        }
    }
}
