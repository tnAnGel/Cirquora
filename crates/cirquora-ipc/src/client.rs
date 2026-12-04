//! IPC client: request/response with ids and an event stream.

use crate::error::{ClientError, IpcError};
use crate::frame::{encode_line, read_frame, FrameRead};
use crate::proto::*;
use crate::transport::{BoxIo, Endpoint};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct ClientConfig {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub max_frame_bytes: usize,
    pub event_buffer: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(10),
            max_frame_bytes: 64 * 1024 * 1024,
            event_buffer: 256,
        }
    }
}

type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<Value, WireError>>>>;

struct Inner {
    out: mpsc::Sender<Vec<u8>>,
    pending: Pending,
    next_id: AtomicU64,
    events: broadcast::Sender<Event>,
    closed: AtomicBool,
    cancel: CancellationToken,
    cfg: ClientConfig,
}

/// Cheap to clone; all clones share one connection.
#[derive(Clone)]
pub struct IpcClient {
    inner: Arc<Inner>,
    /// Shared by all clones. The reader task also holds `Arc<Inner>`, so `Inner::drop` alone
    /// would never run; when the last public handle goes away this guard cancels the tasks
    /// and the socket is closed.
    _guard: Arc<tokio_util::sync::DropGuard>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl IpcClient {
    pub async fn connect(endpoint: &Endpoint) -> Result<IpcClient, IpcError> {
        Self::connect_with(endpoint, ClientConfig::default()).await
    }

    /// Connect to a SERVICE endpoint (the daemon runs as a dedicated account, see [`crate::ServicePolicy`]).
    pub async fn connect_service(
        endpoint: &Endpoint,
        policy: &crate::ServicePolicy,
    ) -> Result<IpcClient, IpcError> {
        Self::connect_inner(endpoint, Some(policy), ClientConfig::default()).await
    }

    pub async fn connect_with(
        endpoint: &Endpoint,
        cfg: ClientConfig,
    ) -> Result<IpcClient, IpcError> {
        Self::connect_inner(endpoint, None, cfg).await
    }

    async fn connect_inner(
        endpoint: &Endpoint,
        service: Option<&crate::ServicePolicy>,
        cfg: ClientConfig,
    ) -> Result<IpcClient, IpcError> {
        let fut = connect_io(endpoint, service);
        let io = match tokio::time::timeout(cfg.connect_timeout, fut).await {
            Ok(Ok(io)) => io,
            Ok(Err(e)) => return Err(IpcError::NotRunning(endpoint.display(), e.to_string())),
            Err(_) => {
                return Err(IpcError::NotRunning(
                    endpoint.display(),
                    "connect timed out".into(),
                ))
            }
        };
        Ok(Self::from_io(io, cfg))
    }

    /// Build a client on an existing duplex stream (used by tests).
    pub fn from_io(io: BoxIo, cfg: ClientConfig) -> IpcClient {
        let (rd, mut wr) = tokio::io::split(io);
        let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
        let (ev_tx, _) = broadcast::channel(cfg.event_buffer.max(1));
        let cancel = CancellationToken::new();
        let inner = Arc::new(Inner {
            out: out_tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            events: ev_tx,
            closed: AtomicBool::new(false),
            cancel: cancel.clone(),
            cfg: cfg.clone(),
        });

        // Writer.
        let c = cancel.clone();
        tokio::spawn(async move {
            loop {
                let line = tokio::select! {
                    _ = c.cancelled() => break,
                    l = out_rx.recv() => match l { Some(l) => l, None => break },
                };
                if wr.write_all(&line).await.is_err() || wr.flush().await.is_err() {
                    c.cancel();
                    break;
                }
            }
            let _ = wr.shutdown().await;
        });

        // Reader (holds a weak-ish reference through Arc; ends on cancel/EOF).
        let rin = inner.clone();
        tokio::spawn(async move {
            let mut rd = BufReader::with_capacity(16 * 1024, rd);
            let mut buf = Vec::new();
            loop {
                let r = tokio::select! {
                    _ = rin.cancel.cancelled() => break,
                    r = read_frame(&mut rd, rin.cfg.max_frame_bytes, Duration::from_secs(30), &mut buf) => r,
                };
                match r {
                    Ok(FrameRead::Frame) => {}
                    _ => break,
                }
                let Ok(f) = serde_json::from_slice::<ServerFrame>(&buf) else {
                    continue;
                };
                if let Some(ev) = f.event {
                    let _ = rin.events.send(ev);
                } else if let Some(id) = f.id {
                    let tx = rin
                        .pending
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(&id);
                    if let Some(tx) = tx {
                        let _ = tx.send(match f.error {
                            Some(e) => Err(e),
                            None => Ok(f.result.unwrap_or(Value::Null)),
                        });
                    }
                }
                // Frames with neither id nor event (e.g. an id-less protocol error) are ignored.
            }
            rin.closed.store(true, Relaxed);
            rin.cancel.cancel();
            rin.pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear(); // wakes waiters
        });

        IpcClient {
            inner,
            _guard: Arc::new(cancel.drop_guard()),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Relaxed) || self.inner.cancel.is_cancelled()
    }

    /// Receiver for server events (after `subscribe`). Lagging receivers get
    /// `RecvError::Lagged`; treat it like `Event::Lagged` and resync.
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    pub async fn request(&self, cmd: Command) -> Result<Value, ClientError> {
        self.request_timeout(cmd, self.inner.cfg.request_timeout)
            .await
    }

    pub async fn request_timeout(
        &self,
        cmd: Command,
        timeout: Duration,
    ) -> Result<Value, ClientError> {
        if self.is_closed() {
            return Err(ClientError::Disconnected);
        }
        let id = self.inner.next_id.fetch_add(1, Relaxed);
        let line =
            encode_line(&Request::new(id, cmd)).map_err(|e| ClientError::Decode(e.to_string()))?;
        let (tx, rx) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, tx);
        let forget = |inner: &Inner| {
            inner
                .pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&id);
        };
        if self.inner.out.send(line).await.is_err() {
            forget(&self.inner);
            return Err(ClientError::Disconnected);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(ClientError::Wire(e)),
            Ok(Err(_)) => Err(ClientError::Disconnected),
            Err(_) => {
                forget(&self.inner);
                Err(ClientError::Timeout)
            }
        }
    }

    /// Typed request.
    pub async fn call<T: DeserializeOwned>(&self, cmd: Command) -> Result<T, ClientError> {
        let v = self.request(cmd).await?;
        serde_json::from_value(v).map_err(|e| ClientError::Decode(e.to_string()))
    }

    pub async fn subscribe(&self, topics: Vec<Topic>) -> Result<(), ClientError> {
        self.request(Command::Subscribe { topics })
            .await
            .map(|_| ())
    }

    pub async fn ping(&self) -> Result<Pong, ClientError> {
        self.call(Command::Ping).await
    }
}

async fn connect_io(
    endpoint: &Endpoint,
    service: Option<&crate::ServicePolicy>,
) -> std::io::Result<BoxIo> {
    #[cfg(unix)]
    {
        Ok(match service {
            Some(p) => Box::new(
                crate::transport::unix::connect_service(endpoint.path(), &p.server_uids).await?,
            ) as BoxIo,
            None => Box::new(crate::transport::unix::connect(endpoint.path()).await?) as BoxIo,
        })
    }
    #[cfg(windows)]
    {
        if service.is_some() {
            return Err(std::io::Error::other(
                "service endpoints are not implemented on Windows",
            ));
        }
        Ok(Box::new(
            crate::transport::windows::connect(endpoint.path().as_os_str()).await?,
        ))
    }
}
