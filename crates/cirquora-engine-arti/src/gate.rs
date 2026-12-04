//! Pre-dial gate: every TCP connection Arti opens to the outside world goes through this
//! `NetStreamProvider`, so the engine knows (and announces) each relay address BEFORE the SYN.
//!
//! Arti 0.49 has no public pre-dial hook in its guard manager or channel manager
//! (`GuardMgr` is not reachable from `TorClient`, `ChannelFactory` is fixed at construction).
//! Its runtime, however, is a pluggable value (`TorClient::with_runtime`): the transport layer
//! dials with `NetStreamProvider::connect` of that runtime, so wrapping the TCP provider sees
//! every dial of the process-internal client (guards, fallback/directory caches, bridges once
//! enabled) with the exact `ip:port`.

use async_trait::async_trait;
use cirquora_engine::RelayRegistry;
use std::io::Result as IoResult;
use std::net::SocketAddr;
use std::sync::Arc;
use tor_rtcompat::{CompoundRuntime, NetStreamProvider, PreferredRuntime, RuntimeSubstExt as _};

/// TCP provider that announces each destination to the [`RelayRegistry`] first.
#[derive(Clone)]
pub struct GateTcp {
    inner: PreferredRuntime,
    registry: Arc<RelayRegistry>,
}

impl GateTcp {
    pub fn new(inner: PreferredRuntime, registry: Arc<RelayRegistry>) -> Self {
        Self { inner, registry }
    }
}

#[async_trait]
impl NetStreamProvider<SocketAddr> for GateTcp {
    type Stream = <PreferredRuntime as NetStreamProvider<SocketAddr>>::Stream;
    type Listener = <PreferredRuntime as NetStreamProvider<SocketAddr>>::Listener;
    type ConnectOptions = <PreferredRuntime as NetStreamProvider<SocketAddr>>::ConnectOptions;
    type ListenOptions = <PreferredRuntime as NetStreamProvider<SocketAddr>>::ListenOptions;

    async fn connect(
        &self,
        addr: &SocketAddr,
        options: &Self::ConnectOptions,
    ) -> IoResult<Self::Stream> {
        // Order matters: announce (and wait for the firewall acknowledgement) first, dial second.
        if !self.registry.announce(*addr).await {
            tracing::warn!("relay allow-list acknowledgement timed out before dialing a relay; the firewall may drop this connection");
        }
        self.inner.connect(addr, options).await
    }

    async fn listen(
        &self,
        addr: &SocketAddr,
        options: &Self::ListenOptions,
    ) -> IoResult<Self::Listener> {
        self.inner.listen(addr, options).await
    }
}

/// The runtime handed to `TorClient::with_runtime`.
pub type GatedRuntime = CompoundRuntime<
    PreferredRuntime,
    PreferredRuntime,
    PreferredRuntime,
    GateTcp,
    PreferredRuntime,
    PreferredRuntime,
    PreferredRuntime,
>;

pub fn gated_runtime(inner: &PreferredRuntime, registry: Arc<RelayRegistry>) -> GatedRuntime {
    inner.with_tcp_provider(GateTcp::new(inner.clone(), registry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::net::TcpListener;

    async fn rt() -> PreferredRuntime {
        PreferredRuntime::current().unwrap()
    }

    #[tokio::test]
    async fn dial_is_announced_before_the_connection_and_waits_for_the_ack() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let reg = Arc::new(RelayRegistry::with_ack_timeout(16, Duration::from_secs(10)));
        let mut changes = reg.subscribe();
        let gate = GateTcp::new(rt().await, reg.clone());
        let dial =
            tokio::spawn(async move { gate.connect(&addr, &Default::default()).await.map(|_| ()) });
        // the announcement is visible while the connection is still held back
        changes.changed().await.unwrap();
        assert_eq!(reg.snapshot().endpoints, vec![addr]);
        let early = tokio::time::timeout(Duration::from_millis(300), l.accept()).await;
        assert!(early.is_err(), "connected before the firewall acknowledged");
        reg.ack(*changes.borrow());
        let (_s, _) = tokio::time::timeout(Duration::from_secs(5), l.accept())
            .await
            .unwrap()
            .unwrap();
        dial.await.unwrap().unwrap();
        // known address: no second wait, no generation change
        let g = reg.generation();
        let gate = GateTcp::new(rt().await, reg.clone());
        gate.connect(&addr, &Default::default()).await.unwrap();
        assert_eq!(reg.generation(), g);
    }

    #[tokio::test]
    async fn without_subscriber_the_gate_never_blocks() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let reg = Arc::new(RelayRegistry::with_ack_timeout(16, Duration::from_secs(30)));
        let gate = GateTcp::new(rt().await, reg.clone());
        tokio::time::timeout(
            Duration::from_secs(5),
            gate.connect(&addr, &Default::default()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(reg.snapshot().endpoints, vec![addr]);
    }

    #[tokio::test]
    async fn failed_dial_still_leaves_the_address_announced() {
        // nothing listens: the dial fails, but the announcement happened first
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        drop(l);
        let reg = Arc::new(RelayRegistry::new(4));
        let gate = GateTcp::new(rt().await, reg.clone());
        assert!(gate.connect(&addr, &Default::default()).await.is_err());
        assert_eq!(reg.snapshot().endpoints, vec![addr]);
    }
}
