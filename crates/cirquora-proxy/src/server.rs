use crate::ctx::{Credentials, Ctx};
use crate::stats::{Counters, ProxyStats};
use crate::throttle::{AuthThrottle, AuthThrottleConfig};
use crate::{http, socks5};
use cirquora_core::{CirquoraError, GeoPolicy, Protocol, ProxyConfig, Result};
use cirquora_engine::{IsolationKey, TorEngine};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// Connection limits and timeouts for one endpoint.
#[derive(Clone, Debug)]
pub struct ConnLimits {
    /// Max simultaneous connections for this endpoint.
    pub per_endpoint: usize,
    /// Semaphore shared across endpoints (global cap). Clone the `Arc` to share it.
    pub global: Arc<Semaphore>,
    pub handshake_timeout: Duration,
    pub connect_timeout: Duration,
    pub idle_timeout: Duration,
    /// How long `shutdown` lets live connections drain before force-closing them.
    pub shutdown_grace: Duration,
    /// Failed-auth throttling (only used by listeners with credentials).
    pub auth_throttle: AuthThrottleConfig,
    /// Allow loopback/private/link-local/local-name targets. Off by default: such targets are
    /// refused in the proxy layer regardless of the engine. Intended for tests and local labs.
    pub allow_private_targets: bool,
}

impl ConnLimits {
    pub fn new(per_endpoint: usize, global_max: usize) -> Self {
        Self {
            per_endpoint: per_endpoint.clamp(1, Semaphore::MAX_PERMITS),
            global: Arc::new(Semaphore::new(global_max.min(Semaphore::MAX_PERMITS))),
            handshake_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(300),
            shutdown_grace: Duration::from_secs(5),
            auth_throttle: AuthThrottleConfig::default(),
            allow_private_targets: false,
        }
    }
    /// Allow loopback/private/local targets (tests and local labs only).
    pub fn allow_private_targets(mut self, yes: bool) -> Self {
        self.allow_private_targets = yes;
        self
    }
    /// Use an existing shared global semaphore.
    pub fn with_global(mut self, g: Arc<Semaphore>) -> Self {
        self.global = g;
        self
    }
}

impl Default for ConnLimits {
    fn default() -> Self {
        Self::new(512, 8192)
    }
}

/// Running proxy endpoint. Dropping it cancels everything (without waiting).
pub struct ProxyServer {
    addr: SocketAddr,
    geo_tx: watch::Sender<GeoPolicy>,
    counters: Arc<Counters>,
    cancel: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl ProxyServer {
    /// Bind and start accepting. `auth_secret` is the password for `cfg.auth.username`.
    pub async fn start(
        cfg: ProxyConfig,
        engine: Arc<dyn TorEngine>,
        geo: GeoPolicy,
        limits: ConnLimits,
        auth_secret: Option<String>,
    ) -> Result<ProxyServer> {
        Self::start_with_cancel(
            cfg,
            engine,
            geo,
            limits,
            auth_secret,
            CancellationToken::new(),
        )
        .await
    }

    /// Like [`start`](Self::start) but also stops (with drain) when `parent` is cancelled.
    pub async fn start_with_cancel(
        cfg: ProxyConfig,
        engine: Arc<dyn TorEngine>,
        geo: GeoPolicy,
        limits: ConnLimits,
        auth_secret: Option<String>,
        parent: CancellationToken,
    ) -> Result<ProxyServer> {
        let auth = match (&cfg.auth, auth_secret) {
            (Some(a), Some(secret)) => {
                if a.username.is_empty()
                    || a.username.len() > 255
                    || secret.is_empty()
                    || secret.len() > 255
                {
                    return Err(CirquoraError::InvalidConfig(
                        "auth username/password must be 1..=255 bytes".into(),
                    ));
                }
                Some(Credentials {
                    user: a.username.clone().into_bytes(),
                    secret: secret.into_bytes(),
                })
            }
            (Some(_), None) => {
                return Err(CirquoraError::InvalidConfig(
                    "auth configured but secret unavailable".into(),
                ))
            }
            (None, _) => None,
        };
        if !cfg.listen_ip.is_loopback() {
            if !cfg.allow_external {
                return Err(CirquoraError::InvalidConfig(
                    "non-loopback listen address requires allow_external".into(),
                ));
            }
            if auth.is_none() {
                return Err(CirquoraError::InvalidConfig(
                    "non-loopback listener requires authentication".into(),
                ));
            }
        }

        let listener = TcpListener::bind((cfg.listen_ip, cfg.listen_port))
            .await
            .map_err(|e| match e.kind() {
                ErrorKind::AddrInUse => CirquoraError::PortInUse(cfg.endpoint()),
                ErrorKind::PermissionDenied => CirquoraError::Io(format!(
                    "bind {}: permission denied; the port may be reserved by the OS (on Windows: \
                     Hyper-V/WSL/Docker excluded port ranges, see `netsh int ipv4 show excludedportrange protocol=tcp`) \
                     or require elevated privileges: {e}",
                    cfg.endpoint()
                )),
                _ => CirquoraError::Io(format!("bind {}: {e}", cfg.endpoint())),
            })?;
        let addr = listener.local_addr()?;

        let (geo_tx, geo_rx) = watch::channel(geo);
        let counters = Arc::new(Counters::default());
        let cancel = parent.child_token();
        let conn_cancel = CancellationToken::new();
        let ctx = Arc::new(Ctx {
            engine,
            isolation: IsolationKey(cfg.id.to_string()),
            geo: geo_rx,
            auth,
            counters: counters.clone(),
            handshake_timeout: limits.handshake_timeout,
            connect_timeout: limits.connect_timeout,
            idle_timeout: limits.idle_timeout,
            cancel: conn_cancel.clone(),
            throttle: AuthThrottle::new(limits.auth_throttle),
            allow_private_targets: limits.allow_private_targets,
        });
        let task = tokio::spawn(accept_loop(
            listener,
            ctx,
            cfg.protocol,
            Arc::new(Semaphore::new(limits.per_endpoint)),
            limits.global.clone(),
            limits.shutdown_grace,
            cancel.clone(),
            conn_cancel,
        ));
        Ok(ProxyServer {
            addr,
            geo_tx,
            counters,
            cancel,
            task: Mutex::new(Some(task)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stats(&self) -> ProxyStats {
        self.counters.snapshot()
    }

    /// Replace the geo policy; applies to connections opened after this call.
    pub fn set_geo(&self, geo: GeoPolicy) {
        self.geo_tx.send_replace(geo);
    }

    pub fn geo(&self) -> GeoPolicy {
        self.geo_tx.borrow().clone()
    }

    /// Stop accepting (port is released), drain live connections up to the grace period, then
    /// force-close the rest. Idempotent. All tasks are finished when this returns.
    pub async fn shutdown(&self) {
        self.cancel.cancel();
        let task = self.task.lock().unwrap().take();
        if let Some(t) = task {
            let _ = t.await;
        }
    }
}

impl Drop for ProxyServer {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Permits {
    _ep: OwnedSemaphorePermit,
    _global: OwnedSemaphorePermit,
    counters: Arc<Counters>,
}
impl Drop for Permits {
    fn drop(&mut self) {
        self.counters.active.fetch_sub(1, Relaxed);
    }
}

#[allow(clippy::too_many_arguments)]
async fn accept_loop(
    listener: TcpListener,
    ctx: Arc<Ctx>,
    protocol: Protocol,
    ep_sem: Arc<Semaphore>,
    global_sem: Arc<Semaphore>,
    grace: Duration,
    cancel: CancellationToken,
    conn_cancel: CancellationToken,
) {
    let tracker = TaskTracker::new();
    loop {
        let accepted = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            r = listener.accept() => r,
        };
        let (sock, peer) = match accepted {
            Ok(x) => x,
            Err(e) => {
                // EMFILE etc.: back off instead of spinning.
                tracing::warn!(error = %e, "accept failed");
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                }
                continue;
            }
        };
        let permits = match (
            ep_sem.clone().try_acquire_owned(),
            global_sem.clone().try_acquire_owned(),
        ) {
            (Ok(ep), Ok(g)) => {
                ctx.counters.active.fetch_add(1, Relaxed);
                ctx.counters.accepted.fetch_add(1, Relaxed);
                Permits {
                    _ep: ep,
                    _global: g,
                    counters: ctx.counters.clone(),
                }
            }
            _ => {
                ctx.counters.rejected.fetch_add(1, Relaxed);
                if protocol == Protocol::HttpConnect {
                    let _ = sock.try_write(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
                drop(sock);
                continue;
            }
        };
        let _ = sock.set_nodelay(true);
        let ctx = ctx.clone();
        let cc = conn_cancel.clone();
        tracker.spawn(async move {
            let _permits = permits;
            let work = async {
                handle(&ctx, protocol, sock, peer.ip()).await;
            };
            tokio::select! {
                _ = cc.cancelled() => {}
                _ = work => {}
            }
        });
    }
    // Stop listening first so the port is free, then drain.
    drop(listener);
    tracker.close();
    if tokio::time::timeout(grace, tracker.wait()).await.is_err() {
        tracing::debug!("grace expired; closing remaining connections");
    }
    conn_cancel.cancel();
    tracker.wait().await;
}

async fn handle(ctx: &Ctx, protocol: Protocol, sock: TcpStream, peer: IpAddr) {
    if ctx.peer_locked(peer) {
        return;
    }
    match protocol {
        Protocol::Socks5 => socks5::serve(ctx, sock, peer).await,
        Protocol::HttpConnect => http::serve(ctx, sock, peer).await,
    }
}
