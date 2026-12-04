//! Abstract packet device (a TUN interface) and its implementations.

use std::future::Future;
use std::io;

use tokio::sync::mpsc;

/// A layer-3 packet device: each call moves exactly one raw IP packet (no Ethernet / packet-info header).
pub trait TunDevice: Send + 'static {
    /// Read one packet into `buf`, returning its length.
    ///
    /// `Ok(0)` is an **empty read, not end of file**: a packet device delivers whole datagrams and a zero-length
    /// one (a runt frame, an empty datagram on a socket pair) must not stop the stack. A device that is really
    /// closed reports it with an error of kind `UnexpectedEof`, `BrokenPipe` or `NotConnected`, which the
    /// stack treats as a clean shutdown. For an fd whose kernel object cannot tell the two apart, the stack
    /// declares the device closed after [`crate::MAX_CONSECUTIVE_EMPTY_READS`] empty reads in a row.
    ///
    /// MUST be cancel-safe: the stack drops this future whenever other work becomes ready. A packet larger
    /// than `buf` is truncated (and will then fail validation).
    fn read_packet(&mut self, buf: &mut [u8]) -> impl Future<Output = io::Result<usize>> + Send;
    /// Write one packet.
    fn write_packet(&mut self, pkt: &[u8]) -> impl Future<Output = io::Result<()>> + Send;
    /// Link MTU in bytes.
    fn mtu(&self) -> usize;
}

/// In-memory device for tests and benchmarks. [`MemTun::pair`] returns two connected ends: what one end
/// writes the other reads (like a veth pair).
#[derive(Debug)]
pub struct MemTun {
    tx: mpsc::Sender<Vec<u8>>,
    rx: mpsc::Receiver<Vec<u8>>,
    mtu: usize,
}

impl MemTun {
    /// Two connected ends with a bounded queue of `queue` packets per direction.
    pub fn pair(mtu: usize, queue: usize) -> (MemTun, MemTun) {
        let (a_tx, b_rx) = mpsc::channel(queue.max(1));
        let (b_tx, a_rx) = mpsc::channel(queue.max(1));
        (
            MemTun {
                tx: a_tx,
                rx: a_rx,
                mtu,
            },
            MemTun {
                tx: b_tx,
                rx: b_rx,
                mtu,
            },
        )
    }
}

impl TunDevice for MemTun {
    async fn read_packet(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.rx.recv().await {
            Some(p) => {
                let n = p.len().min(buf.len());
                buf[..n].copy_from_slice(&p[..n]);
                Ok(n)
            }
            None => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "peer closed")),
        }
    }

    async fn write_packet(&mut self, pkt: &[u8]) -> io::Result<()> {
        self.tx
            .send(pkt.to_vec())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "peer closed"))
    }

    fn mtu(&self) -> usize {
        self.mtu
    }
}

#[cfg(unix)]
pub use fd::{FdFraming, FdTun};

#[cfg(unix)]
mod fd {
    use super::*;
    use std::os::fd::OwnedFd;
    use tokio::io::unix::AsyncFd;

    /// How packets are framed on the file descriptor.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum FdFraming {
        /// Plain IP packets (Linux TUN opened with `IFF_NO_PI`, datagram socket pairs).
        Raw,
        /// macOS `utun`: every packet is prefixed with a 4-byte big-endian address family.
        Utun,
    }

    const AF_INET: u8 = 2;
    #[cfg(target_os = "macos")]
    const AF_INET6: u8 = 30;
    #[cfg(not(target_os = "macos"))]
    const AF_INET6: u8 = 10;

    /// A device backed by an already-open file descriptor, so that a privileged helper can create the TUN
    /// interface and pass the fd (SCM_RIGHTS) to the unprivileged process. Uses only safe `rustix`/`std::os::fd`
    /// APIs (no `unsafe` in this crate). The fd is switched to non-blocking mode.
    pub struct FdTun {
        fd: AsyncFd<OwnedFd>,
        framing: FdFraming,
        mtu: usize,
        scratch: Vec<u8>,
    }

    impl FdTun {
        /// Must be called inside a tokio runtime (registers the fd with the reactor).
        pub fn new(fd: OwnedFd, framing: FdFraming, mtu: usize) -> io::Result<Self> {
            let flags = rustix::fs::fcntl_getfl(&fd)?;
            rustix::fs::fcntl_setfl(&fd, flags | rustix::fs::OFlags::NONBLOCK)?;
            // `AsyncFd::new` is deprecated over I/O-safety concerns for raw fds; we pass an `OwnedFd` it owns.
            #[allow(deprecated)]
            let afd = AsyncFd::new(fd)?;
            Ok(Self {
                fd: afd,
                framing,
                mtu,
                scratch: Vec::new(),
            })
        }
    }

    impl TunDevice for FdTun {
        async fn read_packet(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            loop {
                let mut guard = self.fd.readable().await?;
                let res = match self.framing {
                    FdFraming::Raw => guard.try_io(|f| {
                        rustix::io::read(f.get_ref(), &mut *buf).map_err(io::Error::from)
                    }),
                    FdFraming::Utun => {
                        let need = buf.len() + 4;
                        if self.scratch.len() < need {
                            self.scratch.resize(need, 0);
                        }
                        let scratch = &mut self.scratch;
                        guard.try_io(|f| {
                            let n = rustix::io::read(f.get_ref(), &mut scratch[..need])
                                .map_err(io::Error::from)?;
                            Ok(n)
                        })
                    }
                };
                match res {
                    Ok(Ok(n)) => {
                        if self.framing == FdFraming::Utun {
                            if n < 4 {
                                continue; // runt frame: ignore (an empty read is not EOF, see the trait docs)
                            }
                            let body = n - 4;
                            buf[..body].copy_from_slice(&self.scratch[4..n]);
                            return Ok(body);
                        }
                        return Ok(n);
                    }
                    Ok(Err(e)) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Ok(Err(e)) => return Err(e),
                    Err(_would_block) => continue,
                }
            }
        }

        async fn write_packet(&mut self, pkt: &[u8]) -> io::Result<()> {
            let framed;
            let data: &[u8] = match self.framing {
                FdFraming::Raw => pkt,
                FdFraming::Utun => {
                    let af = match pkt.first().map(|b| b >> 4) {
                        Some(4) => AF_INET,
                        Some(6) => AF_INET6,
                        _ => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "not an IP packet",
                            ))
                        }
                    };
                    let mut v = Vec::with_capacity(pkt.len() + 4);
                    v.extend_from_slice(&[0, 0, 0, af]);
                    v.extend_from_slice(pkt);
                    framed = v;
                    &framed
                }
            };
            let mut nobufs_retries = 0u32;
            loop {
                let mut guard = self.fd.writable().await?;
                match guard
                    .try_io(|f| rustix::io::write(f.get_ref(), data).map_err(io::Error::from))
                {
                    Ok(Ok(_)) => return Ok(()),
                    Ok(Err(e)) if e.kind() == io::ErrorKind::Interrupted => continue,
                    // Kernel queue momentarily full (ENOBUFS, e.g. datagram sockets): back off briefly, then
                    // give up on this one packet (TCP retransmits) instead of failing the device.
                    Ok(Err(e))
                        if e.raw_os_error() == Some(rustix::io::Errno::NOBUFS.raw_os_error()) =>
                    {
                        nobufs_retries += 1;
                        if nobufs_retries > 200 {
                            return Err(e);
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                        continue;
                    }
                    Ok(Err(e)) => return Err(e),
                    Err(_would_block) => continue,
                }
            }
        }

        fn mtu(&self) -> usize {
            self.mtu
        }
    }
}
