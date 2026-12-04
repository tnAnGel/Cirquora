//! The packet data channel for platforms where the TUN cannot be handed over as a file descriptor
//! (Windows: the Wintun ring-buffer session is reachable only by SYSTEM, so the HELPER owns it).
//!
//! Wire format (both directions): `u16 little-endian length` + one raw IP packet. A zero length is a keep-alive
//! and is ignored. The first frame the client sends is the session token returned by `tun_handoff` (64 hex
//! characters); the server answers with one frame `OK` before packets flow, or closes the pipe.
//!
//! Security: the data pipe has the same DACL as the control pipe (installing SID + SYSTEM; see
//! `transport::windows`), plus the one-shot, 30 s, 256-bit token, so a process that merely connects to the pipe
//! name cannot read or inject packets.
//!
//! Bounds: at most [`QUEUE_PACKETS`] packets are queued towards the daemon; when the daemon is slower the NEWEST
//! packets are dropped (counted), exactly like a NIC transmit queue, so the Wintun ring is never stalled. The
//! other direction applies natural backpressure (the helper stops reading the pipe while the TUN is full).
//!
//! The channel code is generic over `AsyncRead + AsyncWrite` and [`PacketPort`], and is tested on every host
//! with in-memory streams; only the pipe plumbing in `transport::windows` is Windows specific.

use crate::error::{NetdError, Result};
use crate::windows::tunio::TunPort;
use async_trait::async_trait;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

/// Largest accepted packet (jumbo frame upper bound; the u16 length field would allow 65535).
pub const MAX_PACKET: usize = 9216;
/// Packets queued towards the daemon before newer ones are dropped.
pub const QUEUE_PACKETS: usize = 256;
pub const TOKEN_HEX_LEN: usize = 64;
pub const TOKEN_TTL: Duration = Duration::from_secs(30);
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const OK_FRAME: &[u8] = b"OK";

/// Async packet device owned by the helper (the Wintun session on Windows; a loopback in tests).
#[async_trait]
pub trait PacketPort: Send + Sync {
    /// Next packet an application sent into the tunnel. `Err` ends the session.
    async fn recv(&self) -> io::Result<Vec<u8>>;
    /// Inject a packet towards the applications.
    async fn send(&self, packet: &[u8]) -> io::Result<()>;
}

/// Adapts the synchronous [`TunPort`] seam of the Windows backend (bounded `recv(timeout)`) to [`PacketPort`].
pub struct SyncPortAdapter(pub Arc<dyn TunPort>);

#[async_trait]
impl PacketPort for SyncPortAdapter {
    async fn recv(&self) -> io::Result<Vec<u8>> {
        loop {
            let p = self.0.clone();
            let r = tokio::task::spawn_blocking(move || p.recv(Duration::from_millis(250)))
                .await
                .map_err(|e| io::Error::other(e.to_string()))?
                .map_err(|e| io::Error::other(e.to_string()))?;
            if let Some(pkt) = r {
                return Ok(pkt);
            }
        }
    }
    async fn send(&self, packet: &[u8]) -> io::Result<()> {
        let p = self.0.clone();
        let pkt = packet.to_vec();
        tokio::task::spawn_blocking(move || p.send(&pkt))
            .await
            .map_err(|e| io::Error::other(e.to_string()))?
            .map_err(|e| io::Error::other(e.to_string()))
    }
}

/// In-memory port: what the "applications" send is readable through [`LoopbackPort::app_recv`] and vice versa.
/// Used by the mock backend and the tests.
pub struct LoopbackPort {
    to_helper: tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>,
    from_helper: mpsc::Sender<Vec<u8>>,
}

/// The "application" end of a [`LoopbackPort`].
pub struct LoopbackApp {
    pub to_tun: mpsc::Sender<Vec<u8>>,
    pub from_tun: mpsc::Receiver<Vec<u8>>,
}

impl LoopbackPort {
    pub fn pair() -> (Arc<Self>, LoopbackApp) {
        let (a_tx, a_rx) = mpsc::channel(64);
        let (h_tx, h_rx) = mpsc::channel(64);
        (
            Arc::new(Self {
                to_helper: tokio::sync::Mutex::new(a_rx),
                from_helper: h_tx,
            }),
            LoopbackApp {
                to_tun: a_tx,
                from_tun: h_rx,
            },
        )
    }
}

#[async_trait]
impl PacketPort for LoopbackPort {
    async fn recv(&self) -> io::Result<Vec<u8>> {
        self.to_helper
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "tun closed"))
    }
    async fn send(&self, packet: &[u8]) -> io::Result<()> {
        self.from_helper
            .send(packet.to_vec())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "tun closed"))
    }
}

// ---- framing ---------------------------------------------------------------------------------

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, pkt: &[u8]) -> io::Result<()> {
    if pkt.len() > MAX_PACKET {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "packet larger than the maximum frame",
        ));
    }
    let mut b = Vec::with_capacity(2 + pkt.len());
    b.extend_from_slice(&(pkt.len() as u16).to_le_bytes());
    b.extend_from_slice(pkt);
    w.write_all(&b).await?;
    w.flush().await
}

/// Reads one non-empty frame (keep-alives are skipped). Oversize frames are a protocol violation.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R, buf: &mut Vec<u8>) -> io::Result<()> {
    loop {
        let mut l = [0u8; 2];
        r.read_exact(&mut l).await?;
        let n = u16::from_le_bytes(l) as usize;
        if n > MAX_PACKET {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("frame of {n} bytes exceeds {MAX_PACKET}"),
            ));
        }
        if n == 0 {
            continue;
        }
        buf.resize(n, 0);
        r.read_exact(&mut buf[..n]).await?;
        return Ok(());
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub fn random_token() -> io::Result<String> {
    let mut b = [0u8; TOKEN_HEX_LEN / 2];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(format!("no randomness: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

// ---- session registry (server side) ----------------------------------------------------------

type PendingSession = (Arc<dyn PacketPort>, Instant);

/// One-shot, expiring tokens -> the port they unlock.
#[derive(Default)]
pub struct DataSessions {
    map: Mutex<HashMap<String, PendingSession>>,
}

impl DataSessions {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    /// Registers a session and returns its token. Any earlier, unclaimed session is dropped (one handoff at a time).
    pub fn register(&self, port: Arc<dyn PacketPort>) -> io::Result<String> {
        let t = random_token()?;
        let mut m = self.map.lock().unwrap();
        m.clear();
        m.insert(t.clone(), (port, Instant::now()));
        Ok(t)
    }
    /// Consumes the token (single use). `None` for unknown, used or expired tokens.
    pub fn claim(&self, token: &[u8]) -> Option<Arc<dyn PacketPort>> {
        let mut m = self.map.lock().unwrap();
        let key = m.keys().find(|k| ct_eq(k.as_bytes(), token)).cloned()?;
        let (p, at) = m.remove(&key)?;
        (at.elapsed() <= TOKEN_TTL).then_some(p)
    }
}

#[derive(Debug, Default)]
pub struct ChannelStats {
    pub to_daemon: AtomicU64,
    pub from_daemon: AtomicU64,
    pub dropped_to_daemon: AtomicU64,
}

/// Serves one authenticated data connection until either side closes. Never panics on garbage input.
pub async fn serve_data_channel<S>(
    io: S,
    sessions: Arc<DataSessions>,
    stats: Arc<ChannelStats>,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut rd, mut wr) = tokio::io::split(io);
    let mut buf = Vec::new();
    tokio::time::timeout(AUTH_TIMEOUT, read_frame(&mut rd, &mut buf))
        .await
        .map_err(|_| {
            io::Error::new(io::ErrorKind::TimedOut, "no token within the auth timeout")
        })??;
    let Some(port) = sessions.claim(&buf) else {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unknown, used or expired data-channel token",
        ));
    };
    write_frame(&mut wr, OK_FRAME).await?;

    let (q_tx, mut q_rx) = mpsc::channel::<Vec<u8>>(QUEUE_PACKETS);
    // TUN -> queue (lossy when the daemon is slow) -> pipe
    let p1 = port.clone();
    let st1 = stats.clone();
    let reader = tokio::spawn(async move {
        while let Ok(pkt) = p1.recv().await {
            if pkt.len() > MAX_PACKET {
                continue;
            }
            if q_tx.try_send(pkt).is_err() {
                st1.dropped_to_daemon.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    let st2 = stats.clone();
    let writer = tokio::spawn(async move {
        while let Some(pkt) = q_rx.recv().await {
            if write_frame(&mut wr, &pkt).await.is_err() {
                break;
            }
            st2.to_daemon.fetch_add(1, Ordering::Relaxed);
        }
    });
    // pipe -> TUN (backpressure: no read while the TUN send is pending)
    let res: io::Result<()> = async {
        loop {
            read_frame(&mut rd, &mut buf).await?;
            port.send(&buf).await?;
            stats.from_daemon.fetch_add(1, Ordering::Relaxed);
        }
    }
    .await;
    reader.abort();
    writer.abort();
    match res {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(()),
        other => other,
    }
}

// ---- client side: the TunDevice-shaped adapter ------------------------------------------------

/// Client end of the data channel with the same shape as the daemon's `TunDevice`
/// (`read_packet`/`write_packet`/`mtu`), so `cirquora-system` can add it next to its fd-backed device.
pub struct PipeTun {
    rd: tokio::io::ReadHalf<crate::transport::BoxIo>,
    wr: tokio::io::WriteHalf<crate::transport::BoxIo>,
    buf: Vec<u8>,
    mtu: usize,
}

impl PipeTun {
    /// Authenticate on an already connected pipe and wait for the helper's `OK`.
    pub async fn authenticate(
        io: crate::transport::BoxIo,
        token: &str,
        mtu: usize,
    ) -> Result<Self> {
        let (mut rd, mut wr) = tokio::io::split(io);
        write_frame(&mut wr, token.as_bytes()).await?;
        let mut buf = Vec::new();
        tokio::time::timeout(AUTH_TIMEOUT, read_frame(&mut rd, &mut buf))
            .await
            .map_err(|_| NetdError::Timeout("data channel handshake".into()))??;
        if buf != OK_FRAME {
            return Err(NetdError::Protocol("data channel refused".into()));
        }
        Ok(Self {
            rd,
            wr,
            buf: Vec::with_capacity(MAX_PACKET),
            mtu,
        })
    }

    /// Next packet from the TUN into `out`; returns its length.
    pub async fn read_packet(&mut self, out: &mut [u8]) -> io::Result<usize> {
        read_frame(&mut self.rd, &mut self.buf).await?;
        if self.buf.len() > out.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "packet larger than the read buffer",
            ));
        }
        out[..self.buf.len()].copy_from_slice(&self.buf);
        Ok(self.buf.len())
    }

    pub async fn write_packet(&mut self, pkt: &[u8]) -> io::Result<()> {
        write_frame(&mut self.wr, pkt).await
    }

    pub fn mtu(&self) -> usize {
        self.mtu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::BoxIo;

    async fn up() -> (
        PipeTun,
        LoopbackApp,
        Arc<ChannelStats>,
        tokio::task::JoinHandle<io::Result<()>>,
    ) {
        let (port, app) = LoopbackPort::pair();
        let sessions = DataSessions::new();
        let token = sessions.register(port).unwrap();
        let (a, b) = tokio::io::duplex(1 << 16);
        let stats = Arc::new(ChannelStats::default());
        let st = stats.clone();
        let srv = tokio::spawn(async move { serve_data_channel(b, sessions, st).await });
        let tun = PipeTun::authenticate(Box::new(a) as BoxIo, &token, 1500)
            .await
            .unwrap();
        (tun, app, stats, srv)
    }

    #[tokio::test]
    async fn packets_flow_both_ways() {
        let (mut tun, mut app, stats, _srv) = up().await;
        app.to_tun.send(vec![0x45, 1, 2, 3]).await.unwrap();
        let mut b = [0u8; 2048];
        let n = tun.read_packet(&mut b).await.unwrap();
        assert_eq!(&b[..n], &[0x45, 1, 2, 3]);
        tun.write_packet(&[0x45, 9, 9]).await.unwrap();
        assert_eq!(app.from_tun.recv().await.unwrap(), vec![0x45, 9, 9]);
        assert_eq!(stats.to_daemon.load(Ordering::Relaxed), 1);
        assert_eq!(stats.from_daemon.load(Ordering::Relaxed), 1);
        assert_eq!(tun.mtu(), 1500);
    }

    #[tokio::test]
    async fn wrong_token_is_refused_and_token_is_single_use() {
        let (port, _app) = LoopbackPort::pair();
        let sessions = DataSessions::new();
        let token = sessions.register(port).unwrap();
        let (a, b) = tokio::io::duplex(4096);
        let s2 = sessions.clone();
        let h = tokio::spawn(async move {
            serve_data_channel(b, s2, Arc::new(ChannelStats::default())).await
        });
        let bad = "0".repeat(TOKEN_HEX_LEN);
        assert!(PipeTun::authenticate(Box::new(a) as BoxIo, &bad, 1500)
            .await
            .is_err());
        assert!(h.await.unwrap().is_err());
        // the real token still works once...
        let (a, b) = tokio::io::duplex(4096);
        let s3 = sessions.clone();
        let h = tokio::spawn(async move {
            serve_data_channel(b, s3, Arc::new(ChannelStats::default())).await
        });
        let ok = PipeTun::authenticate(Box::new(a) as BoxIo, &token, 1500).await;
        assert!(ok.is_ok());
        drop(ok);
        let _ = h.await;
        // ...and never again
        assert!(sessions.claim(token.as_bytes()).is_none());
    }

    #[tokio::test]
    async fn oversize_and_garbage_frames_end_the_session_cleanly() {
        let (mut tun, _app, _stats, srv) = up().await;
        let big = vec![0u8; MAX_PACKET + 1];
        assert!(
            tun.write_packet(&big).await.is_err(),
            "client refuses oversize"
        );
        // raw garbage on the wire: length field above the limit
        let (port, _a) = LoopbackPort::pair();
        let s = DataSessions::new();
        let t = s.register(port).unwrap();
        let (mut a, b) = tokio::io::duplex(4096);
        let h = tokio::spawn(async move {
            serve_data_channel(b, s, Arc::new(ChannelStats::default())).await
        });
        write_frame(&mut a, t.as_bytes()).await.unwrap();
        let mut ok = Vec::new();
        read_frame(&mut a, &mut ok).await.unwrap();
        a.write_all(&[0xff, 0xff, 1, 2]).await.unwrap();
        assert!(h.await.unwrap().is_err());
        srv.abort();
    }

    #[tokio::test]
    async fn slow_daemon_drops_newest_instead_of_blocking_the_tun() {
        let (port, app) = LoopbackPort::pair();
        let sessions = DataSessions::new();
        let token = sessions.register(port).unwrap();
        // tiny pipe buffer and a client that never reads: the writer stalls, the queue fills, packets drop
        let (a, b) = tokio::io::duplex(64);
        let stats = Arc::new(ChannelStats::default());
        let st = stats.clone();
        let _srv = tokio::spawn(async move { serve_data_channel(b, sessions, st).await });
        let (mut rd, mut wr) = tokio::io::split(a);
        write_frame(&mut wr, token.as_bytes()).await.unwrap();
        let mut ok = Vec::new();
        read_frame(&mut rd, &mut ok).await.unwrap();
        for _ in 0..(QUEUE_PACKETS * 4) {
            // the app is never blocked by the slow daemon
            tokio::time::timeout(Duration::from_secs(2), app.to_tun.send(vec![0x45; 1000]))
                .await
                .expect("tun side must not stall")
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(stats.dropped_to_daemon.load(Ordering::Relaxed) > 0);
    }

    #[tokio::test]
    async fn expired_token_is_refused() {
        let (port, _app) = LoopbackPort::pair();
        let s = DataSessions::new();
        let t = s.register(port).unwrap();
        {
            let mut m = s.map.lock().unwrap();
            let e = m.get_mut(&t).unwrap();
            e.1 = Instant::now() - TOKEN_TTL - Duration::from_secs(1);
        }
        assert!(s.claim(t.as_bytes()).is_none());
    }
}
