//! The controller process of privilege separation: the **gateway** (`cirquora-gateway`).
//!
//! # Why a gateway (design decision, `docs/design-notes.md`, "Amendment: engine privilege separation")
//!
//! The helper (`cirquora-netd`) accepts mutating requests from its configured peers only, and the install-time
//! invariant is `allowed_uids ∩ engine_uids = ∅`: **the engine account must not be a helper peer**, otherwise a
//! compromised engine (threat T10) could simply call `disarm`/`restore` and switch the kill switch off for everybody.
//! Two designs were evaluated:
//!
//! 1. *Single daemon as the engine account.* Needs the engine to be a helper peer, contradicting the invariant,
//!    and leaves T10 open (one process holds both the exemption and the power to remove the rules). Rejected.
//! 2. *Controller / engine split.* A tiny controller account owns the helper connection; the engine account runs
//!    Tor, lanes, the TCP/IP stack and DNS and reaches the helper only **through the controller**. The engine
//!    daemon still runs the unmodified `SystemController` (state machine, supervisor, relay loop): its
//!    `NetBackend` is a `NetdClient` pointed at the gateway socket, which speaks the same wire protocol. Chosen.
//!
//! # What the gateway lets the engine do (`PolicyBackend`)
//!
//! * **Always** (safe direction or read-only): `status`, `verify`, `block`, `unblock`, `update_relay_allowlist`,
//!   `teardown`, `emergency_block`, `tun_handoff` (the descriptor goes to the engine; the helper keeps nothing
//!   else), `arm_protection` and `prepare` **for plans whose identity is the engine's** (never any other uid, never
//!   a controller or user uid, never an empty identity).
//! * **Only under a user grant**: `disarm` and `restore` (the two operations that remove the kill switch). The grant
//!   is created by an interactive user on the **control socket** (peer credentials checked against `user_uids`) and
//!   expires after `ttl`. The engine cannot create one: it is not in `user_uids`, and the control socket is a
//!   different socket, in a directory the engine account cannot enter.
//!
//! Residual (documented, T10): a compromised engine can still leak its OWN traffic (it is exempt by definition),
//! can arm weaker-but-valid plans (the helper validates ranges), and can use a grant while one is open (a few
//! seconds around a user's own "disconnect"). It cannot turn the kill switch off for other processes at any other
//! time and cannot talk to the helper directly.

use async_trait::async_trait;
use cirquora_netd::backend::OpOutcome;
use cirquora_netd::config::IdentityPin;
use cirquora_netd::peer::PeerPolicy;
use cirquora_netd::proto::*;
use cirquora_netd::{
    Engine, NetBackend, NetdError, NetdServer, OpCtx, ServerConfig, SharedBackend, TunEndpoint,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::service::ServiceConfig;

type NResult<T> = std::result::Result<T, NetdError>;

// -------------------------------------------------------------------------------------------- grants

/// What a user has authorised the gateway to do on the engine's behalf.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    /// Remove the kill switch (`disarm`): disconnect, or protection off after the user's confirmation.
    ProtectionOff,
    /// The emergency `restore` (also covers `disarm`).
    Restore,
}

/// Time-limited authorisations. Not persisted: a restart of the gateway forgets them (fail closed).
pub struct Grants {
    ttl: Duration,
    live: Mutex<HashMap<GrantKind, Instant>>,
    /// Optional one-time protection-off token (minted by root through `cirquora-netd confirm`, i.e. a
    /// polkit/sudo-authenticated step) that the user hands over with the grant; the gateway attaches it to the next
    /// `disarm`/`restore` it forwards. Only needed when the helper runs with `require_off_confirmation`.
    token: Mutex<Option<String>>,
}

impl Grants {
    pub fn new(ttl: Duration) -> Arc<Self> {
        Arc::new(Self {
            ttl,
            live: Mutex::new(HashMap::new()),
            token: Mutex::new(None),
        })
    }
    pub fn ttl(&self) -> Duration {
        self.ttl
    }
    pub fn grant(&self, k: GrantKind) {
        self.grant_at(k, Instant::now());
    }
    pub fn grant_at(&self, k: GrantKind, now: Instant) {
        self.live.lock().unwrap().insert(k, now + self.ttl);
    }
    pub fn revoke_all(&self) {
        self.live.lock().unwrap().clear();
        *self.token.lock().unwrap() = None;
    }
    pub fn set_token(&self, t: Option<String>) {
        *self.token.lock().unwrap() = t;
    }
    /// The one-time token that came with the grant (single use).
    pub fn take_token(&self) -> Option<String> {
        self.token.lock().unwrap().take()
    }
    /// Is `k` (or a grant that implies it) in force at `now`?
    pub fn allows_at(&self, k: GrantKind, now: Instant) -> bool {
        let mut g = self.live.lock().unwrap();
        g.retain(|_, until| *until > now);
        match k {
            GrantKind::ProtectionOff => {
                g.contains_key(&GrantKind::ProtectionOff) || g.contains_key(&GrantKind::Restore)
            }
            GrantKind::Restore => g.contains_key(&GrantKind::Restore),
        }
    }
    pub fn allows(&self, k: GrantKind) -> bool {
        self.allows_at(k, Instant::now())
    }
    pub fn active(&self) -> Vec<GrantKind> {
        let now = Instant::now();
        let mut g = self.live.lock().unwrap();
        g.retain(|_, until| *until > now);
        g.keys().copied().collect()
    }
}

// ------------------------------------------------------------------------------------------ identities

/// Who the engine may name in a plan.
#[derive(Clone, Debug, Default)]
pub struct EnginePolicy {
    pub uids: Vec<u32>,
    pub app_paths: Vec<String>,
    /// Controller and user uids: never acceptable as an exempt identity.
    pub forbidden_uids: Vec<u32>,
}

impl EnginePolicy {
    pub fn from_service(svc: &ServiceConfig) -> Self {
        Self {
            uids: svc.engine_uids.clone(),
            app_paths: svc.engine_app_paths.clone(),
            forbidden_uids: svc
                .controller_uids
                .iter()
                .chain(svc.user_uids.iter())
                .copied()
                .chain(std::iter::once(0))
                .collect(),
        }
    }

    pub fn check(&self, id: &ProcessIdentity) -> NResult<()> {
        let bad = |m: String| Err(NetdError::Invalid(m));
        if id.uid.is_none() && id.app_path.is_none() {
            return bad("the plan names no engine identity".into());
        }
        if let Some(u) = id.uid {
            if self.forbidden_uids.contains(&u) || !self.uids.contains(&u) {
                return bad(format!("identity.uid {u} is not the engine account"));
            }
        }
        if id.gid.is_some() {
            return bad("identity.gid is not used by the engine account".into());
        }
        if let Some(p) = &id.app_path {
            if !self.app_paths.iter().any(|a| a.eq_ignore_ascii_case(p)) {
                return bad(format!(
                    "identity.app_path {p} is not the engine executable"
                ));
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------ the policy

/// Where the gateway hands the user's one-time protection-off token to the helper client (`NetdClient`).
pub trait OffTokenSink: Send + Sync {
    fn set_off_token(&self, token: Option<String>);
}

impl OffTokenSink for cirquora_netd::NetdClient {
    fn set_off_token(&self, token: Option<String>) {
        cirquora_netd::NetdClient::set_off_token(self, token)
    }
}

/// A `NetBackend` that forwards to the real helper client under the gateway's policy (see the module docs).
pub struct PolicyBackend {
    inner: SharedBackend,
    grants: Arc<Grants>,
    engine: EnginePolicy,
    sink: Option<Arc<dyn OffTokenSink>>,
}

impl PolicyBackend {
    pub fn new(inner: SharedBackend, grants: Arc<Grants>, engine: EnginePolicy) -> Self {
        Self {
            inner,
            grants,
            engine,
            sink: None,
        }
    }

    /// Forward the user's one-time token (if the grant carried one) to the helper with the next `disarm`/`restore`.
    pub fn with_token_sink(mut self, sink: Arc<dyn OffTokenSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    fn pass_token(&self) {
        if let (Some(s), Some(t)) = (&self.sink, self.grants.take_token()) {
            s.set_off_token(Some(t));
        }
    }

    fn need(&self, k: GrantKind, what: &str) -> NResult<()> {
        if self.grants.allows(k) {
            Ok(())
        } else {
            Err(NetdError::Unauthorized(format!(
                "{what} switches the kill switch off: only the user can do that (confirm it in the app, or run \
                 `cirquora system restore`); the engine process may not"
            )))
        }
    }
}

#[async_trait]
impl NetBackend for PolicyBackend {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    async fn capabilities(&self, ctx: &OpCtx) -> NResult<Capabilities> {
        self.inner.capabilities(ctx).await
    }
    async fn arm_protection(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.engine.check(&plan.identity)?;
        self.inner.arm_protection(plan, ctx).await
    }
    async fn update_relay_allowlist(
        &self,
        relays: &[RelayAddr],
        ctx: &OpCtx,
    ) -> NResult<OpOutcome> {
        self.inner.update_relay_allowlist(relays, ctx).await
    }
    async fn block(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.inner.block(ctx).await
    }
    async fn unblock(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.inner.unblock(ctx).await
    }
    async fn prepare(&self, plan: &NetPlan, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.engine.check(&plan.identity)?;
        self.inner.prepare(plan, ctx).await
    }
    async fn teardown(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.inner.teardown(ctx).await
    }
    async fn disarm(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.need(GrantKind::ProtectionOff, "disarm")?;
        self.pass_token();
        self.inner.disarm(ctx).await
    }
    async fn restore(&self, ctx: &OpCtx) -> NResult<RestoreReport> {
        self.need(GrantKind::Restore, "restore")?;
        self.pass_token();
        self.inner.restore(ctx).await
    }
    async fn verify(&self, ctx: &OpCtx) -> NResult<ProtectionReport> {
        self.inner.verify(ctx).await
    }
    async fn status(&self, ctx: &OpCtx) -> NResult<NetStatus> {
        self.inner.status(ctx).await
    }
    async fn emergency_block(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        self.inner.emergency_block(ctx).await
    }
    async fn open_tun(&self, ctx: &OpCtx) -> NResult<TunEndpoint> {
        self.inner.open_tun(ctx).await
    }
}

/// The real helper as seen by the gateway: the `NetdClient` plus the descriptor hand-over (unix), which the
/// `NetBackend` impl of the client does not carry.
#[cfg(unix)]
pub struct HelperBackend(pub Arc<cirquora_netd::NetdClient>);

#[cfg(unix)]
#[async_trait]
impl NetBackend for HelperBackend {
    fn name(&self) -> &'static str {
        // The helper's real backend name is only needed for per-OS validation, which the helper itself does.
        "netd-client"
    }
    async fn capabilities(&self, ctx: &OpCtx) -> NResult<Capabilities> {
        NetBackend::capabilities(&*self.0, ctx).await
    }
    async fn arm_protection(&self, p: &ProtectionPlan, ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::arm_protection(&*self.0, p, ctx).await
    }
    async fn update_relay_allowlist(&self, r: &[RelayAddr], ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::update_relay_allowlist(&*self.0, r, ctx).await
    }
    async fn block(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::block(&*self.0, ctx).await
    }
    async fn unblock(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::unblock(&*self.0, ctx).await
    }
    async fn prepare(&self, p: &NetPlan, ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::prepare(&*self.0, p, ctx).await
    }
    async fn teardown(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::teardown(&*self.0, ctx).await
    }
    async fn disarm(&self, ctx: &OpCtx) -> NResult<OpOutcome> {
        NetBackend::disarm(&*self.0, ctx).await
    }
    async fn restore(&self, ctx: &OpCtx) -> NResult<RestoreReport> {
        NetBackend::restore(&*self.0, ctx).await
    }
    async fn verify(&self, ctx: &OpCtx) -> NResult<ProtectionReport> {
        NetBackend::verify(&*self.0, ctx).await
    }
    async fn status(&self, ctx: &OpCtx) -> NResult<NetStatus> {
        NetBackend::status(&*self.0, ctx).await
    }
    async fn open_tun(&self, _ctx: &OpCtx) -> NResult<TunEndpoint> {
        let h = self.0.tun_handoff().await?;
        let name = h.name().to_string();
        let (fd, framing) = h.into_fd()?;
        Ok(TunEndpoint::Fd { fd, framing, name })
    }
}

/// The server the engine talks to: the helper's own server type over `PolicyBackend`, peers = the engine uids
/// only. `pin` is the helper's pin (a second check in the gateway's own `Engine`).
pub fn build_gateway_server(
    inner: SharedBackend,
    svc: &ServiceConfig,
    pin: IdentityPin,
    grants: Arc<Grants>,
) -> Arc<NetdServer> {
    build_gateway_server_with(inner, svc, pin, grants, None)
}

/// [`build_gateway_server`] with the sink that carries the user's one-time off-token to the helper client.
pub fn build_gateway_server_with(
    inner: SharedBackend,
    svc: &ServiceConfig,
    pin: IdentityPin,
    grants: Arc<Grants>,
    sink: Option<Arc<dyn OffTokenSink>>,
) -> Arc<NetdServer> {
    let mut pb = PolicyBackend::new(inner, grants, EnginePolicy::from_service(svc));
    if let Some(s) = sink {
        pb = pb.with_token_sink(s);
    }
    let backend: SharedBackend = Arc::new(pb);
    let engine = Arc::new(Engine::new(backend).with_identity_pin(pin));
    let policy = PeerPolicy {
        allowed_uids: svc.engine_uids.clone(),
        allowed_sids: svc.engine_sids.clone(),
        // root is not a client of the gateway: the installer and the emergency tool talk to the helper itself.
        allow_root: false,
    };
    NetdServer::new(engine, ServerConfig::new(policy))
}

// ------------------------------------------------------------------------------------------ control socket

/// One line of the control socket (users -> gateway).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlRequest {
    Grant {
        kind: GrantKind,
        /// Optional one-time protection-off token minted by root (`cirquora-netd confirm`), see [`Grants`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    Revoke,
    Status,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlReply {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub active: Vec<GrantKind>,
    #[serde(default)]
    pub ttl_secs: u64,
}

pub const MAX_CONTROL_LINE: usize = 512;

/// Who may use the control socket: a listed interactive user. Root is admitted too (an administrator can already
/// remove the rules). The engine and the controller are not.
pub fn control_peer_allowed(uid: u32, users: &[u32]) -> bool {
    uid == 0 || users.contains(&uid)
}

/// Pure handling of one request line (the socket layer adds the peer check).
pub fn handle_control_line(line: &[u8], grants: &Grants) -> ControlReply {
    let fail = |e: String| ControlReply {
        ok: false,
        error: Some(e),
        active: vec![],
        ttl_secs: 0,
    };
    if line.len() > MAX_CONTROL_LINE {
        return fail("request too large".into());
    }
    match serde_json::from_slice::<ControlRequest>(line) {
        Err(e) => fail(format!("bad request: {e}")),
        Ok(ControlRequest::Grant { kind, token }) => {
            if let Some(tok) = &token {
                let ok = !tok.is_empty()
                    && tok.len() <= 128
                    && tok
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
                if !ok {
                    return fail("malformed off-token".into());
                }
            }
            grants.set_token(token);
            grants.grant(kind);
            ControlReply {
                ok: true,
                error: None,
                active: grants.active(),
                ttl_secs: grants.ttl().as_secs(),
            }
        }
        Ok(ControlRequest::Revoke) => {
            grants.revoke_all();
            ControlReply {
                ok: true,
                error: None,
                active: vec![],
                ttl_secs: grants.ttl().as_secs(),
            }
        }
        Ok(ControlRequest::Status) => ControlReply {
            ok: true,
            error: None,
            active: grants.active(),
            ttl_secs: grants.ttl().as_secs(),
        },
    }
}

/// Serve one control connection whose peer uid the OS already told us. One request, one reply, close.
pub async fn serve_control_conn<S>(mut io: S, peer_uid: u32, users: &[u32], grants: &Grants)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let reply = if !control_peer_allowed(peer_uid, users) {
        ControlReply {
            ok: false,
            error: Some(format!("uid {peer_uid} may not use the control socket")),
            active: vec![],
            ttl_secs: 0,
        }
    } else {
        let mut rd = BufReader::new(tokio::io::AsyncReadExt::take(
            &mut io,
            (MAX_CONTROL_LINE as u64) + 1,
        ));
        let mut line = Vec::new();
        match tokio::time::timeout(Duration::from_secs(5), rd.read_until(b'\n', &mut line)).await {
            Ok(Ok(n)) if n > 0 && line.last() == Some(&b'\n') => {
                line.pop();
                handle_control_line(&line, grants)
            }
            _ => ControlReply {
                ok: false,
                error: Some("no complete request line".into()),
                active: vec![],
                ttl_secs: 0,
            },
        }
    };
    if let Ok(mut b) = serde_json::to_vec(&reply) {
        b.push(b'\n');
        let _ = io.write_all(&b).await;
        let _ = io.flush().await;
    }
}

#[cfg(unix)]
pub mod unix {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;
    use tokio::net::{UnixListener, UnixStream};
    use tokio_util::sync::CancellationToken;

    /// Bind a socket in a directory that belongs to us (`own_uid`), is not a symlink and is not writable by
    /// group/other; mode `mode` (0660: the dedicated group).
    pub fn bind_in_owned_dir(
        path: &Path,
        own_uid: u32,
        mode: u32,
    ) -> std::io::Result<UnixListener> {
        use std::io::{Error, ErrorKind};
        let dir = path
            .parent()
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "socket path has no directory"))?;
        let m = std::fs::symlink_metadata(dir)?;
        if m.file_type().is_symlink() || !m.is_dir() {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "socket directory is not a real directory",
            ));
        }
        if m.uid() != own_uid || m.mode() & 0o022 != 0 {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                format!("socket directory {} must be owned by uid {own_uid} and not group/other-writable", dir.display()),
            ));
        }
        match std::fs::symlink_metadata(path) {
            Ok(m) => {
                use std::os::unix::fs::FileTypeExt;
                if !m.file_type().is_socket() || m.uid() != own_uid {
                    return Err(Error::new(
                        ErrorKind::AlreadyExists,
                        "path exists and is not our socket",
                    ));
                }
                if std::os::unix::net::UnixStream::connect(path).is_ok() {
                    return Err(Error::new(
                        ErrorKind::AddrInUse,
                        "another instance is listening",
                    ));
                }
                std::fs::remove_file(path)?;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let l = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
        Ok(l)
    }

    /// Accept loop of the control socket (one task per connection).
    pub async fn serve_control(
        listener: UnixListener,
        users: Vec<u32>,
        grants: Arc<Grants>,
        cancel: CancellationToken,
    ) {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                r = listener.accept() => {
                    let Ok((s, _)) = r else { continue };
                    let Ok(cred) = s.peer_cred() else { continue };
                    let (users, grants) = (users.clone(), grants.clone());
                    tokio::spawn(async move {
                        serve_control_conn(s, cred.uid(), &users, &grants).await;
                    });
                }
            }
        }
    }

    /// Accept loop of the gateway socket (the engine's netd-protocol connections, with descriptor passing).
    pub async fn serve_gateway(
        server: Arc<NetdServer>,
        listener: UnixListener,
        cancel: CancellationToken,
    ) {
        cirquora_netd::transport::unix::serve(server, listener, cancel).await
    }

    /// Client side (the desktop app, the CLI): ask the gateway for a grant. The gateway must be one of
    /// `controller_uids` (a socket planted by anyone else is refused) and its directory must be theirs.
    pub async fn request_grant(
        path: &Path,
        controller_uids: &[u32],
        kind: GrantKind,
        token: Option<String>,
    ) -> std::io::Result<ControlReply> {
        use std::io::{Error, ErrorKind};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        if controller_uids.is_empty() {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "no controller account configured",
            ));
        }
        if let Some(dir) = path.parent() {
            let m = std::fs::symlink_metadata(dir)?;
            if m.file_type().is_symlink()
                || !controller_uids.contains(&m.uid())
                || m.mode() & 0o022 != 0
            {
                return Err(Error::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "{} is not a directory of the Cirquora gateway account",
                        dir.display()
                    ),
                ));
            }
        }
        let run = async {
            let mut s = UnixStream::connect(path).await?;
            let cred = s.peer_cred()?;
            if !controller_uids.contains(&cred.uid()) {
                return Err(Error::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "refusing to talk to a gateway running as uid {}",
                        cred.uid()
                    ),
                ));
            }
            let mut req =
                serde_json::to_vec(&ControlRequest::Grant { kind, token }).map_err(Error::other)?;
            req.push(b'\n');
            s.write_all(&req).await?;
            let mut buf = Vec::new();
            (&mut s).take(4096).read_to_end(&mut buf).await?;
            serde_json::from_slice::<ControlReply>(&buf).map_err(Error::other)
        };
        tokio::time::timeout(Duration::from_secs(5), run)
            .await
            .map_err(|_| Error::new(ErrorKind::TimedOut, "the gateway did not answer"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_netd::{ErrorCode, MockBackend, NetdClient};

    fn svc() -> ServiceConfig {
        ServiceConfig {
            engine_uids: vec![301],
            controller_uids: vec![302],
            user_uids: vec![1000],
            ..Default::default()
        }
    }
    fn pin() -> IdentityPin {
        IdentityPin {
            uids: vec![301],
            ..Default::default()
        }
    }
    fn plan(uid: u32) -> NetPlan {
        let mut p = NetPlan {
            tun_name: "cirquora0".into(),
            tun_addr_v4: "198.18.0.1/24".parse().unwrap(),
            tun_addr_v6: None,
            mtu: 1400,
            default_route_via_tun: true,
            dns_redirect: true,
            dns_server: Some("198.18.0.2".parse().unwrap()),
            ipv6: cirquora_core::Ipv6Policy::Block,
            lan_exempt: true,
            lan_ranges: cirquora_netd::default_lan_ranges(),
            relay_allowlist: vec![],
            identity: ProcessIdentity::default(),
            ip_protection: true,
        };
        p.identity.uid = Some(uid);
        p
    }

    /// Engine-side client talking to the gateway over an in-memory pipe; the "real helper" is the mock backend.
    struct Rig {
        mock: Arc<MockBackend>,
        grants: Arc<Grants>,
        client: NetdClient,
    }

    fn rig() -> Rig {
        let mock = MockBackend::shared();
        let grants = Grants::new(Duration::from_secs(30));
        let server = build_gateway_server(mock.clone(), &svc(), pin(), grants.clone());
        let connector: cirquora_netd::client::Connector = Arc::new(move || {
            let server = server.clone();
            Box::pin(async move {
                let (a, b) = tokio::io::duplex(64 * 1024);
                // The peer the OS would report: the ENGINE account.
                tokio::spawn(async move {
                    server
                        .handle_connection(
                            b,
                            cirquora_netd::peer::PeerIdentity::Unix {
                                uid: 301,
                                gid: 301,
                                pid: Some(1),
                            },
                        )
                        .await;
                });
                Ok(Box::new(a) as cirquora_netd::transport::BoxIo)
            })
        });
        let client = NetdClient::with_connector(connector, Default::default());
        Rig {
            mock,
            grants,
            client,
        }
    }

    #[tokio::test]
    async fn engine_connects_arms_and_blocks_but_cannot_disarm_without_a_grant() {
        let r = rig();
        let p = plan(301);
        r.client
            .arm_protection(&p.protection_plan(false))
            .await
            .unwrap();
        r.client.prepare(&p).await.unwrap();
        r.client.unblock().await.unwrap();
        r.client.block().await.unwrap();
        r.client.teardown().await.unwrap();
        // The unsafe direction: refused, and the kill switch is still there (measured on the mock).
        let e = r.client.disarm(false).await.unwrap_err();
        assert_eq!(e.code(), ErrorCode::Unauthorized, "{e}");
        assert!(e.to_string().contains("only the user"), "{e}");
        let e = r.client.restore().await.unwrap_err();
        assert_eq!(e.code(), ErrorCode::Unauthorized, "{e}");
        assert_ne!(
            r.client.status().await.unwrap().posture,
            Posture::Disarmed,
            "still armed"
        );
        assert!(!r.mock.direct_permitted());
        // A user grant for ProtectionOff opens disarm but not restore.
        r.grants.grant(GrantKind::ProtectionOff);
        assert_eq!(
            r.client.restore().await.unwrap_err().code(),
            ErrorCode::Unauthorized
        );
        r.client.disarm(false).await.unwrap();
        assert_eq!(r.client.status().await.unwrap().posture, Posture::Disarmed);
    }

    #[tokio::test]
    async fn restore_grant_covers_restore_and_disarm_and_expires() {
        let g = Grants::new(Duration::from_secs(10));
        let t0 = Instant::now();
        g.grant_at(GrantKind::Restore, t0);
        assert!(g.allows_at(GrantKind::Restore, t0 + Duration::from_secs(9)));
        assert!(g.allows_at(GrantKind::ProtectionOff, t0 + Duration::from_secs(9)));
        assert!(
            !g.allows_at(GrantKind::Restore, t0 + Duration::from_secs(11)),
            "expired"
        );
        g.grant_at(GrantKind::ProtectionOff, t0);
        assert!(
            !g.allows_at(GrantKind::Restore, t0),
            "disarm grant does not cover restore"
        );
        g.revoke_all();
        assert!(!g.allows_at(GrantKind::ProtectionOff, t0));
    }

    #[tokio::test]
    async fn plans_naming_anyone_but_the_engine_are_refused_before_the_helper() {
        let r = rig();
        for uid in [1000u32, 302, 0, 4711] {
            let p = plan(uid);
            let e = r
                .client
                .arm_protection(&p.protection_plan(false))
                .await
                .unwrap_err();
            assert!(matches!(e.code(), ErrorCode::Invalid), "uid {uid}: {e}");
            assert!(r.client.prepare(&p).await.is_err(), "uid {uid}");
        }
        // an empty identity
        let mut p = plan(301);
        p.identity = ProcessIdentity::default();
        assert!(r
            .client
            .arm_protection(&p.protection_plan(false))
            .await
            .is_err());
        // nothing reached the helper
        assert!(r.mock.ok_ops().is_empty(), "{:?}", r.mock.ok_ops());
    }

    #[tokio::test]
    async fn a_peer_that_is_not_the_engine_cannot_use_the_gateway() {
        let mock = MockBackend::shared();
        let server = build_gateway_server(
            mock.clone(),
            &svc(),
            pin(),
            Grants::new(Duration::from_secs(30)),
        );
        for uid in [1000u32, 302, 0, 5] {
            let (a, b) = tokio::io::duplex(8192);
            let s = server.clone();
            let h = tokio::spawn(async move {
                s.handle_connection(
                    b,
                    cirquora_netd::peer::PeerIdentity::Unix {
                        uid,
                        gid: 1,
                        pid: None,
                    },
                )
                .await;
            });
            let c = NetdClient::with_connector(
                Arc::new({
                    let a = std::sync::Mutex::new(Some(a));
                    move || {
                        let io = a.lock().unwrap().take();
                        Box::pin(async move {
                            io.map(|x| Box::new(x) as cirquora_netd::transport::BoxIo)
                                .ok_or_else(|| std::io::Error::other("used"))
                        })
                    }
                }),
                cirquora_netd::ClientConfig {
                    retries: 0,
                    ..Default::default()
                },
            );
            assert!(c.status().await.is_err(), "uid {uid} must be refused");
            h.await.unwrap();
        }
        assert!(mock.ok_ops().is_empty());
    }

    #[test]
    fn control_socket_admits_listed_users_and_root_only() {
        assert!(control_peer_allowed(1000, &[1000]));
        assert!(control_peer_allowed(0, &[1000]));
        assert!(
            !control_peer_allowed(301, &[1000]),
            "the engine cannot grant itself"
        );
        assert!(!control_peer_allowed(302, &[1000]));
        assert!(!control_peer_allowed(1001, &[1000]));
    }

    #[tokio::test]
    async fn control_requests_are_parsed_strictly() {
        let g = Grants::new(Duration::from_secs(30));
        let ok = handle_control_line(br#"{"op":"grant","kind":"protection_off"}"#, &g);
        assert!(ok.ok && ok.active == vec![GrantKind::ProtectionOff]);
        assert!(g.allows(GrantKind::ProtectionOff));
        for bad in [
            &b"{\"op\":\"grant\",\"kind\":\"root\"}"[..],
            b"{\"op\":\"x\"}",
            b"not json",
            b"{\"op\":\"grant\",\"kind\":\"restore\",\"extra\":1}",
        ] {
            assert!(
                !handle_control_line(bad, &g).ok,
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        assert!(!handle_control_line(&vec![b'a'; 600], &g).ok);
        assert!(handle_control_line(br#"{"op":"revoke"}"#, &g).ok);
        assert!(!g.allows(GrantKind::ProtectionOff));

        // over a stream, with the OS-reported peer uid
        let (mut a, b) = tokio::io::duplex(4096);
        let g2 = g.clone();
        let t = tokio::spawn(async move { serve_control_conn(b, 1000, &[1000], &g2).await });
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        a.write_all(b"{\"op\":\"grant\",\"kind\":\"restore\"}\n")
            .await
            .unwrap();
        let mut out = String::new();
        a.read_to_string(&mut out).await.unwrap();
        t.await.unwrap();
        assert!(out.contains("\"ok\":true"), "{out}");
        assert!(g.allows(GrantKind::Restore));
        // the engine uid over the same code path: refused, nothing granted
        g.revoke_all();
        let (mut a, b) = tokio::io::duplex(4096);
        let g3 = g.clone();
        let t = tokio::spawn(async move { serve_control_conn(b, 301, &[1000], &g3).await });
        a.write_all(b"{\"op\":\"grant\",\"kind\":\"restore\"}\n")
            .await
            .unwrap();
        let mut out = String::new();
        a.read_to_string(&mut out).await.unwrap();
        t.await.unwrap();
        assert!(out.contains("\"ok\":false"), "{out}");
        assert!(!g.allows(GrantKind::Restore));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn control_socket_end_to_end_with_a_real_unix_socket() {
        use std::os::unix::fs::PermissionsExt;
        let me = rustix::process::geteuid().as_raw();
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o750)).unwrap();
        let path = d.path().join("control.sock");
        let l = unix::bind_in_owned_dir(&path, me, 0o660).unwrap();
        let g = Grants::new(Duration::from_secs(30));
        let cancel = tokio_util::sync::CancellationToken::new();
        let t = tokio::spawn(unix::serve_control(l, vec![me], g.clone(), cancel.clone()));
        // the client pins the gateway uid: the right one works ...
        let r = unix::request_grant(&path, &[me], GrantKind::ProtectionOff, None)
            .await
            .unwrap();
        assert!(r.ok, "{r:?}");
        assert!(g.allows(GrantKind::ProtectionOff));
        // ... a different pinned uid (an impostor socket) is refused
        assert!(
            unix::request_grant(&path, &[me + 1], GrantKind::Restore, None)
                .await
                .is_err()
        );
        // a group-writable directory is refused by the server
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o770)).unwrap();
        assert!(unix::bind_in_owned_dir(&d.path().join("x.sock"), me, 0o660).is_err());
        cancel.cancel();
        let _ = t.await;
    }
    /// The real unix path: a gateway socket in a directory of the gateway account, the engine (peer = this uid)
    /// arms, prepares and receives the TUN descriptor THROUGH the gateway, which got it from the "helper" (mock).
    #[cfg(unix)]
    #[tokio::test]
    async fn tun_descriptor_travels_helper_to_gateway_to_engine_over_real_sockets() {
        use std::io::{Read, Write};
        use std::os::unix::fs::PermissionsExt;
        let me = rustix::process::geteuid().as_raw();
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o750)).unwrap();
        let sock = d.path().join("gateway.sock");
        let mock = MockBackend::shared();
        let mut s = svc();
        s.engine_uids = vec![me];
        s.user_uids = vec![me + 1];
        s.controller_uids = vec![me + 2];
        let server = build_gateway_server(
            mock.clone(),
            &s,
            IdentityPin {
                uids: vec![me],
                ..Default::default()
            },
            Grants::new(Duration::from_secs(30)),
        );
        let l =
            cirquora_netd::transport::unix::bind(&cirquora_netd::transport::unix::UnixListenCfg {
                path: sock.clone(),
                owner_uid: None,
                dir_owner: me,
            })
            .unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        let t = tokio::spawn(unix::serve_gateway(server, l, cancel.clone()));
        let mut ep = cirquora_netd::transport::Endpoint::system(sock.to_str().unwrap());
        ep.expected_server_uids = vec![me];
        ep.dir_owner = me;
        let c = NetdClient::new(ep);
        let p = plan(me);
        c.arm_protection(&p.protection_plan(false)).await.unwrap();
        c.prepare(&p).await.unwrap();
        let h = c.tun_handoff().await.unwrap();
        let (fd, _) = h.into_fd().unwrap();
        let mut mine: std::os::unix::net::UnixStream = fd.into();
        let mut peer = mock
            .take_handoff_peer()
            .unix
            .expect("helper side of the TUN");
        peer.write_all(b"ip").unwrap();
        let mut b = [0u8; 2];
        mine.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"ip");
        cancel.cancel();
        let _ = t.await;
    }
    struct Sink(Mutex<Vec<Option<String>>>);
    impl OffTokenSink for Sink {
        fn set_off_token(&self, token: Option<String>) {
            self.0.lock().unwrap().push(token);
        }
    }

    #[tokio::test]
    async fn the_users_one_time_token_travels_with_the_grant_to_the_helper_client() {
        let mock = MockBackend::shared();
        let grants = Grants::new(Duration::from_secs(30));
        let sink = Arc::new(Sink(Mutex::new(vec![])));
        let pb = PolicyBackend::new(
            mock.clone(),
            grants.clone(),
            EnginePolicy::from_service(&svc()),
        )
        .with_token_sink(sink.clone());
        let ctx = OpCtx::real();
        // no grant: refused, and no token is released
        assert!(pb.disarm(&ctx).await.is_err());
        assert!(sink.0.lock().unwrap().is_empty());
        // a grant with a token: the token is handed over once, with the disarm
        let r = handle_control_line(
            br#"{"op":"grant","kind":"protection_off","token":"abc-123_X"}"#,
            &grants,
        );
        assert!(r.ok, "{r:?}");
        let _ = pb.disarm(&ctx).await;
        assert_eq!(
            sink.0.lock().unwrap().as_slice(),
            [Some("abc-123_X".to_string())]
        );
        let _ = pb.disarm(&ctx).await;
        assert_eq!(sink.0.lock().unwrap().len(), 1, "single use");
        // malformed tokens are refused and grant nothing
        for bad in ["", "a b", "a;b", &"x".repeat(200)] {
            let line = format!(r#"{{"op":"grant","kind":"restore","token":"{bad}"}}"#);
            assert!(!handle_control_line(line.as_bytes(), &grants).ok, "{bad:?}");
        }
        assert!(!grants.allows(GrantKind::Restore));
    }
}
