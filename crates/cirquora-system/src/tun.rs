//! TUN device acquisition. The privileged helper creates the interface; the unprivileged daemon only receives
//! a packet device. On unix that is a file descriptor handed over by the helper (SCM_RIGHTS) wrapped in
//! [`FdTun`]; in tests it is an in-memory pair.

use crate::error::SystemError;
use async_trait::async_trait;
use cirquora_netd::NetPlan;
use cirquora_tunstack::{MemTun, TunDevice};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// The device types the orchestrator can drive. (`TunDevice` has async methods and is not object safe, so the
/// closed set is an enum.)
pub enum AnyTun {
    Mem(MemTun),
    #[cfg(unix)]
    Fd(cirquora_tunstack::FdTun),
    /// The helper's authenticated data pipe (Windows hand-over).
    Pipe(cirquora_netd::datapipe::PipeTun),
}

impl TunDevice for AnyTun {
    async fn read_packet(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Mem(d) => d.read_packet(buf).await,
            #[cfg(unix)]
            Self::Fd(d) => d.read_packet(buf).await,
            Self::Pipe(d) => d.read_packet(buf).await,
        }
    }

    async fn write_packet(&mut self, pkt: &[u8]) -> io::Result<()> {
        match self {
            Self::Mem(d) => d.write_packet(pkt).await,
            #[cfg(unix)]
            Self::Fd(d) => d.write_packet(pkt).await,
            Self::Pipe(d) => d.write_packet(pkt).await,
        }
    }

    fn mtu(&self) -> usize {
        match self {
            Self::Mem(d) => d.mtu(),
            #[cfg(unix)]
            Self::Fd(d) => d.mtu(),
            Self::Pipe(d) => d.mtu(),
        }
    }
}

/// Where the packet device comes from. Called once per tunnel bring-up, AFTER the helper's `prepare` and
/// `verify` succeeded (the interface exists) and before the stack starts.
#[async_trait]
pub trait TunProvider: Send + Sync {
    async fn acquire(&self, plan: &NetPlan) -> Result<AnyTun, SystemError>;
}

/// Test / embedding provider: every `acquire` creates a connected in-memory pair, keeps one end for the stack
/// and queues the other end ("the machine's applications") for [`MemTunProvider::next_peer`].
pub struct MemTunProvider {
    mtu: usize,
    queue_len: usize,
    peers: Mutex<Vec<MemTun>>,
    notify: Notify,
    fail_next: Mutex<u32>,
    acquired: std::sync::atomic::AtomicU64,
}

impl MemTunProvider {
    pub fn new(mtu: usize) -> Arc<Self> {
        Arc::new(Self {
            mtu,
            queue_len: 1024,
            peers: Mutex::new(vec![]),
            notify: Notify::new(),
            fail_next: Mutex::new(0),
            acquired: Default::default(),
        })
    }

    /// The application-side end of the most recent tunnel (waits up to `timeout`).
    pub async fn next_peer(&self, timeout: Duration) -> Option<MemTun> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(p) = self.peers.lock().unwrap().pop() {
                return Some(p);
            }
            if tokio::time::timeout_at(deadline, self.notify.notified())
                .await
                .is_err()
            {
                return self.peers.lock().unwrap().pop();
            }
        }
    }

    /// Make the next `n` acquisitions fail (fault injection).
    pub fn fail_next(&self, n: u32) {
        *self.fail_next.lock().unwrap() = n;
    }

    pub fn acquired(&self) -> u64 {
        self.acquired.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait]
impl TunProvider for MemTunProvider {
    async fn acquire(&self, _plan: &NetPlan) -> Result<AnyTun, SystemError> {
        {
            let mut f = self.fail_next.lock().unwrap();
            if *f > 0 {
                *f -= 1;
                return Err(SystemError::Tun("injected tun acquisition failure".into()));
            }
        }
        let (stack_end, peer) = MemTun::pair(self.mtu, self.queue_len);
        self.peers.lock().unwrap().push(peer);
        self.acquired
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
        self.notify.notify_one();
        Ok(AnyTun::Mem(stack_end))
    }
}

#[cfg(unix)]
pub use fd::{FdSource, FdTunProvider};

#[cfg(unix)]
mod fd {
    use super::*;
    use cirquora_tunstack::{FdFraming, FdTun};
    use std::os::fd::OwnedFd;

    /// Delivers the TUN file descriptor created by the helper (SCM_RIGHTS on the helper socket; the transport
    /// lives in the daemon, not here). Returns the descriptor and its framing (`Utun` on macOS, `Raw` on Linux).
    #[async_trait]
    pub trait FdSource: Send + Sync {
        async fn take_fd(&self, plan: &NetPlan) -> io::Result<(OwnedFd, FdFraming)>;
    }

    /// Wraps the handed-over descriptor in [`FdTun`].
    pub struct FdTunProvider {
        source: Arc<dyn FdSource>,
    }

    impl FdTunProvider {
        pub fn new(source: Arc<dyn FdSource>) -> Self {
            Self { source }
        }
    }

    #[async_trait]
    impl TunProvider for FdTunProvider {
        async fn acquire(&self, plan: &NetPlan) -> Result<AnyTun, SystemError> {
            let (fd, framing) = self
                .source
                .take_fd(plan)
                .await
                .map_err(|e| SystemError::Tun(format!("receiving the TUN descriptor: {e}")))?;
            let dev = FdTun::new(fd, framing, plan.mtu as usize)
                .map_err(|e| SystemError::Tun(format!("adopting the TUN descriptor: {e}")))?;
            Ok(AnyTun::Fd(dev))
        }
    }
}
