//! Application-side contracts: what the orchestrator implements to receive flows and DNS queries.

use std::net::SocketAddr;
use std::time::Instant;

use async_trait::async_trait;
use cirquora_core::Result;
use cirquora_engine::BoxStream;

/// Metadata of one accepted TCP flow (the local TCP handshake with the client has already completed).
#[derive(Clone, Debug)]
pub struct TcpFlowInfo {
    /// Monotonic flow id, unique for the lifetime of the `Stack`.
    pub id: u64,
    /// Client side of the flow (the local application behind the TUN device).
    pub src: SocketAddr,
    /// Destination the application tried to reach (IP and port; names are never resolved here).
    pub dst: SocketAddr,
    /// When the local handshake completed.
    pub accepted_at: Instant,
}

/// Decides what to do with an accepted TCP flow.
///
/// The orchestrator maps this to `LanePool::pick` + `engine.connect(...)` and returns the outbound stream.
/// The stack then pumps bytes both ways (with half-close propagation). If this returns `Err` (or exceeds
/// `StackLimits::connect_timeout`), the client connection is reset (RST).
#[async_trait]
pub trait FlowHandler: Send + Sync + 'static {
    async fn on_tcp(&self, flow: TcpFlowInfo) -> Result<BoxStream>;
}

/// Answers DNS queries intercepted on port 53 (UDP datagrams and TCP streams). Receives the raw DNS message,
/// returns the raw DNS answer, or `None` to give no answer (UDP: silently dropped, TCP: connection closed).
#[async_trait]
pub trait DnsHandler: Send + Sync + 'static {
    async fn answer(&self, query: Vec<u8>) -> Option<Vec<u8>>;

    /// Same, for a query that arrived over TCP (RFC 1035 section 4.2.2; the stack strips and adds the length
    /// prefix). Lets a handler skip UDP truncation. Defaults to [`DnsHandler::answer`].
    async fn answer_tcp(&self, query: Vec<u8>) -> Option<Vec<u8>> {
        self.answer(query).await
    }
}
