//! A tiny in-process "host" TCP stack (a second smoltcp instance) used by the tests and the benchmark to play
//! the role of the local applications behind the TUN device. Not used in production.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use smoltcp::wire::{IpAddress, IpEndpoint, IpListenEndpoint};
use tokio::time::Instant as TokioInstant;
use tokio_util::sync::CancellationToken;

use crate::core::{Core, FlowEntry, FlowMeta, Shared, SocketStream};
use crate::device::TunDevice;
use crate::limits::StackLimits;
use crate::packet::FlowKey;

/// Simulated local machine. Dropping it stops its driver task.
pub struct ClientHost {
    shared: Arc<Shared>,
    next_port: AtomicU16,
    buf: usize,
    v4: Ipv4Addr,
    v6: Ipv6Addr,
    cancel: CancellationToken,
}

impl Drop for ClientHost {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl ClientHost {
    /// Spawn the host driver on the current tokio runtime. `buf` is the per-socket buffer size.
    pub fn start<D: TunDevice>(mut dev: D, buf: usize) -> Self {
        let limits = StackLimits {
            mtu: dev.mtu(),
            ..StackLimits::default()
        };
        let (v4, v6) = (
            Ipv4Addr::new(198, 18, 0, 2),
            Ipv6Addr::new(0xfd00, 0xc1c, 0, 0, 0, 0, 0, 2),
        );
        let shared = Shared::new(&limits, false, v4, v6);
        let cancel = CancellationToken::new();
        let (sh, c) = (shared.clone(), cancel.clone());
        tokio::spawn(async move {
            let mut rbuf = vec![0u8; 65_536];
            let mut wake_at = TokioInstant::now() + Duration::from_millis(50);
            let mut next_sweep = TokioInstant::now() + Duration::from_millis(100);
            loop {
                let mut got: Vec<Vec<u8>> = Vec::new();
                tokio::select! {
                    biased;
                    _ = c.cancelled() => break,
                    r = dev.read_packet(&mut rbuf) => match r {
                        Ok(n) if n > 0 => {
                            got.push(rbuf[..n].to_vec());
                            while got.len() < 32 {
                                match dev.read_packet(&mut rbuf).now_or_never() {
                                    Some(Ok(n)) if n > 0 => got.push(rbuf[..n].to_vec()),
                                    _ => break,
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    },
                    _ = sh.notify.notified() => {},
                    _ = tokio::time::sleep_until(wake_at) => {},
                }
                for _ in 0..16 {
                    let pkts = {
                        let mut core = sh.lock();
                        core.dev.rx.extend(got.drain(..));
                        core.poll(sh.smol_now());
                        std::mem::take(&mut core.dev.tx)
                    };
                    if pkts.is_empty() {
                        break;
                    }
                    for p in pkts {
                        if let Err(e) = dev.write_packet(&p).await {
                            if e.kind() == io::ErrorKind::BrokenPipe {
                                return;
                            }
                        }
                    }
                }
                let now = TokioInstant::now();
                if now >= next_sweep {
                    sweep(&sh);
                    next_sweep = now + Duration::from_millis(100);
                }
                let delay = {
                    let mut core = sh.lock();
                    let t = sh.smol_now();
                    let Core { iface, sockets, .. } = &mut *core;
                    match iface.poll_at(t, sockets) {
                        Some(x) if x > t => Duration::from_micros((x - t).micros()),
                        Some(_) => Duration::from_millis(1),
                        None => Duration::from_millis(50),
                    }
                };
                wake_at = (now + delay.min(Duration::from_millis(50))).min(next_sweep);
            }
        });
        Self {
            shared,
            next_port: AtomicU16::new(20_000),
            buf,
            v4,
            v6,
            cancel,
        }
    }

    /// Open a TCP connection to `dst` (as an application behind the TUN would).
    pub async fn connect(&self, dst: SocketAddr) -> io::Result<SocketStream> {
        let port = loop {
            let p = self.next_port.fetch_add(1, Ordering::Relaxed);
            if p >= 20_000 {
                break p;
            }
            self.next_port.store(20_000, Ordering::Relaxed);
        };
        let local_ip: IpAddr = if dst.is_ipv4() {
            self.v4.into()
        } else {
            self.v6.into()
        };
        let (handle, meta, key) = {
            let mut core = self.shared.lock();
            let mut sock = Core::new_tcp_socket(self.buf, self.buf);
            let remote = IpEndpoint::new(IpAddress::from(dst.ip()), dst.port());
            let local = IpListenEndpoint {
                addr: Some(local_ip.into()),
                port,
            };
            let Core { iface, .. } = &mut *core;
            sock.connect(iface.context(), remote, local)
                .map_err(|e| io::Error::other(e.to_string()))?;
            let handle = core.sockets.add(sock);
            let meta = Arc::new(FlowMeta {
                last_activity_ms: AtomicU64::new(0),
                released: Default::default(),
            });
            let key = FlowKey {
                src: SocketAddr::new(local_ip, port),
                dst,
            };
            core.flows.insert(
                key,
                FlowEntry {
                    handle,
                    id: 0,
                    meta: meta.clone(),
                    dispatched: true,
                    created_ms: 0,
                },
            );
            (handle, meta, key)
        };
        self.shared.notify.notify_one();
        let s = SocketStream::new(self.shared.clone(), handle, meta, key);
        s.wait_established().await?;
        Ok(s)
    }

    /// Number of sockets the host still tracks (leak checks).
    pub fn open_sockets(&self) -> usize {
        self.shared.lock().flows.len()
    }
}

fn sweep(sh: &Shared) {
    let mut core = sh.lock();
    core.reap_closing(sh.now_ms());
}
