//! Shared TCP engine state: a smoltcp interface + socket set behind one mutex, plus the AsyncRead/AsyncWrite
//! view of a socket that the application side uses.
//!
//! Application tasks read/write smoltcp's own socket buffers directly (single buffering, natural
//! backpressure: a full send buffer makes `poll_write` pending, an unread receive buffer closes the TCP window).
//! The driver task is the only one that runs `Interface::poll`.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::Instant as StdInstant;

use smoltcp::iface::{Config, Interface, PollResult, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::{HardwareAddress, IpCidr};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::Notify;

use crate::limits::StackLimits;
use crate::packet::FlowKey;

/// How long a released socket in TIME-WAIT is kept so that a delayed final ACK is still sent.
pub(crate) const TIME_WAIT_GRACE_MS: u64 = 100;

/// smoltcp device backed by two queues; the driver moves packets between them and the real `TunDevice`.
pub(crate) struct QueueDevice {
    pub rx: VecDeque<Vec<u8>>,
    pub tx: Vec<Vec<u8>>,
    pub mtu: usize,
    /// Back-pressure towards smoltcp: no transmit tokens once this many packets await the driver.
    pub tx_cap: usize,
}

pub(crate) struct QRx(Vec<u8>);
pub(crate) struct QTx<'a>(&'a mut Vec<Vec<u8>>);

impl RxToken for QRx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for QTx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push(buf);
        r
    }
}

impl Device for QueueDevice {
    type RxToken<'a> = QRx;
    type TxToken<'a> = QTx<'a>;

    fn receive(&mut self, _ts: Instant) -> Option<(QRx, QTx<'_>)> {
        if self.tx.len() >= self.tx_cap {
            return None;
        }
        let p = self.rx.pop_front()?;
        Some((QRx(p), QTx(&mut self.tx)))
    }

    fn transmit(&mut self, _ts: Instant) -> Option<QTx<'_>> {
        if self.tx.len() >= self.tx_cap {
            return None;
        }
        Some(QTx(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = self.mtu;
        c
    }
}

/// Per-flow bookkeeping shared with the application-side stream (no core lock needed to touch it).
pub(crate) struct FlowMeta {
    pub last_activity_ms: AtomicU64,
    pub released: AtomicBool,
}

pub(crate) struct FlowEntry {
    pub handle: SocketHandle,
    pub id: u64,
    pub meta: Arc<FlowMeta>,
    pub dispatched: bool,
    pub created_ms: u64,
}

pub(crate) struct Core {
    pub iface: Interface,
    pub sockets: SocketSet<'static>,
    pub dev: QueueDevice,
    pub flows: HashMap<FlowKey, FlowEntry>,
    /// Flows not yet handed to the flow handler (bounded by `max_half_open`).
    pub pending: Vec<FlowKey>,
    /// Flows whose application side is gone; reaped as soon as the socket is fully closed.
    pub closing: Vec<FlowKey>,
    /// Flows with a requested graceful close that still has unacknowledged data queued.
    pub pending_close: Vec<FlowKey>,
}

pub(crate) struct Shared {
    core: Mutex<Core>,
    pub notify: Notify,
    start: StdInstant,
}

impl Shared {
    pub fn new(
        limits: &StackLimits,
        any_ip: bool,
        local_v4: std::net::Ipv4Addr,
        local_v6: std::net::Ipv6Addr,
    ) -> Arc<Self> {
        let mut dev = QueueDevice {
            rx: VecDeque::new(),
            tx: Vec::new(),
            mtu: limits.mtu,
            tx_cap: 256,
        };
        let mut iface = Interface::new(
            Config::new(HardwareAddress::Ip),
            &mut dev,
            Instant::from_micros(0),
        );
        iface.update_ip_addrs(|a| {
            let _ = a.push(IpCidr::new(local_v4.into(), 32));
            let _ = a.push(IpCidr::new(local_v6.into(), 128));
        });
        let _ = iface.routes_mut().add_default_ipv4_route(local_v4);
        let _ = iface.routes_mut().add_default_ipv6_route(local_v6);
        iface.set_any_ip(any_ip);
        Arc::new(Shared {
            core: Mutex::new(Core {
                iface,
                sockets: SocketSet::new(Vec::new()),
                dev,
                flows: HashMap::new(),
                pending: Vec::new(),
                closing: Vec::new(),
                pending_close: Vec::new(),
            }),
            notify: Notify::new(),
            start: StdInstant::now(),
        })
    }

    pub fn lock(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn smol_now(&self) -> Instant {
        Instant::from_micros(self.start.elapsed().as_micros() as i64)
    }
}

impl Core {
    /// Run the interface until quiescent (bounded). Returns true if anything may have changed.
    pub fn poll(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for _ in 0..32 {
            let r = self.iface.poll(now, &mut self.dev, &mut self.sockets);
            let closed_some = self.flush_closes();
            if r == PollResult::None && !closed_some {
                break;
            }
            changed = true;
            // Stop spinning if output is saturated; the driver will flush and call again.
            if self.dev.tx.len() >= self.dev.tx_cap {
                break;
            }
        }
        changed
    }

    /// Send the FIN of flows whose application called `shutdown`, but only once all queued data has been
    /// delivered and acknowledged. (smoltcp ignores pure window updates in LAST-ACK / for a socket closed with
    /// data still queued, which would stall the tail of a transfer until the 1 s zero-window probe.)
    fn flush_closes(&mut self) -> bool {
        if self.pending_close.is_empty() {
            return false;
        }
        let mut did = false;
        let list = std::mem::take(&mut self.pending_close);
        for key in list {
            let Some(e) = self.flows.get(&key) else {
                continue;
            };
            let s = self.sockets.get_mut::<tcp::Socket>(e.handle);
            match s.state() {
                tcp::State::Established | tcp::State::CloseWait => {
                    if s.send_queue() == 0 {
                        s.close();
                        did = true;
                    } else {
                        self.pending_close.push(key);
                    }
                }
                _ => {}
            }
        }
        did
    }

    /// Remove flows whose application side is gone and whose socket is fully closed (cheap: only visits
    /// flows that were released since they were last seen unfinished).
    pub fn reap_closing(&mut self, now_ms: u64) {
        if self.closing.is_empty() {
            return;
        }
        let list = std::mem::take(&mut self.closing);
        for key in list {
            let Some(e) = self.flows.get(&key) else {
                continue;
            };
            if !e.meta.released.load(Ordering::Acquire) {
                continue; // stale entry for a re-used key
            }
            let done = match self.sockets.get::<tcp::Socket>(e.handle).state() {
                tcp::State::Closed => true,
                // Let a pending final ACK leave before the socket disappears.
                tcp::State::TimeWait => {
                    now_ms.saturating_sub(e.meta.last_activity_ms.load(Ordering::Relaxed))
                        > TIME_WAIT_GRACE_MS
                }
                _ => false,
            };
            if done {
                if let Some(e) = self.flows.remove(&key) {
                    self.sockets.remove(e.handle);
                }
            } else {
                self.closing.push(key);
            }
        }
    }

    pub fn new_tcp_socket(rx: usize, tx: usize) -> tcp::Socket<'static> {
        let mut s = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0u8; rx]),
            tcp::SocketBuffer::new(vec![0u8; tx]),
        );
        s.set_nagle_enabled(false);
        s.set_ack_delay(None);
        s
    }
}

/// Bidirectional byte stream over one smoltcp TCP socket. Dropping it without a graceful `shutdown` resets
/// the connection (RST); after `shutdown` the socket is left to finish the FIN handshake.
pub struct SocketStream {
    shared: Arc<Shared>,
    handle: SocketHandle,
    meta: Arc<FlowMeta>,
    shut: bool,
    key: FlowKey,
}

impl SocketStream {
    pub(crate) fn new(
        shared: Arc<Shared>,
        handle: SocketHandle,
        meta: Arc<FlowMeta>,
        key: FlowKey,
    ) -> Self {
        Self {
            shared,
            handle,
            meta,
            shut: false,
            key,
        }
    }

    fn touch(&self) {
        self.meta
            .last_activity_ms
            .store(self.shared.now_ms(), Ordering::Relaxed);
    }

    /// Reset the connection immediately (RST to the peer).
    pub fn abort(&mut self) {
        {
            let mut core = self.shared.lock();
            core.sockets.get_mut::<tcp::Socket>(self.handle).abort();
        }
        self.shut = true;
        self.shared.notify.notify_one();
    }

    /// Wait until the connection is established (client side of tests) or fail if it is refused.
    pub(crate) async fn wait_established(&self) -> io::Result<()> {
        std::future::poll_fn(|cx| {
            let mut core = self.shared.lock();
            let s = core.sockets.get_mut::<tcp::Socket>(self.handle);
            match s.state() {
                tcp::State::Established | tcp::State::CloseWait => Poll::Ready(Ok(())),
                tcp::State::Closed
                | tcp::State::TimeWait
                | tcp::State::Closing
                | tcp::State::LastAck => {
                    Poll::Ready(Err(io::Error::from(io::ErrorKind::ConnectionRefused)))
                }
                _ => {
                    s.register_send_waker(cx.waker());
                    Poll::Pending
                }
            }
        })
        .await
    }
}

impl AsyncRead for SocketStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let mut core = this.shared.lock();
        let s = core.sockets.get_mut::<tcp::Socket>(this.handle);
        let want = buf.remaining();
        if want == 0 {
            return Poll::Ready(Ok(()));
        }
        match s.recv(|data| {
            let n = data.len().min(want);
            buf.put_slice(&data[..n]);
            (n, n)
        }) {
            Ok(0) => {
                s.register_recv_waker(cx.waker());
                Poll::Pending
            }
            Ok(_) => {
                drop(core);
                this.touch();
                this.shared.notify.notify_one(); // window update
                Poll::Ready(Ok(()))
            }
            Err(tcp::RecvError::Finished) => Poll::Ready(Ok(())), // EOF
            Err(tcp::RecvError::InvalidState) => {
                Poll::Ready(Err(io::Error::from(io::ErrorKind::ConnectionReset)))
            }
        }
    }
}

impl AsyncWrite for SocketStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let mut core = this.shared.lock();
        let s = core.sockets.get_mut::<tcp::Socket>(this.handle);
        match s.send_slice(data) {
            Ok(0) => {
                s.register_send_waker(cx.waker());
                Poll::Pending
            }
            Ok(n) => {
                drop(core);
                this.touch();
                this.shared.notify.notify_one();
                Poll::Ready(Ok(n))
            }
            Err(_) => Poll::Ready(Err(io::Error::from(io::ErrorKind::BrokenPipe))),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.shut {
            this.shut = true;
            {
                let mut core = this.shared.lock();
                let s = core.sockets.get_mut::<tcp::Socket>(this.handle);
                if s.send_queue() == 0 {
                    s.close();
                } else {
                    core.pending_close.push(this.key);
                }
            }
            this.shared.notify.notify_one();
        }
        Poll::Ready(Ok(()))
    }
}

impl Drop for SocketStream {
    fn drop(&mut self) {
        {
            let mut core = self.shared.lock();
            let s = core.sockets.get_mut::<tcp::Socket>(self.handle);
            if !self.shut {
                s.abort();
            }
            self.meta
                .last_activity_ms
                .store(self.shared.now_ms(), Ordering::Relaxed);
            self.meta.released.store(true, Ordering::Release);
            core.closing.push(self.key);
        }
        self.shared.notify.notify_one();
    }
}
