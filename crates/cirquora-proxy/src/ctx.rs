use crate::stats::Counters;
use crate::target::is_blocked;
use crate::throttle::AuthThrottle;
use cirquora_core::{CirquoraError, GeoPolicy};
use cirquora_engine::{BoxStream, IsolationKey, StreamOptions, TargetAddr, TorEngine};
use std::net::IpAddr;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub(crate) struct Credentials {
    pub user: Vec<u8>,
    pub secret: Vec<u8>,
}

/// Shared, immutable per-endpoint context.
pub(crate) struct Ctx {
    pub engine: Arc<dyn TorEngine>,
    pub isolation: IsolationKey,
    pub geo: watch::Receiver<GeoPolicy>,
    pub auth: Option<Credentials>,
    pub counters: Arc<Counters>,
    pub handshake_timeout: Duration,
    pub connect_timeout: Duration,
    pub idle_timeout: Duration,
    pub cancel: CancellationToken,
    pub throttle: AuthThrottle,
    /// Test/dev escape hatch: allow loopback/private/local targets.
    pub allow_private_targets: bool,
}

impl Ctx {
    /// Open an engine stream. The geo policy is read at call time so live edits apply to new
    /// connections. There is no fallback path: failure is returned to the caller.
    pub async fn open_upstream(&self, target: &TargetAddr) -> Result<BoxStream, CirquoraError> {
        let opts = StreamOptions {
            isolation: self.isolation.clone(),
            geo: self.geo.borrow().clone(),
        };
        let r = match tokio::time::timeout(self.connect_timeout, self.engine.connect(target, &opts))
            .await
        {
            Ok(r) => r,
            Err(_) => Err(CirquoraError::Timeout("engine connect".into())),
        };
        if r.is_err() {
            self.counters.connect_failures.fetch_add(1, Relaxed);
        }
        r
    }

    pub fn strict_geo(&self) -> bool {
        self.geo.borrow().strict
    }

    /// True (and counted) when the target must be refused before reaching the engine.
    pub fn target_blocked(&self, target: &TargetAddr) -> bool {
        if !self.allow_private_targets && is_blocked(target) {
            self.counters.blocked_targets.fetch_add(1, Relaxed);
            tracing::debug!("blocked non-public target");
            return true;
        }
        false
    }

    /// Peer currently locked out after repeated auth failures (only when auth is enabled).
    pub fn peer_locked(&self, peer: IpAddr) -> bool {
        if self.auth.is_some() && self.throttle.is_locked(peer) {
            self.counters.auth_throttled.fetch_add(1, Relaxed);
            return true;
        }
        false
    }

    /// Record a failed authentication and wait out the penalty delay before the caller replies.
    pub async fn auth_failed(&self, peer: IpAddr) {
        let d = self
            .throttle
            .record_failure(peer)
            .min(self.handshake_timeout / 4);
        self.counters.auth_throttled.fetch_add(1, Relaxed);
        tokio::time::sleep(d).await;
    }

    pub fn auth_ok(&self, peer: IpAddr) {
        self.throttle.record_success(peer);
    }

    pub fn handshake_failed(&self) {
        self.counters.handshake_failures.fetch_add(1, Relaxed);
    }
}

/// Write all bytes within `dur`; false on error/timeout.
pub(crate) async fn write_timeout<W: AsyncWrite + Unpin>(
    w: &mut W,
    b: &[u8],
    dur: Duration,
) -> bool {
    matches!(
        tokio::time::timeout(dur, async {
            w.write_all(b).await?;
            w.flush().await
        })
        .await,
        Ok(Ok(()))
    )
}
