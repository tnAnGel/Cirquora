//! IPC server generic over a [`Handler`].
//!
//! Resource bounds: max connections, max in-flight requests per connection, bounded outbound
//! queue per connection, max frame size, per-request timeout, per-write timeout. A subscriber
//! that cannot keep up loses events (it is told via `lagged`) and is disconnected if it stays
//! stuck; the server never buffers without bound.

use crate::error::IpcError;
use crate::frame::{encode_line, read_frame, FrameRead};
use crate::proto::*;
use crate::transport::{BoxIo, Endpoint};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

#[async_trait]
pub trait Handler: Send + Sync + 'static {
    /// Execute one command. `Ping`, `Subscribe` and `Unsubscribe` are answered by the server
    /// itself and never reach the handler.
    async fn handle(&self, cmd: Command) -> Result<Value, WireError>;
    /// Source of events; each subscribed connection gets its own receiver.
    fn events(&self) -> broadcast::Receiver<Event>;
}

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub max_frame_bytes: usize,
    pub request_timeout: Duration,
    pub partial_frame_timeout: Duration,
    pub write_timeout: Duration,
    pub max_connections: usize,
    pub max_inflight_per_conn: usize,
    pub outbound_queue: usize,
    /// Consecutive dropped events after which a stuck subscriber is disconnected.
    pub max_consecutive_event_drops: u32,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            max_frame_bytes: 10 * 1024 * 1024,
            request_timeout: Duration::from_secs(60),
            partial_frame_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(10),
            max_connections: 64,
            max_inflight_per_conn: 32,
            outbound_queue: 256,
            max_consecutive_event_drops: 512,
        }
    }
}

#[derive(Default, Debug)]
pub struct ServerStats {
    pub active_connections: AtomicUsize,
    pub total_connections: AtomicU64,
    pub rejected_connections: AtomicU64,
    pub dropped_events: AtomicU64,
    pub slow_disconnects: AtomicU64,
    pub bad_frames: AtomicU64,
}

pub struct IpcServer {
    endpoint: Endpoint,
    cancel: CancellationToken,
    tracker: TaskTracker,
    stats: Arc<ServerStats>,
}

impl IpcServer {
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
    pub fn stats(&self) -> Arc<ServerStats> {
        self.stats.clone()
    }

    /// Bind the endpoint and start serving in the background.
    pub async fn bind<H: Handler>(
        endpoint: Endpoint,
        handler: Arc<H>,
        cfg: ServerConfig,
    ) -> Result<IpcServer, IpcError> {
        Self::bind_inner(endpoint, None, handler, cfg).await
    }

    /// Bind a SERVICE endpoint (the daemon runs as a dedicated account; only the listed interactive users may
    /// connect). See [`crate::ServicePolicy`]. Unix only; on Windows this is refused.
    pub async fn bind_service<H: Handler>(
        endpoint: Endpoint,
        policy: crate::ServicePolicy,
        handler: Arc<H>,
        cfg: ServerConfig,
    ) -> Result<IpcServer, IpcError> {
        Self::bind_inner(endpoint, Some(policy), handler, cfg).await
    }

    async fn bind_inner<H: Handler>(
        endpoint: Endpoint,
        service: Option<crate::ServicePolicy>,
        handler: Arc<H>,
        cfg: ServerConfig,
    ) -> Result<IpcServer, IpcError> {
        let cancel = CancellationToken::new();
        let tracker = TaskTracker::new();
        let stats = Arc::new(ServerStats::default());
        let shared = Arc::new(Shared {
            handler,
            cfg: cfg.clone(),
            stats: stats.clone(),
            conn_permits: Arc::new(Semaphore::new(cfg.max_connections.max(1))),
            tracker: tracker.clone(),
            cancel: cancel.clone(),
        });

        #[cfg(unix)]
        {
            let listener = match &service {
                Some(_) => crate::transport::unix::bind_service(endpoint.path()).await?,
                None => crate::transport::unix::bind(endpoint.path()).await?,
            };
            let own = crate::transport::unix::own_uid()?;
            let sh = shared.clone();
            tracker.spawn(async move {
                loop {
                    let accepted = tokio::select! {
                        _ = sh.cancel.cancelled() => break,
                        a = listener.accept() => a,
                    };
                    let stream = match accepted {
                        Ok((s, _)) => s,
                        Err(e) => {
                            tracing::warn!(error = %e, "ipc accept failed");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let admitted = |uid: u32| match &service {
                        Some(p) => crate::transport::unix::peer_allowed_service(uid, &p.client_uids),
                        None => crate::transport::unix::peer_allowed(uid, own),
                    };
                    match stream.peer_cred() {
                        Ok(c) if admitted(c.uid()) => {}
                        Ok(c) => {
                            tracing::warn!(peer_uid = c.uid(), "ipc peer rejected (uid mismatch)");
                            sh.stats.rejected_connections.fetch_add(1, Relaxed);
                            continue;
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "ipc peer credential check failed; rejecting");
                            sh.stats.rejected_connections.fetch_add(1, Relaxed);
                            continue;
                        }
                    }
                    sh.clone().spawn_conn(Box::new(stream));
                }
            });
        }

        #[cfg(windows)]
        {
            if service.is_some() {
                return Err(IpcError::Insecure(
                    "service endpoints are not implemented on Windows (named-pipe DACL for a service account is unverified work)".into(),
                ));
            }
            use crate::transport::windows as w;
            let name = endpoint.path().as_os_str().to_owned();
            let server = w::create_first(&name).map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    IpcError::AlreadyRunning(endpoint.display())
                } else {
                    IpcError::Io(e)
                }
            })?;
            let sh = shared.clone();
            tracker.spawn(async move {
                // `None` = no listening instance right now (creating the next one failed):
                // retry with backoff instead of ending the loop and leaving a dead IPC.
                let mut server = Some(server);
                let mut backoff = Duration::from_millis(50);
                loop {
                    let Some(srv) = server.as_mut() else {
                        match w::create_next(&name) {
                            Ok(n) => {
                                server = Some(n);
                                backoff = Duration::from_millis(50);
                            }
                            Err(e) => {
                                tracing::error!(error = %e, "cannot create pipe instance; retrying");
                                tokio::select! {
                                    _ = sh.cancel.cancelled() => break,
                                    _ = tokio::time::sleep(backoff) => {}
                                }
                                backoff = (backoff * 2).min(Duration::from_secs(5));
                            }
                        }
                        continue;
                    };
                    let r = tokio::select! {
                        _ = sh.cancel.cancelled() => break,
                        r = srv.connect() => r,
                    };
                    // Prefer to have the next instance ready before handing this one off.
                    let next = match w::create_next(&name) {
                        Ok(n) => Some(n),
                        Err(e) => {
                            tracing::error!(error = %e, "cannot create next pipe instance; will retry");
                            None
                        }
                    };
                    let connected = std::mem::replace(&mut server, next);
                    match (r, connected) {
                        (Ok(()), Some(c)) => sh.clone().spawn_conn(Box::new(c)),
                        (Err(e), _) => tracing::warn!(error = %e, "ipc pipe connect failed"),
                        _ => {}
                    }
                }
            });
        }

        Ok(IpcServer {
            endpoint,
            cancel,
            tracker,
            stats,
        })
    }

    /// Stop accepting, close connections (waiting up to `grace`) and remove the socket file.
    pub async fn shutdown(&self, grace: Duration) {
        self.cancel.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(grace, self.tracker.wait()).await;
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(self.endpoint.path());
        }
    }
}

struct Shared<H> {
    handler: Arc<H>,
    cfg: ServerConfig,
    stats: Arc<ServerStats>,
    conn_permits: Arc<Semaphore>,
    tracker: TaskTracker,
    cancel: CancellationToken,
}

impl<H: Handler> Shared<H> {
    fn spawn_conn(self: Arc<Self>, io: BoxIo) {
        let permit = match self.conn_permits.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => {
                self.stats.rejected_connections.fetch_add(1, Relaxed);
                tracing::warn!("ipc connection limit reached; rejecting");
                return;
            }
        };
        self.stats.total_connections.fetch_add(1, Relaxed);
        self.stats.active_connections.fetch_add(1, Relaxed);
        let sh = self.clone();
        self.tracker.spawn(async move {
            serve_conn(sh.clone(), io).await;
            sh.stats.active_connections.fetch_sub(1, Relaxed);
            drop(permit);
        });
    }
}

struct Conn {
    out: mpsc::Sender<Vec<u8>>,
    cancel: CancellationToken,
    write_timeout: Duration,
}

impl Conn {
    /// Responses must not be dropped: wait (bounded) for queue space, else kill the connection.
    async fn send(&self, f: &ServerFrame) {
        let line = match encode_line(f) {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(error = %e, "cannot encode ipc frame");
                return;
            }
        };
        if self
            .out
            .send_timeout(line, self.write_timeout)
            .await
            .is_err()
        {
            self.cancel.cancel();
        }
    }
}

async fn writer_loop(
    mut w: impl tokio::io::AsyncWrite + Unpin,
    mut rx: mpsc::Receiver<Vec<u8>>,
    write_timeout: Duration,
    cancel: CancellationToken,
    on_fail: CancellationToken,
) {
    loop {
        // Drain queued frames before honouring cancellation so the last response
        // (e.g. `frame_too_large`) is delivered.
        let line = match rx.try_recv() {
            Ok(l) => l,
            Err(_) => tokio::select! {
                // Re-check the queue after observing cancellation: a frame queued just before
                // the cancel (select! picks a ready branch at random) must not be lost when a
                // client half-closes right after its last request.
                _ = cancel.cancelled() => match rx.try_recv() { Ok(l) => l, Err(_) => break },
                l = rx.recv() => match l { Some(l) => l, None => break },
            },
        };
        let ok = tokio::time::timeout(write_timeout, async {
            w.write_all(&line).await?;
            w.flush().await
        })
        .await;
        if !matches!(ok, Ok(Ok(()))) {
            on_fail.cancel();
            break;
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), w.shutdown()).await;
}

fn extract_id(buf: &[u8]) -> Option<u64> {
    #[derive(serde::Deserialize)]
    struct IdOnly {
        id: Option<u64>,
    }
    serde_json::from_slice::<IdOnly>(buf)
        .ok()
        .and_then(|v| v.id)
}

fn sorted(g: &HashSet<Topic>) -> Vec<Topic> {
    let mut v: Vec<Topic> = g.iter().copied().collect();
    v.sort();
    v
}

async fn serve_conn<H: Handler>(sh: Arc<Shared<H>>, io: BoxIo) {
    let cfg = &sh.cfg;
    let cancel = sh.cancel.child_token();
    let (rd, wr) = tokio::io::split(io);
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(cfg.outbound_queue.max(1));
    // The writer is cancelled separately so it can flush pending frames on a graceful close.
    let writer_cancel = CancellationToken::new();
    let writer = tokio::spawn(writer_loop(
        wr,
        out_rx,
        cfg.write_timeout,
        writer_cancel.clone(),
        cancel.clone(),
    ));
    let conn = Arc::new(Conn {
        out: out_tx,
        cancel: cancel.clone(),
        write_timeout: cfg.write_timeout,
    });
    let topics: Arc<Mutex<HashSet<Topic>>> = Arc::new(Mutex::new(HashSet::new()));
    let mut forwarder_started = false;
    let inflight = Arc::new(Semaphore::new(cfg.max_inflight_per_conn.max(1)));
    let mut reader = BufReader::with_capacity(16 * 1024, rd);
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut close_after_flush = false;

    loop {
        let r = tokio::select! {
            _ = cancel.cancelled() => break,
            r = read_frame(&mut reader, cfg.max_frame_bytes, cfg.partial_frame_timeout, &mut buf) => r,
        };
        match r {
            Ok(FrameRead::Frame) => {}
            Ok(FrameRead::Eof) | Err(_) => break,
            Ok(FrameRead::TooLarge) => {
                sh.stats.bad_frames.fetch_add(1, Relaxed);
                conn.send(&ServerFrame::err(
                    None,
                    WireError::new(
                        "frame_too_large",
                        format!("frame exceeds {} bytes", cfg.max_frame_bytes),
                    ),
                ))
                .await;
                close_after_flush = true;
                break;
            }
            Ok(FrameRead::Stalled) => {
                sh.stats.bad_frames.fetch_add(1, Relaxed);
                break;
            }
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let req: Request = match serde_json::from_slice(&buf) {
            Ok(r) => r,
            Err(e) => {
                sh.stats.bad_frames.fetch_add(1, Relaxed);
                conn.send(&ServerFrame::err(
                    extract_id(&buf),
                    WireError::bad_request(format!("invalid request: {e}")),
                ))
                .await;
                continue;
            }
        };
        let id = req.id;
        if req.protocol_version > PROTOCOL_VERSION {
            conn.send(&ServerFrame::err(
                Some(id),
                WireError::new(
                    "unsupported_version",
                    format!(
                        "server speaks protocol {PROTOCOL_VERSION}, request uses {}",
                        req.protocol_version
                    ),
                ),
            ))
            .await;
            continue;
        }
        match req.command {
            Command::Ping => {
                let v = serde_json::to_value(Pong {
                    protocol_version: PROTOCOL_VERSION,
                })
                .unwrap_or(Value::Null);
                conn.send(&ServerFrame::ok(id, v)).await;
            }
            Command::Subscribe { topics: t } => {
                let active = {
                    let mut g = topics.lock().unwrap_or_else(|p| p.into_inner());
                    g.extend(t);
                    sorted(&g)
                };
                if !forwarder_started {
                    forwarder_started = true;
                    tokio::spawn(forward_events(
                        sh.clone(),
                        conn.clone(),
                        topics.clone(),
                        sh.handler.events(),
                    ));
                }
                conn.send(&ServerFrame::ok(
                    id,
                    serde_json::json!({ "subscribed": active }),
                ))
                .await;
            }
            Command::Unsubscribe { topics: t } => {
                let active = {
                    let mut g = topics.lock().unwrap_or_else(|p| p.into_inner());
                    for x in t {
                        g.remove(&x);
                    }
                    sorted(&g)
                };
                conn.send(&ServerFrame::ok(
                    id,
                    serde_json::json!({ "subscribed": active }),
                ))
                .await;
            }
            cmd => {
                let permit = match inflight.clone().try_acquire_owned() {
                    Ok(p) => p,
                    Err(_) => {
                        conn.send(&ServerFrame::err(
                            Some(id),
                            WireError::new("overloaded", "too many in-flight requests"),
                        ))
                        .await;
                        continue;
                    }
                };
                let sh2 = sh.clone();
                let conn2 = conn.clone();
                let cancel2 = cancel.clone();
                tokio::spawn(async move {
                    let method = cmd.method();
                    let res = tokio::select! {
                        _ = cancel2.cancelled() => { drop(permit); return; }
                        r = tokio::time::timeout(sh2.cfg.request_timeout, sh2.handler.handle(cmd)) => r,
                    };
                    let frame = match res {
                        Ok(Ok(v)) => ServerFrame::ok(id, v),
                        Ok(Err(e)) => ServerFrame::err(Some(id), e),
                        Err(_) => ServerFrame::err(
                            Some(id),
                            WireError::new("timeout", format!("{method} timed out")),
                        ),
                    };
                    conn2.send(&frame).await;
                    drop(permit);
                });
            }
        }
    }
    cancel.cancel();
    if close_after_flush {
        // Let the writer drain (bounded by write_timeout per frame), then stop it.
        let w = writer_cancel.clone();
        let _ = tokio::time::timeout(Duration::from_millis(500), async {
            while conn.out.capacity() < conn.out.max_capacity() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        w.cancel();
    } else {
        writer_cancel.cancel();
    }
    let _ = writer.await;
}

async fn forward_events<H: Handler>(
    sh: Arc<Shared<H>>,
    conn: Arc<Conn>,
    topics: Arc<Mutex<HashSet<Topic>>>,
    mut rx: broadcast::Receiver<Event>,
) {
    let mut pending_lag: u64 = 0;
    let mut consecutive: u32 = 0;
    loop {
        let ev = tokio::select! {
            _ = conn.cancel.cancelled() => break,
            r = rx.recv() => match r {
                Ok(ev) => Some(ev),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    pending_lag += n;
                    sh.stats.dropped_events.fetch_add(n, Relaxed);
                    None
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
        };
        if let Some(ev) = &ev {
            let wanted = match ev.topic() {
                Some(t) => topics
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .contains(&t),
                None => true,
            };
            if !wanted {
                continue;
            }
        }
        // If we owe the client a lag notice, send it first.
        if pending_lag > 0 {
            let notice = Event::Lagged {
                skipped: pending_lag,
            };
            if let Ok(line) = encode_line(&ServerFrame::event(notice)) {
                if conn.out.try_send(line).is_ok() {
                    pending_lag = 0;
                }
            }
        }
        let Some(ev) = ev else { continue };
        let Ok(line) = encode_line(&ServerFrame::event(ev)) else {
            continue;
        };
        match conn.out.try_send(line) {
            Ok(()) => consecutive = 0,
            Err(mpsc::error::TrySendError::Full(_)) => {
                pending_lag += 1;
                consecutive += 1;
                sh.stats.dropped_events.fetch_add(1, Relaxed);
                if consecutive >= sh.cfg.max_consecutive_event_drops {
                    tracing::warn!("disconnecting stuck ipc subscriber");
                    sh.stats.slow_disconnects.fetch_add(1, Relaxed);
                    conn.cancel.cancel();
                    break;
                }
            }
            Err(mpsc::error::TrySendError::Closed(_)) => break,
        }
    }
}
