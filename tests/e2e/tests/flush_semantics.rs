//! Regression test for the live-Tor bug found by `scripts/smoke-live-tor.sh`: Arti's `DataStream`
//! buffers writes until `flush()`, and the relay never flushed, so no client byte ever reached the
//! destination (TLS handshakes hung). The engine below reproduces those semantics on top of the
//! mock: bytes written to the stream are only delivered after `poll_flush`.

mod common;
use async_trait::async_trait;
use cirquora_core::{
    CountryCode, EngineKind, EngineState, ExitInfo, Protocol, ProxyConfig, Result,
};
use cirquora_daemon::{Manager, ManagerConfig};
use cirquora_engine::{BoxStream, MockBehavior, MockEngine, StreamOptions, TargetAddr, TorEngine};
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

struct FlushGated {
    inner: BoxStream,
    pending: Vec<u8>,
}

impl AsyncRead for FlushGated {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        b: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, b)
    }
}

impl AsyncWrite for FlushGated {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.pending.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while !self.pending.is_empty() {
            let this = &mut *self;
            let n = match Pin::new(&mut this.inner).poll_write(cx, &this.pending) {
                Poll::Ready(Ok(n)) => n,
                other => return other.map(|r| r.map(|_| ())),
            };
            self.pending.drain(..n);
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.as_mut().poll_flush(cx) {
            Poll::Ready(Ok(())) => Pin::new(&mut self.inner).poll_shutdown(cx),
            other => other,
        }
    }
}

struct GatedEngine(Arc<MockEngine>);

#[async_trait]
impl TorEngine for GatedEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Mock
    }
    async fn start(&self) -> Result<()> {
        self.0.start().await
    }
    async fn stop(&self) -> Result<()> {
        self.0.stop().await
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.0.state()
    }
    async fn connect(&self, t: &TargetAddr, o: &StreamOptions) -> Result<BoxStream> {
        let inner = self.0.connect(t, o).await?;
        Ok(Box::new(FlushGated {
            inner,
            pending: vec![],
        }))
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.0.refresh_circuits().await
    }
    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        self.0.available_countries().await
    }
    async fn probe_exit(&self, o: &StreamOptions) -> Result<ExitInfo> {
        self.0.probe_exit(o).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn relay_flushes_so_buffering_tor_streams_deliver_client_bytes() {
    let dir = common::short_tempdir();
    let engine: Arc<dyn TorEngine> = Arc::new(GatedEngine(MockEngine::new(MockBehavior {
        bootstrap_delay: Duration::from_millis(5),
        ..MockBehavior::default()
    })));
    let mgr = Manager::open(ManagerConfig::new(dir.path().join("cirquora.db"), engine))
        .await
        .unwrap();
    let port = common::free_port();
    let id = mgr
        .create_proxy(ProxyConfig::new("gated", port, Protocol::Socks5))
        .await
        .unwrap()
        .config
        .id;
    mgr.start_proxy(&id).await.unwrap();
    assert!(
        common::serves(port).await,
        "echo through a stream that only sends on flush() must work"
    );
    mgr.shutdown().await;
}
