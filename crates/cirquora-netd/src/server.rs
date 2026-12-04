//! The privileged process loop: authenticated, rate-limited, validated, audited request handling.
//! Generic over the byte stream so it is tested over `tokio::io::duplex`; `transport` supplies the
//! root-owned Unix socket / SDDL-restricted Windows pipe with peer identity.

use crate::audit::{summarize, AuditEvent, AuditSink, TracingAudit};
use crate::datapipe::DataSessions;
use crate::engine::Engine;
use crate::error::{NetdError, Result};
use crate::frame::{encode_line, read_frame, FrameRead};
use crate::peer::{PeerIdentity, PeerPolicy};
use crate::proto::*;
use crate::ratelimit::RateLimiter;
use crate::tunfd::{FdPayload, FdSender, TunEndpoint};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::Instant;

#[derive(Clone)]
pub struct ServerConfig {
    pub peer_policy: PeerPolicy,
    pub max_frame_bytes: usize,
    pub partial_frame_timeout: Duration,
    /// A connection with no request for this long is closed.
    pub conn_idle_timeout: Duration,
    pub write_timeout: Duration,
    pub max_connections: usize,
    /// Per-connection bucket (all requests).
    pub rate_burst: u32,
    pub rate_per_sec: f64,
    /// Global bucket for state-changing requests.
    pub mutating_burst: u32,
    pub mutating_per_sec: f64,
    /// Close the connection after this many undecodable frames.
    pub max_bad_frames: u32,
    /// NOT default. See `NetdConfig::restore_on_idle_secs`.
    pub restore_on_idle: Option<Duration>,
    pub audit: Arc<dyn AuditSink>,
    /// Upper bound of one operation as seen by the controller. The operation itself is NOT cancelled when it is
    /// exceeded (a half-run backend step would be worse than a slow one): the controller gets `Timeout` and
    /// can `status`/`restore`.
    pub op_timeout: Duration,
    /// Extra connections beyond `max_connections` that may only run the emergency ops (`restore`, `block`) and
    /// read-only ones, so a full house of connections can never keep the user from getting the network back.
    pub emergency_reserve: usize,
    /// Name of the data pipe announced by `tun_handoff` on Windows.
    pub data_pipe_name: String,
    /// Period of the self-check/reconcile loop (see `NetdConfig::reconcile_secs`); `None` = off.
    pub reconcile_every: Option<Duration>,
    /// Every Nth tick the check is the deep (`verify`-based) one.
    pub reconcile_deep_every: u32,
    /// Period of the cheap kill-switch liveness check; `None` = off. A vanished table is re-armed at once.
    pub fast_check_every: Option<Duration>,
    /// `disarm`/`restore` from a non-root controller need a one-time token minted by root. `false` only in
    /// tests that drive the server with a mock peer; the helper binary sets it from `require_off_confirmation`.
    pub off_confirmation: bool,
    /// Lifetime of a minted token.
    pub off_token_ttl: Duration,
    /// In depth: refuse an `arm_protection`/`prepare` whose identity is the connecting controller's own uid/gid.
    /// Redundant with the `netd.json` invariant (`allowed_uids` disjoint from `engine_uids`, enforced at start-up),
    /// so it is `false` for the in-process test rigs (they use one uid for everything); the helper binary sets it.
    pub reject_self_identity: bool,
}

impl ServerConfig {
    pub fn new(peer_policy: PeerPolicy) -> Self {
        Self {
            peer_policy,
            max_frame_bytes: MAX_FRAME_BYTES,
            partial_frame_timeout: Duration::from_secs(5),
            conn_idle_timeout: Duration::from_secs(300),
            write_timeout: Duration::from_secs(10),
            max_connections: 4,
            rate_burst: 40,
            rate_per_sec: 20.0,
            mutating_burst: 12,
            mutating_per_sec: 4.0,
            max_bad_frames: 5,
            restore_on_idle: None,
            audit: Arc::new(TracingAudit),
            op_timeout: Duration::from_secs(120),
            emergency_reserve: 2,
            data_pipe_name: crate::config::default_data_pipe().to_string(),
            reconcile_every: None,
            reconcile_deep_every: 6,
            fast_check_every: None,
            off_confirmation: false,
            off_token_ttl: Duration::from_secs(60),
            reject_self_identity: false,
        }
    }
}

pub struct NetdServer {
    engine: Arc<Engine>,
    cfg: ServerConfig,
    mutating: Mutex<RateLimiter>,
    conns: AtomicUsize,
    last_seen: Mutex<Instant>,
    idle_fired: Mutex<bool>,
    sessions: Arc<DataSessions>,
    off_tokens: Mutex<Vec<(String, Instant)>>,
    drift: std::sync::atomic::AtomicU64,
}

impl NetdServer {
    pub fn new(engine: Arc<Engine>, cfg: ServerConfig) -> Arc<Self> {
        Arc::new(Self {
            mutating: Mutex::new(RateLimiter::new(cfg.mutating_burst, cfg.mutating_per_sec)),
            engine,
            cfg,
            conns: AtomicUsize::new(0),
            last_seen: Mutex::new(Instant::now()),
            idle_fired: Mutex::new(false),
            sessions: DataSessions::new(),
            off_tokens: Mutex::new(vec![]),
            drift: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Tokens of pending Windows data-pipe sessions (the pipe accept loop claims them).
    pub fn data_sessions(&self) -> &Arc<DataSessions> {
        &self.sessions
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }
    pub fn config(&self) -> &ServerConfig {
        &self.cfg
    }
    pub fn connections(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }

    /// Mint a one-time protection-off token (root only; the caller checked). 128 bit, hex.
    fn mint_off_token(&self) -> Result<String> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b)
            .map_err(|e| NetdError::backend("issue_off_token", format!("no randomness: {e}")))?;
        let t: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let mut g = self.off_tokens.lock().unwrap();
        let ttl = self.cfg.off_token_ttl;
        g.retain(|(_, at)| at.elapsed() < ttl);
        if g.len() >= 8 {
            g.remove(0);
        }
        g.push((t.clone(), Instant::now()));
        Ok(t)
    }

    /// Consume a token: present, fresh and equal (constant-time compare). One use, valid or not the token
    /// presented is not reusable.
    fn consume_off_token(&self, presented: Option<&str>) -> Result<()> {
        let deny = || {
            NetdError::Unauthorized(
                "turning protection off needs a fresh confirmation token: run `cirquora-netd confirm` as root \
                 (polkit/sudo authenticated) and pass the token; or use cirquora-restore as root"
                    .into(),
            )
        };
        let Some(p) = presented else {
            return Err(deny());
        };
        let ttl = self.cfg.off_token_ttl;
        let mut g = self.off_tokens.lock().unwrap();
        g.retain(|(_, at)| at.elapsed() < ttl);
        let mut found = None;
        for (i, (t, _)) in g.iter().enumerate() {
            let (a, b) = (t.as_bytes(), p.as_bytes());
            let diff = a.len() ^ b.len()
                | a.iter()
                    .zip(b)
                    .fold(0usize, |d, (x, y)| d | (x ^ y) as usize);
            if diff == 0 {
                found = Some(i);
            }
        }
        match found {
            Some(i) => {
                g.remove(i);
                Ok(())
            }
            None => Err(deny()),
        }
    }

    /// Off-confirmation gate: the SERVER decides whether this peer may turn protection off.
    fn gate_request(&self, req: &Request, peer: &PeerIdentity) -> Result<()> {
        match req {
            Request::IssueOffToken {} if !peer.is_root() => Err(NetdError::Unauthorized(
                "only root/SYSTEM may mint a protection-off token (run `cirquora-netd confirm` through \
                 pkexec/sudo)"
                    .into(),
            )),
            Request::Disarm { confirm, .. } | Request::Restore { confirm }
                if self.cfg.off_confirmation && !peer.is_root() =>
            {
                self.consume_off_token(confirm.as_deref())
            }
            // In depth: a controller may not exempt itself (its own uid/gid) from the kill switch.
            Request::ArmProtection { plan } if self.cfg.reject_self_identity => {
                Self::identity_is_not_peer(&plan.identity, peer)
            }
            Request::Prepare { plan } if self.cfg.reject_self_identity => {
                Self::identity_is_not_peer(&plan.identity, peer)
            }
            _ => Ok(()),
        }
    }

    fn identity_is_not_peer(id: &ProcessIdentity, peer: &PeerIdentity) -> Result<()> {
        if let PeerIdentity::Unix { uid, gid, .. } = peer {
            if *uid != 0 && id.uid == Some(*uid) {
                return Err(NetdError::Invalid(format!(
                    "identity.uid {uid} is the controller's own uid: the engine identity must be a dedicated account"
                )));
            }
            if *uid != 0 && id.gid == Some(*gid) {
                return Err(NetdError::Invalid(format!(
                    "identity.gid {gid} is the controller's own primary group: the engine identity must be dedicated"
                )));
            }
        }
        Ok(())
    }

    fn touch(&self) {
        *self.last_seen.lock().unwrap() = Instant::now();
        *self.idle_fired.lock().unwrap() = false;
    }

    /// Dead-man policy tick (only acts when `restore_on_idle` is configured; default is OFF so that the
    /// protection outlives a vanished daemon). Returns true when it ran the emergency restore.
    pub async fn watchdog_tick(&self) -> bool {
        let Some(limit) = self.cfg.restore_on_idle else {
            return false;
        };
        if self.connections() > 0 || self.last_seen.lock().unwrap().elapsed() < limit {
            return false;
        }
        {
            let mut f = self.idle_fired.lock().unwrap();
            if *f {
                return false;
            }
            *f = true;
        }
        self.cfg.audit.record(&AuditEvent::new(
            "watchdog",
            "restore",
            "idle_policy",
            format!("no controller for {}s", limit.as_secs()),
        ));
        let _ = self.engine.restore().await;
        true
    }

    pub fn spawn_watchdog(self: &Arc<Self>, cancel: tokio_util::sync::CancellationToken) {
        let Some(limit) = self.cfg.restore_on_idle else {
            return;
        };
        let me = self.clone();
        let period = (limit / 4).max(Duration::from_secs(1));
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tokio::time::sleep(period) => { me.watchdog_tick().await; }
                }
            }
        });
    }

    /// Number of times the fast check found the kill switch gone (another tool flushed the ruleset, firewall
    /// reload, BFE restart) and re-armed it. Each one is also audited as outcome `drift`.
    pub fn drift_incidents(&self) -> u64 {
        self.drift.load(Ordering::SeqCst)
    }

    fn record_drift(&self, r: &ReconcileReport) {
        self.drift.fetch_add(1, Ordering::SeqCst);
        tracing::warn!(
            rearmed = r.rearmed,
            errors = ?r.errors,
            "kill switch vanished (foreign flush/reload?): re-armed"
        );
        self.cfg.audit.record(&AuditEvent::new(
            "self",
            "reconcile",
            "drift",
            format!(
                "kill switch gone, rearmed={} errors={}",
                r.rearmed,
                r.errors.len()
            ),
        ));
    }

    /// Self-check loops: (1) the FAST one (`fast_check_every`, default 1 s): one cheap measurement, re-arm a
    /// vanished kill switch and record the incident as `drift`; (2) the SLOW one (`reconcile_every`): re-measure
    /// and repair routes/DNS/TUN drift (see `Engine::reconcile`), every Nth tick with the deep `verify`.
    pub fn spawn_reconciler(self: &Arc<Self>, cancel: tokio_util::sync::CancellationToken) {
        let (fast, slow) = (self.cfg.fast_check_every, self.cfg.reconcile_every);
        let Some(tick) = fast.or(slow) else {
            return;
        };
        let slow_n: u64 = match (fast, slow) {
            (Some(f), Some(s)) => (s.as_millis() / f.as_millis().max(1)).max(1) as u64,
            _ => 1,
        };
        let me = self.clone();
        tokio::spawn(async move {
            let (mut n, mut slow_runs): (u64, u64) = (0, 0);
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tokio::time::sleep(tick) => {}
                }
                n += 1;
                if slow.is_none() || !n.is_multiple_of(slow_n) {
                    match me.engine.fast_check().await {
                        Ok(Some(r)) => me.record_drift(&r),
                        Ok(None) => {}
                        Err(e) => tracing::warn!("fast check failed: {e}"),
                    }
                    continue;
                }
                slow_runs += 1;
                let deep = slow_runs.is_multiple_of(me.cfg.reconcile_deep_every.max(1) as u64);
                match me.engine.reconcile_tick(deep).await {
                    Ok(r) if r.rearmed || r.reprepared || !r.errors.is_empty() => {
                        if r.rearmed {
                            me.record_drift(&r);
                        }
                        tracing::warn!(rearmed = r.rearmed, reprepared = r.reprepared, errors = ?r.errors, "reconcile repaired the network state");
                        me.cfg.audit.record(&AuditEvent::new(
                            "self",
                            "reconcile",
                            if r.errors.is_empty() {
                                "repaired"
                            } else {
                                "errors"
                            },
                            format!(
                                "rearmed={} reprepared={} tun_recreated={}",
                                r.rearmed, r.reprepared, r.tun_recreated
                            ),
                        ));
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!("reconcile tick failed: {e}"),
                }
            }
        });
    }

    async fn write<W: AsyncWrite + Unpin>(&self, w: &mut W, f: &ResponseFrame) -> bool {
        let Ok(line) = encode_line(f) else {
            return false;
        };
        matches!(
            tokio::time::timeout(self.cfg.write_timeout, async {
                w.write_all(&line).await?;
                w.flush().await
            })
            .await,
            Ok(Ok(()))
        )
    }

    fn err_frame(id: u64, e: &NetdError) -> ResponseFrame {
        ResponseFrame {
            id,
            outcome: Outcome::Error { error: e.to_wire() },
        }
    }

    async fn dispatch(&self, req: &Request) -> Result<(ResponseBody, Option<FdPayload>)> {
        let e = &self.engine;
        if let Request::TunHandoff {} = req {
            let (ep, mtu) = e.open_tun().await?;
            return Ok(match ep {
                #[cfg(unix)]
                TunEndpoint::Fd { fd, framing, name } => (
                    ResponseBody::TunHandoff(TunHandoffInfo {
                        name,
                        mtu,
                        framing,
                        transport: TunTransport::ScmRights,
                    }),
                    Some(fd),
                ),
                TunEndpoint::Port { port, name } => {
                    let token = self.sessions.register(port)?;
                    (
                        ResponseBody::TunHandoff(TunHandoffInfo {
                            name,
                            mtu,
                            framing: TunFraming::Raw,
                            transport: TunTransport::DataPipe {
                                pipe: self.cfg.data_pipe_name.clone(),
                                token,
                            },
                        }),
                        None,
                    )
                }
            });
        }
        Ok((self.dispatch_plain(req).await?, None))
    }

    async fn dispatch_plain(&self, req: &Request) -> Result<ResponseBody> {
        let e = &self.engine;
        Ok(match req {
            Request::Hello { .. } => ResponseBody::Hello {
                version: PROTO_VERSION,
                backend: e.backend_name().into(),
                dry_run: e.is_dry_run(),
            },
            Request::Prepare { plan } => ResponseBody::Done(e.prepare(plan).await?),
            Request::ArmProtection { plan } => ResponseBody::Done(e.arm_protection(plan).await?),
            Request::UpdateRelayAllowlist { relays } => {
                ResponseBody::Done(e.update_relay_allowlist(relays).await?)
            }
            Request::Block {} => ResponseBody::Done(e.block().await?),
            Request::Unblock {} => ResponseBody::Done(e.unblock().await?),
            Request::Teardown {} => ResponseBody::Done(e.teardown().await?),
            Request::Disarm {
                allow_tunnel_up, ..
            } => ResponseBody::Done(e.disarm(*allow_tunnel_up).await?),
            Request::Restore { .. } => ResponseBody::Restored(e.restore().await?),
            Request::IssueOffToken {} => ResponseBody::OffToken {
                token: self.mint_off_token()?,
                ttl_secs: self.cfg.off_token_ttl.as_secs(),
            },
            Request::Verify {} => ResponseBody::Report(e.verify().await?),
            Request::Status {} => ResponseBody::Status(e.status().await?),
            Request::Heartbeat {} => ResponseBody::Pong,
            Request::Reconcile {} => ResponseBody::Reconciled(e.reconcile().await?),
            Request::TunHandoff {} => {
                return Err(NetdError::Protocol(
                    "tun_handoff routed to the wrong handler".into(),
                ))
            }
        })
    }

    /// Serve one connection until EOF/limit/violation. The caller supplies the OS-verified identity.
    /// Connections without descriptor passing (duplex streams, Windows pipes) cannot serve `tun_handoff` over
    /// `SCM_RIGHTS`; see [`NetdServer::handle_connection_with`].
    pub async fn handle_connection<S>(self: &Arc<Self>, io: S, peer: PeerIdentity)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        self.handle_connection_with(io, peer, None).await
    }

    /// Like [`NetdServer::handle_connection`] with an optional descriptor sender bound to the same connection
    /// (the unix transport supplies one; it duplicates the socket descriptor).
    pub async fn handle_connection_with<S>(
        self: &Arc<Self>,
        io: S,
        peer: PeerIdentity,
        side: Option<Arc<dyn FdSender>>,
    ) where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let who = peer.describe();
        let (rd, mut wr) = tokio::io::split(io);
        if let Err(e) = self.cfg.peer_policy.check(&peer) {
            self.cfg
                .audit
                .record(&AuditEvent::new(&who, "connect", "denied", String::new()));
            let _ = self.write(&mut wr, &Self::err_frame(0, &e)).await;
            return;
        }
        // Reserve a slot. Beyond `max_connections` only an emergency-only connection is admitted
        // (`emergency_reserve` extra): restore/block must never be locked out by a full house.
        let before = self.conns.fetch_add(1, Ordering::SeqCst);
        let emergency_only = before >= self.cfg.max_connections;
        if before >= self.cfg.max_connections + self.cfg.emergency_reserve {
            self.conns.fetch_sub(1, Ordering::SeqCst);
            let _ = self
                .write(&mut wr, &Self::err_frame(0, &NetdError::RateLimited))
                .await;
            return;
        }
        struct Slot<'a>(&'a AtomicUsize);
        impl Drop for Slot<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let _slot = Slot(&self.conns);
        self.touch();

        let mut rd = BufReader::new(rd);
        let mut buf = Vec::new();
        let mut limiter = RateLimiter::new(self.cfg.rate_burst, self.cfg.rate_per_sec);
        let mut helloed = false;
        let mut bad = 0u32;
        loop {
            let fr = match tokio::time::timeout(
                self.cfg.conn_idle_timeout,
                read_frame(
                    &mut rd,
                    self.cfg.max_frame_bytes,
                    self.cfg.partial_frame_timeout,
                    &mut buf,
                ),
            )
            .await
            {
                Err(_) | Ok(Err(_)) => break,
                Ok(Ok(f)) => f,
            };
            match fr {
                FrameRead::Eof | FrameRead::Stalled => break,
                FrameRead::TooLarge => {
                    self.cfg.audit.record(&AuditEvent::new(
                        &who,
                        "frame",
                        "protocol",
                        "oversize".into(),
                    ));
                    let _ = self
                        .write(
                            &mut wr,
                            &Self::err_frame(0, &NetdError::Protocol("frame too large".into())),
                        )
                        .await;
                    break;
                }
                FrameRead::Frame => {}
            }
            self.touch();
            let frame = match decode_request(&buf) {
                Ok(f) => f,
                Err(e) => {
                    bad += 1;
                    self.cfg.audit.record(&AuditEvent::new(
                        &who,
                        "frame",
                        "protocol",
                        "undecodable".into(),
                    ));
                    if !self.write(&mut wr, &Self::err_frame(0, &e)).await
                        || bad >= self.cfg.max_bad_frames
                    {
                        break;
                    }
                    continue;
                }
            };
            let id = frame.id;
            let op = frame.request.op_name();
            let emergency = frame.request.is_emergency();
            let mut pending_fd: Option<FdPayload> = None;
            let result: Result<ResponseBody> = async {
                // Emergency ops (restore, block) are never throttled: the per-connection bucket is drained
                // best-effort but not enforced, and the global mutating bucket is skipped.
                if !limiter.try_take() && !emergency {
                    return Err(NetdError::RateLimited);
                }
                if emergency_only
                    && !emergency
                    && !matches!(
                        frame.request,
                        Request::Hello { .. }
                            | Request::Status {}
                            | Request::Heartbeat {}
                            | Request::IssueOffToken {}
                    )
                {
                    return Err(NetdError::RateLimited);
                }
                match &frame.request {
                    Request::Hello { version } => {
                        if *version != PROTO_VERSION {
                            return Err(NetdError::Version(format!(
                                "client speaks {version}, helper speaks {PROTO_VERSION}"
                            )));
                        }
                        helloed = true;
                    }
                    _ if !helloed => {
                        return Err(NetdError::Protocol("hello required first".into()));
                    }
                    _ => {}
                }
                frame.request.validate()?;
                self.gate_request(&frame.request, &peer)?;
                if frame.request.is_mutating()
                    && !emergency
                    && !self.mutating.lock().unwrap().try_take()
                {
                    return Err(NetdError::RateLimited);
                }
                // The operation runs in its own task: if it outlives `op_timeout` (or the connection drops)
                // it is NOT cancelled half-way; the controller just stops waiting.
                let me = self.clone();
                let req = frame.request.clone();
                let task = tokio::spawn(async move { me.dispatch(&req).await });
                match tokio::time::timeout(self.cfg.op_timeout, task).await {
                    Err(_) => Err(NetdError::Timeout(format!(
                        "{op} did not finish within {}s (it keeps running; use status/restore)",
                        self.cfg.op_timeout.as_secs()
                    ))),
                    Ok(Err(j)) => Err(NetdError::backend(
                        op,
                        format!("operation task failed: {j}"),
                    )),
                    Ok(Ok(Err(e))) => Err(e),
                    Ok(Ok(Ok((body, fd)))) => {
                        pending_fd = fd;
                        Ok(body)
                    }
                }
            }
            .await;
            let (outcome, resp) = match result {
                Ok(b) => ("ok".to_string(), Outcome::Ok { result: b }),
                Err(e) => (
                    format!("{:?}", e.code()).to_lowercase(),
                    Outcome::Error { error: e.to_wire() },
                ),
            };
            if frame.request.is_mutating()
                || outcome != "ok"
                || matches!(frame.request, Request::IssueOffToken {})
            {
                self.cfg.audit.record(&AuditEvent::new(
                    &who,
                    op,
                    &outcome,
                    summarize(&frame.request),
                ));
            }
            if let Some(fd) = pending_fd.take() {
                // tun_handoff over SCM_RIGHTS: the descriptor travels with the response line.
                let frame = ResponseFrame { id, outcome: resp };
                let Some(sender) = side.as_ref() else {
                    #[allow(clippy::drop_non_drop)] // `FdPayload` is an empty enum off unix
                    drop(fd);
                    let e = NetdError::Unsupported(
                        "this connection cannot carry file descriptors".into(),
                    );
                    if !self.write(&mut wr, &Self::err_frame(id, &e)).await {
                        break;
                    }
                    continue;
                };
                let Ok(line) = encode_line(&frame) else { break };
                match tokio::time::timeout(
                    self.cfg.write_timeout,
                    sender.send_line_with_fd(&line, fd),
                )
                .await
                {
                    Ok(Ok(())) => continue,
                    _ => break,
                }
            }
            if !self
                .write(&mut wr, &ResponseFrame { id, outcome: resp })
                .await
            {
                break;
            }
        }
    }
}
