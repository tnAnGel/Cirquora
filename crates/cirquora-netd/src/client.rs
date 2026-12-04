//! Async client for the orchestrator: typed methods, request timeouts, one transparent reconnect.
//! Every operation is idempotent, so retrying after a lost connection is safe.

use crate::backend::{NetBackend, OpOutcome};
use crate::datapipe::PipeTun;
use crate::error::{NetdError, Result};
use crate::exec::OpCtx;
use crate::frame::{encode_line, read_frame, FrameRead};
use crate::proto::*;
use crate::transport::{BoxIo, Endpoint};
use crate::tunfd::TunHandoff;
use async_trait::async_trait;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader, ReadHalf, WriteHalf};

pub type ConnectFuture = Pin<Box<dyn Future<Output = std::io::Result<BoxIo>> + Send>>;
/// Produces a fresh connection (real endpoint, or a duplex stream in tests).
pub type Connector = Arc<dyn Fn() -> ConnectFuture + Send + Sync>;

#[derive(Clone, Debug)]
pub struct ClientConfig {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    /// Reconnect+retry attempts after a transport failure (not after an application error).
    pub retries: u32,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(60),
            retries: 1,
        }
    }
}

struct Conn {
    rd: BufReader<ReadHalf<BoxIo>>,
    wr: WriteHalf<BoxIo>,
}

pub struct NetdClient {
    endpoint: Option<Endpoint>,
    connector: Connector,
    cfg: ClientConfig,
    conn: tokio::sync::Mutex<Option<Conn>>,
    next_id: AtomicU64,
    /// one-time protection-off confirmation token, attached to the next `disarm`/`restore`.
    off_token: std::sync::Mutex<Option<String>>,
}

impl NetdClient {
    /// Client for a real endpoint (connects lazily; first call performs `hello`).
    pub fn new(endpoint: Endpoint) -> Self {
        let ep = endpoint.clone();
        let c: Connector = Arc::new(move || {
            let e = endpoint.clone();
            Box::pin(async move { e.connect().await })
        });
        let mut me = Self::with_connector(c, ClientConfig::default());
        me.endpoint = Some(ep);
        me
    }

    /// Connect now and perform the version handshake.
    pub async fn connect(path: impl Into<String>) -> Result<Self> {
        let c = Self::new(Endpoint::system(path));
        c.hello().await?;
        Ok(c)
    }

    pub fn with_connector(connector: Connector, cfg: ClientConfig) -> Self {
        Self {
            endpoint: None,
            connector,
            cfg,
            conn: tokio::sync::Mutex::new(None),
            next_id: AtomicU64::new(1),
            off_token: std::sync::Mutex::new(None),
        }
    }

    async fn open(&self) -> Result<Conn> {
        let io = tokio::time::timeout(self.cfg.connect_timeout, (self.connector)())
            .await
            .map_err(|_| NetdError::Timeout("connect to helper".into()))??;
        let (rd, wr) = tokio::io::split(io);
        let mut c = Conn {
            rd: BufReader::new(rd),
            wr,
        };
        // Handshake on every new connection.
        match self
            .exchange(
                &mut c,
                Request::Hello {
                    version: PROTO_VERSION,
                },
            )
            .await?
        {
            ResponseBody::Hello { version, .. } if version == PROTO_VERSION => Ok(c),
            ResponseBody::Hello { version, .. } => {
                Err(NetdError::Version(format!("helper speaks {version}")))
            }
            _ => Err(NetdError::Protocol("unexpected hello reply".into())),
        }
    }

    async fn exchange(&self, c: &mut Conn, req: Request) -> Result<ResponseBody> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let line = encode_line(&RequestFrame { id, request: req })
            .map_err(|e| NetdError::Protocol(e.to_string()))?;
        let fut = async {
            c.wr.write_all(&line).await?;
            c.wr.flush().await?;
            let mut buf = Vec::new();
            loop {
                match read_frame(
                    &mut c.rd,
                    MAX_FRAME_BYTES,
                    self.cfg.request_timeout,
                    &mut buf,
                )
                .await?
                {
                    FrameRead::Frame => {}
                    FrameRead::Eof => {
                        return Err(NetdError::Io("helper closed the connection".into()))
                    }
                    FrameRead::TooLarge => {
                        return Err(NetdError::Protocol("response too large".into()))
                    }
                    FrameRead::Stalled => {
                        return Err(NetdError::Timeout("helper response stalled".into()))
                    }
                }
                let r = decode_response(&buf)?;
                // id 0 = connection-level error from the server.
                if r.id != id && r.id != 0 {
                    continue; // stale response of a timed-out earlier request
                }
                return match r.outcome {
                    Outcome::Ok { result } => Ok(result),
                    Outcome::Error { error } => Err(NetdError::from(error)),
                };
            }
        };
        tokio::time::timeout(self.cfg.request_timeout, fut)
            .await
            .map_err(|_| NetdError::Timeout("helper request".into()))?
    }

    /// Transport-level failures drop the connection (so the next attempt reconnects).
    fn is_transport(e: &NetdError) -> bool {
        matches!(
            e,
            NetdError::Io(_) | NetdError::Timeout(_) | NetdError::Protocol(_)
        )
    }

    pub async fn call(&self, req: Request) -> Result<ResponseBody> {
        let mut last = None;
        for _ in 0..=self.cfg.retries {
            let mut g = self.conn.lock().await;
            if g.is_none() {
                match self.open().await {
                    Ok(c) => *g = Some(c),
                    Err(e) => {
                        last = Some(e);
                        continue;
                    }
                }
            }
            let c = g.as_mut().expect("just opened");
            match self.exchange(c, req.clone()).await {
                Ok(r) => return Ok(r),
                Err(e) if Self::is_transport(&e) => {
                    *g = None;
                    last = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| NetdError::Io("helper unreachable".into())))
    }

    fn done(r: ResponseBody) -> Result<OpReport> {
        match r {
            ResponseBody::Done(d) => Ok(d),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }

    pub async fn hello(&self) -> Result<(String, bool)> {
        match self
            .call(Request::Hello {
                version: PROTO_VERSION,
            })
            .await?
        {
            ResponseBody::Hello {
                backend, dry_run, ..
            } => Ok((backend, dry_run)),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }
    pub async fn prepare(&self, plan: &NetPlan) -> Result<OpReport> {
        plan.validate()?;
        Self::done(self.call(Request::Prepare { plan: plan.clone() }).await?)
    }
    pub async fn arm_protection(&self, plan: &ProtectionPlan) -> Result<OpReport> {
        plan.validate()?;
        Self::done(
            self.call(Request::ArmProtection { plan: plan.clone() })
                .await?,
        )
    }
    pub async fn update_relay_allowlist(&self, relays: &[RelayAddr]) -> Result<OpReport> {
        Self::done(
            self.call(Request::UpdateRelayAllowlist {
                relays: relays.to_vec(),
            })
            .await?,
        )
    }
    pub async fn block(&self) -> Result<OpReport> {
        Self::done(self.call(Request::Block {}).await?)
    }
    pub async fn unblock(&self) -> Result<OpReport> {
        Self::done(self.call(Request::Unblock {}).await?)
    }
    pub async fn teardown(&self) -> Result<OpReport> {
        Self::done(self.call(Request::Teardown {}).await?)
    }
    /// Give the client the one-time token (from `cirquora-netd confirm`) that authorises the NEXT `disarm` or
    /// `restore`. Without it the helper refuses both from a non-root controller.
    pub fn set_off_token(&self, token: Option<String>) {
        *self.off_token.lock().unwrap() = token;
    }
    fn take_off_token(&self) -> Option<String> {
        self.off_token.lock().unwrap().take()
    }
    /// Root only (the helper refuses anyone else): mint a one-time protection-off token.
    pub async fn issue_off_token(&self) -> Result<(String, u64)> {
        match self.call(Request::IssueOffToken {}).await? {
            ResponseBody::OffToken { token, ttl_secs } => Ok((token, ttl_secs)),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }
    pub async fn disarm(&self, allow_tunnel_up: bool) -> Result<OpReport> {
        let confirm = self.take_off_token();
        Self::done(
            self.call(Request::Disarm {
                allow_tunnel_up,
                confirm,
            })
            .await?,
        )
    }
    pub async fn restore(&self) -> Result<RestoreReport> {
        let confirm = self.take_off_token();
        match self.call(Request::Restore { confirm }).await? {
            ResponseBody::Restored(r) => Ok(r),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }
    pub async fn verify(&self) -> Result<ProtectionReport> {
        match self.call(Request::Verify {}).await? {
            ResponseBody::Report(r) => Ok(r),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }
    pub async fn status(&self) -> Result<NetStatus> {
        match self.call(Request::Status {}).await? {
            ResponseBody::Status(r) => Ok(r),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }
    /// Re-measure and repair after wake / gateway or interface change (see `Engine::reconcile`).
    pub async fn reconcile(&self) -> Result<ReconcileReport> {
        match self.call(Request::Reconcile {}).await? {
            ResponseBody::Reconciled(r) => Ok(r),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }

    /// Receive the prepared TUN from the helper (call after `prepare`/`verify` succeeded).
    ///
    /// Unix: a DEDICATED connection to the helper's socket delivers the descriptor as `SCM_RIGHTS`
    /// ([`TunHandoff::into_fd`] -> `cirquora-system`'s `FdSource`: `Utun` framing on macOS, `Raw` on Linux).
    /// Windows: the helper keeps the Wintun session and this opens the authenticated data pipe
    /// ([`TunHandoff::into_pipe`], a `TunDevice`-shaped `PipeTun`). Needs a client built with
    /// [`NetdClient::new`] (a real endpoint); after a `reconcile` that reports `tun_recreated`, call it again.
    pub async fn tun_handoff(&self) -> Result<TunHandoff> {
        let ep = self.endpoint.clone().ok_or_else(|| {
            NetdError::Unsupported(
                "tun_handoff needs a client created with NetdClient::new(endpoint)".into(),
            )
        })?;
        #[cfg(unix)]
        {
            crate::tunfd::unix::handoff(&ep, self.cfg.request_timeout).await
        }
        #[cfg(windows)]
        {
            let _ = &ep;
            self.tun_handoff_via(|pipe| async move {
                let c = crate::transport::windows::connect(std::ffi::OsStr::new(&pipe)).await?;
                Ok(Box::new(c) as BoxIo)
            })
            .await
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = ep;
            Err(NetdError::Unsupported("unsupported platform".into()))
        }
    }

    /// The data-pipe flavour of the handoff over the ordinary control connection; `connect_data` opens the data
    /// pipe by name (Windows: the named pipe; tests: an in-memory stream).
    pub async fn tun_handoff_via<F, Fut>(&self, connect_data: F) -> Result<TunHandoff>
    where
        F: FnOnce(String) -> Fut,
        Fut: Future<Output = std::io::Result<BoxIo>>,
    {
        let info = crate::tunfd::expect_info(self.call(Request::TunHandoff {}).await?)?;
        match info.transport {
            TunTransport::DataPipe { pipe, token } => {
                let io = tokio::time::timeout(self.cfg.connect_timeout, connect_data(pipe))
                    .await
                    .map_err(|_| NetdError::Timeout("connect to the data pipe".into()))??;
                let tun = PipeTun::authenticate(io, &token, info.mtu as usize).await?;
                Ok(TunHandoff::Pipe(crate::tunfd::PipeHandoff {
                    tun,
                    name: info.name,
                }))
            }
            TunTransport::ScmRights => Err(NetdError::Unsupported(
                "the helper offered a descriptor; use tun_handoff() on a real unix endpoint".into(),
            )),
        }
    }

    pub async fn heartbeat(&self) -> Result<()> {
        match self.call(Request::Heartbeat {}).await? {
            ResponseBody::Pong => Ok(()),
            _ => Err(NetdError::Protocol("unexpected reply type".into())),
        }
    }
}

fn outcome(r: OpReport) -> OpOutcome {
    OpOutcome {
        changed: r.changed,
        notes: r.notes,
    }
}

/// The client is itself a [`NetBackend`] (remote), so `Engine::new(Arc::new(client))` gives the orchestrator
/// the connect/disconnect flows with rollback. `OpCtx` is ignored: dry-run is a property of the helper process
/// (`cirquora-netd --dry-run`), reported by `hello`. The helper's own `Engine` still enforces the order guards.
#[async_trait]
impl NetBackend for NetdClient {
    fn name(&self) -> &'static str {
        "netd-client"
    }
    async fn capabilities(&self, _: &OpCtx) -> Result<Capabilities> {
        Ok(Capabilities {
            backend: "netd-client".into(),
            can_arm: true,
            can_tun: true,
            persistent_rules: true,
            notes: vec![],
        })
    }
    async fn arm_protection(&self, plan: &ProtectionPlan, _: &OpCtx) -> Result<OpOutcome> {
        NetdClient::arm_protection(self, plan).await.map(outcome)
    }
    async fn update_relay_allowlist(&self, relays: &[RelayAddr], _: &OpCtx) -> Result<OpOutcome> {
        NetdClient::update_relay_allowlist(self, relays)
            .await
            .map(outcome)
    }
    async fn block(&self, _: &OpCtx) -> Result<OpOutcome> {
        NetdClient::block(self).await.map(outcome)
    }
    async fn unblock(&self, _: &OpCtx) -> Result<OpOutcome> {
        NetdClient::unblock(self).await.map(outcome)
    }
    async fn prepare(&self, plan: &NetPlan, _: &OpCtx) -> Result<OpOutcome> {
        NetdClient::prepare(self, plan).await.map(outcome)
    }
    async fn teardown(&self, _: &OpCtx) -> Result<OpOutcome> {
        NetdClient::teardown(self).await.map(outcome)
    }
    async fn disarm(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        NetdClient::disarm(self, ctx.allow_tunnel_up())
            .await
            .map(outcome)
    }
    async fn restore(&self, _: &OpCtx) -> Result<RestoreReport> {
        NetdClient::restore(self).await
    }
    async fn verify(&self, _: &OpCtx) -> Result<ProtectionReport> {
        NetdClient::verify(self).await
    }
    async fn status(&self, _: &OpCtx) -> Result<NetStatus> {
        NetdClient::status(self).await
    }
}
