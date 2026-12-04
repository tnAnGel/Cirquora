//! A picked lane and the flows opened through it.

use crate::core::Core;
use crate::lane::LaneShared;
use cirquora_core::{CirquoraError, Result};
use cirquora_engine::{AsyncStream, BoxStream, StreamOptions, TargetAddr};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

/// RAII flow counter of a lane: `active_flows` goes up when created, down when dropped.
pub(crate) struct FlowGuard {
    lane: Arc<LaneShared>,
}

impl FlowGuard {
    fn new(lane: Arc<LaneShared>) -> Self {
        lane.active_flows.fetch_add(1, Ordering::Relaxed);
        lane.hub.changed.notify_one();
        Self { lane }
    }
}

impl Drop for FlowGuard {
    fn drop(&mut self) {
        self.lane.active_flows.fetch_sub(1, Ordering::Relaxed);
        self.lane.hub.changed.notify_one();
    }
}

/// A lane chosen for one flow by [`crate::LanePool::pick`].
pub struct LaneHandle {
    pub(crate) core: Arc<Core>,
    pub(crate) lane: Arc<LaneShared>,
}

impl std::fmt::Debug for LaneHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LaneHandle(lane {})", self.lane.id)
    }
}

impl LaneHandle {
    pub fn lane_id(&self) -> u8 {
        self.lane.id
    }

    /// Open a stream to `target` through this lane: the lane's current isolation key, the geo
    /// policy from `exit_countries` (strict, fail closed), bounded by the connect timeout.
    ///
    /// Fails (never falls back to a direct connection) when the lane died between `pick` and
    /// now or while connecting. The returned stream counts bytes into the lane, holds an RAII
    /// flow counter, and is cut with `ConnectionAborted` when the lane dies.
    pub async fn connect(&self, target: &TargetAddr) -> Result<BoxStream> {
        let view = self.lane.view();
        if !view.state.is_serving() {
            return Err(CirquoraError::Engine(format!(
                "lane {} is not serving ({:?})",
                self.lane.id, view.state
            )));
        }
        let guard = FlowGuard::new(self.lane.clone());
        let opts = StreamOptions {
            isolation: view.key,
            geo: self.core.geo.clone(),
        };
        let fut = tokio::time::timeout(
            self.core.tuning.connect_timeout,
            self.core.engine.connect(target, &opts),
        );
        let res = tokio::select! {
            biased;
            _ = view.token.cancelled() => Err(CirquoraError::Engine(format!("lane {} died while connecting", self.lane.id))),
            r = fut => match r {
                Ok(r) => r,
                Err(_) => Err(CirquoraError::Timeout(format!("connect to {target} through lane {}", self.lane.id))),
            },
        };
        match res {
            Ok(inner) => {
                self.lane.record_flow(true, None);
                Ok(Box::new(CountedStream {
                    inner,
                    lane: self.lane.clone(),
                    cancelled: Box::pin(view.token.clone().cancelled_owned()),
                    token: view.token,
                    errored: false,
                    _guard: guard,
                }))
            }
            Err(e) => {
                // A lane that was cancelled underneath us is not a flow error of the lane.
                if !view.token.is_cancelled() {
                    self.lane.record_flow(false, Some(&e.to_string()));
                }
                Err(e)
            }
        }
    }
}

struct CountedStream {
    inner: BoxStream,
    lane: Arc<LaneShared>,
    token: CancellationToken,
    cancelled: Pin<Box<WaitForCancellationFutureOwned>>,
    errored: bool,
    _guard: FlowGuard,
}

impl CountedStream {
    fn check_cancelled(&mut self, cx: &mut Context<'_>) -> Option<io::Error> {
        if self.token.is_cancelled() || self.cancelled.as_mut().poll(cx).is_ready() {
            return Some(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "Tor lane died",
            ));
        }
        None
    }
    fn note_error(&mut self, e: &io::Error) {
        if !self.errored && !self.token.is_cancelled() {
            self.errored = true;
            self.lane.record_flow(false, Some(&e.to_string()));
        }
    }
}

impl AsyncRead for CountedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if let Some(e) = this.check_cancelled(cx) {
            return Poll::Ready(Err(e));
        }
        let before = buf.filled().len();
        let p = Pin::new(&mut *this.inner as &mut dyn AsyncStream).poll_read(cx, buf);
        match &p {
            Poll::Ready(Ok(())) => {
                let n = buf.filled().len() - before;
                this.lane.bytes_in.fetch_add(n as u64, Ordering::Relaxed);
            }
            Poll::Ready(Err(e)) => this.note_error(e),
            Poll::Pending => {}
        }
        p
    }
}

impl AsyncWrite for CountedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        if let Some(e) = this.check_cancelled(cx) {
            return Poll::Ready(Err(e));
        }
        let p = Pin::new(&mut *this.inner as &mut dyn AsyncStream).poll_write(cx, buf);
        match &p {
            Poll::Ready(Ok(n)) => {
                this.lane.bytes_out.fetch_add(*n as u64, Ordering::Relaxed);
            }
            Poll::Ready(Err(e)) => this.note_error(e),
            Poll::Pending => {}
        }
        p
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if let Some(e) = this.check_cancelled(cx) {
            return Poll::Ready(Err(e));
        }
        Pin::new(&mut *this.inner as &mut dyn AsyncStream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        // Closing is always allowed, also on a dead lane (clean FIN toward the inner stream).
        Pin::new(&mut *self.inner as &mut dyn AsyncStream).poll_shutdown(cx)
    }
}
