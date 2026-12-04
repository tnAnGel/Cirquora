//! Handing the TUN to the unprivileged daemon.
//!
//! * **Unix** (Linux `/dev/net/tun`, macOS utun): the helper creates/attaches the device and passes the file
//!   descriptor to the daemon as `SCM_RIGHTS` ancillary data of the `tun_handoff` response line, on a DEDICATED
//!   connection (the descriptor must not be swallowed by a buffered reader). Sending/receiving uses rustix's safe
//!   `sendmsg`/`recvmsg` API: no `unsafe`.
//! * **Windows**: the Wintun session is SYSTEM-only, so the helper keeps it and exposes a framed packet channel
//!   over an authenticated data pipe (see [`crate::datapipe`]).
//!
//! The only `unsafe` in this module is [`attach_linux_tun`]: one `ioctl(TUNSETIFF)` on a descriptor we just
//! opened, with a zeroed `ifreq` we own (see the SAFETY comments).

use crate::datapipe::{PacketPort, PipeTun};
use crate::error::{NetdError, Result};
#[cfg_attr(not(unix), allow(unused_imports))]
use crate::proto::TunFraming;
use crate::proto::{TunHandoffInfo, TunTransport};
use std::sync::Arc;

#[cfg(unix)]
use std::os::fd::OwnedFd;

/// What a backend hands out for `open_tun`.
pub enum TunEndpoint {
    /// A unix descriptor of the device (the receiver reads/writes packets on it directly).
    #[cfg(unix)]
    Fd {
        fd: OwnedFd,
        framing: TunFraming,
        name: String,
    },
    /// A packet port the helper keeps (Windows Wintun session); served over the data pipe.
    Port {
        port: Arc<dyn PacketPort>,
        name: String,
    },
}

impl TunEndpoint {
    pub fn name(&self) -> &str {
        match self {
            #[cfg(unix)]
            Self::Fd { name, .. } => name,
            Self::Port { name, .. } => name,
        }
    }
}

/// A descriptor to send together with a response line (unix) / never constructed elsewhere.
#[cfg(unix)]
pub type FdPayload = OwnedFd;
#[cfg(not(unix))]
pub enum FdPayload {}

/// Sends one response line and a descriptor atomically (the server side of the handoff).
#[async_trait::async_trait]
pub trait FdSender: Send + Sync {
    async fn send_line_with_fd(&self, line: &[u8], fd: FdPayload) -> std::io::Result<()>;
}

// ---- client-side result ----------------------------------------------------------------------------

/// A TUN received from the helper.
pub enum TunHandoff {
    #[cfg(unix)]
    Fd(FdHandoff),
    Pipe(PipeHandoff),
}

#[cfg(unix)]
pub struct FdHandoff {
    pub fd: OwnedFd,
    pub framing: TunFraming,
    pub name: String,
    pub mtu: u16,
}

pub struct PipeHandoff {
    pub tun: PipeTun,
    pub name: String,
}

impl TunHandoff {
    pub fn name(&self) -> &str {
        match self {
            #[cfg(unix)]
            Self::Fd(f) => &f.name,
            Self::Pipe(p) => &p.name,
        }
    }
    /// For `cirquora-system`'s `FdSource`: the descriptor and its framing (`Utun` = macOS 4-byte AF header,
    /// `Raw` = bare packets).
    #[cfg(unix)]
    pub fn into_fd(self) -> Result<(OwnedFd, TunFraming)> {
        match self {
            Self::Fd(f) => Ok((f.fd, f.framing)),
            Self::Pipe(_) => Err(NetdError::Protocol(
                "the helper offered a data pipe, not a descriptor".into(),
            )),
        }
    }
    /// For platforms without descriptors: the `TunDevice`-shaped packet channel.
    pub fn into_pipe(self) -> Result<PipeTun> {
        match self {
            Self::Pipe(p) => Ok(p.tun),
            #[cfg(unix)]
            Self::Fd(_) => Err(NetdError::Protocol(
                "the helper offered a descriptor, not a data pipe".into(),
            )),
        }
    }
}

/// Parse and sanity-check the `tun_handoff` answer.
pub fn expect_info(r: crate::proto::ResponseBody) -> Result<TunHandoffInfo> {
    match r {
        crate::proto::ResponseBody::TunHandoff(i) => {
            crate::validate::validate_ifname(&i.name)?;
            if let TunTransport::DataPipe { pipe, token } = &i.transport {
                if token.len() != crate::datapipe::TOKEN_HEX_LEN
                    || !token.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(NetdError::Protocol("malformed data-channel token".into()));
                }
                if pipe.is_empty() || pipe.len() > 256 {
                    return Err(NetdError::Protocol("malformed data pipe name".into()));
                }
            }
            Ok(i)
        }
        _ => Err(NetdError::Protocol("unexpected reply type".into())),
    }
}

// ---- unix: SCM_RIGHTS --------------------------------------------------------------------------------

#[cfg(unix)]
pub mod unix {
    use super::*;
    use crate::proto::{decode_response, Outcome, Request, RequestFrame, MAX_FRAME_BYTES};
    use rustix::net::{
        recvmsg, sendmsg, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags,
        SendAncillaryBuffer, SendAncillaryMessage, SendFlags,
    };
    use std::io::{self, IoSlice, IoSliceMut};
    use std::mem::MaybeUninit;
    use std::os::fd::{AsFd, BorrowedFd};
    use std::time::Duration;
    use tokio::io::{AsyncWriteExt, Interest};
    use tokio::net::UnixStream;

    fn io_err(e: rustix::io::Errno) -> io::Error {
        io::Error::from_raw_os_error(e.raw_os_error())
    }

    /// One `sendmsg` carrying `data` and `fd`; the rest of `data` (if the kernel took less) follows plainly.
    fn send_once(sock: BorrowedFd<'_>, data: &[u8], fd: BorrowedFd<'_>) -> io::Result<usize> {
        let mut space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut ancillary = SendAncillaryBuffer::new(&mut space);
        let fds = [fd];
        ancillary.push(SendAncillaryMessage::ScmRights(&fds));
        sendmsg(
            sock,
            &[IoSlice::new(data)],
            &mut ancillary,
            SendFlags::empty(),
        )
        .map_err(io_err)
    }

    /// Server side: a duplicate of the connection's socket descriptor.
    pub struct UnixSide {
        sock: OwnedFd,
    }

    impl UnixSide {
        pub fn new(s: &UnixStream) -> io::Result<Self> {
            Ok(Self {
                sock: s.as_fd().try_clone_to_owned()?,
            })
        }
    }

    #[async_trait::async_trait]
    impl FdSender for UnixSide {
        async fn send_line_with_fd(&self, line: &[u8], fd: OwnedFd) -> io::Result<()> {
            // The connection socket is non-blocking and a fresh connection's send buffer is empty, so this
            // succeeds at once; retry briefly on EAGAIN instead of failing the handoff.
            let mut sent = 0usize;
            let mut tries = 0;
            while sent == 0 {
                match send_once(self.sock.as_fd(), line, fd.as_fd()) {
                    Ok(n) => sent = n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock && tries < 200 => {
                        tries += 1;
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(e) => return Err(e),
                }
            }
            let mut rest = &line[sent..];
            while !rest.is_empty() {
                match rustix::io::write(self.sock.as_fd(), rest) {
                    Ok(n) => rest = &rest[n..],
                    Err(rustix::io::Errno::AGAIN) => {
                        tokio::time::sleep(Duration::from_millis(10)).await
                    }
                    Err(e) => return Err(io_err(e)),
                }
            }
            // `fd` (the helper's copy) is closed here; the receiver owns its own duplicate.
            Ok(())
        }
    }

    /// Read one `\n`-terminated line with `recvmsg`, collecting every descriptor that arrives with it.
    async fn recv_line(s: &UnixStream) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
        let mut line: Vec<u8> = Vec::new();
        let mut fds: Vec<OwnedFd> = Vec::new();
        loop {
            let mut chunk = [0u8; 4096];
            let (n, got) = s
                .async_io(Interest::READABLE, || {
                    let mut space =
                        [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(4))];
                    let mut ancillary = RecvAncillaryBuffer::new(&mut space);
                    let r = recvmsg(
                        s,
                        &mut [IoSliceMut::new(&mut chunk)],
                        &mut ancillary,
                        RecvFlags::empty(),
                    )
                    .map_err(io_err)?;
                    let mut got = Vec::new();
                    for m in ancillary.drain() {
                        if let RecvAncillaryMessage::ScmRights(it) = m {
                            for fd in it {
                                // close-on-exec for every received descriptor (portable replacement for
                                // MSG_CMSG_CLOEXEC, which macOS lacks)
                                let _ = rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC);
                                got.push(fd);
                            }
                        }
                    }
                    Ok((r.bytes, got))
                })
                .await?;
            fds.extend(got);
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "helper closed the connection",
                ));
            }
            line.extend_from_slice(&chunk[..n]);
            if line.len() > MAX_FRAME_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "response too large",
                ));
            }
            if let Some(p) = line.iter().position(|b| *b == b'\n') {
                line.truncate(p);
                return Ok((line, fds));
            }
        }
    }

    async fn call(
        s: &mut UnixStream,
        id: u64,
        req: Request,
    ) -> Result<(crate::proto::ResponseBody, Vec<OwnedFd>)> {
        let bytes = crate::frame::encode_line(&RequestFrame { id, request: req })
            .map_err(|e| NetdError::Protocol(e.to_string()))?;
        s.write_all(&bytes).await?;
        s.flush().await?;
        let (line, fds) = recv_line(s).await?;
        let r = decode_response(&line)?;
        match r.outcome {
            Outcome::Ok { result } => Ok((result, fds)),
            Outcome::Error { error } => Err(NetdError::from(error)),
        }
    }

    /// The whole client-side handoff on its own connection: hello, `tun_handoff`, receive exactly one fd.
    pub async fn handoff(ep: &crate::transport::Endpoint, timeout: Duration) -> Result<TunHandoff> {
        tokio::time::timeout(timeout, async {
            let mut s = crate::transport::unix::connect(
                std::path::Path::new(&ep.path),
                &ep.expected_server_uids,
                ep.dir_owner,
            )
            .await?;
            match call(
                &mut s,
                1,
                Request::Hello {
                    version: crate::proto::PROTO_VERSION,
                },
            )
            .await?
            {
                (crate::proto::ResponseBody::Hello { version, .. }, _)
                    if version == crate::proto::PROTO_VERSION => {}
                _ => return Err(NetdError::Protocol("unexpected hello reply".into())),
            }
            let (body, mut fds) = call(&mut s, 2, Request::TunHandoff {}).await?;
            let info = expect_info(body)?;
            match info.transport {
                TunTransport::ScmRights => {
                    if fds.len() != 1 {
                        return Err(NetdError::Protocol(format!(
                            "expected exactly one descriptor, received {}",
                            fds.len()
                        )));
                    }
                    Ok(TunHandoff::Fd(FdHandoff {
                        fd: fds.remove(0),
                        framing: info.framing,
                        name: info.name,
                        mtu: info.mtu,
                    }))
                }
                TunTransport::DataPipe { .. } => Err(NetdError::Unsupported(
                    "the helper offered a Windows data pipe on a unix socket".into(),
                )),
            }
        })
        .await
        .map_err(|_| NetdError::Timeout("tun handoff".into()))?
    }
}

// ---- linux: attach to the persistent TUN -----------------------------------------------------------

/// Open `/dev/net/tun` and attach to the persistent device `name` (created by `ip tuntap add`), as the helper
/// (root / CAP_NET_ADMIN). The returned descriptor is non-blocking and close-on-exec; the receiving process owns
/// the only queue after the helper closes its copy. Packets are bare IP (`IFF_NO_PI`).
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub fn attach_linux_tun(name: &str) -> std::io::Result<OwnedFd> {
    use rustix::fs::{Mode, OFlags};
    use std::os::fd::AsRawFd;
    crate::validate::validate_ifname(name)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    let fd = rustix::fs::open(
        "/dev/net/tun",
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(|e| std::io::Error::from_raw_os_error(e.raw_os_error()))?;
    // SAFETY: `ifreq` is plain old data for which all-zero is a valid value.
    let mut ifr: libc::ifreq = unsafe { std::mem::zeroed() };
    for (d, s) in ifr.ifr_name.iter_mut().zip(name.bytes()) {
        *d = s as libc::c_char; // name is validated ASCII of at most 15 bytes: NUL terminator stays zero
    }
    ifr.ifr_ifru.ifru_flags = (libc::IFF_TUN | libc::IFF_NO_PI) as libc::c_short;
    // SAFETY: `fd` is a valid open descriptor for the whole call; `ifr` is a properly initialised `ifreq`
    // that outlives the call and is what TUNSETIFF reads and writes.
    let rc = unsafe { libc::ioctl(fd.as_raw_fd(), libc::TUNSETIFF as _, &mut ifr) };
    if rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}
