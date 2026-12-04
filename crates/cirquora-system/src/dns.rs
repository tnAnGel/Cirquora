//! `DnsHandler` of the stack: delegates to [`DnsService`] (every answer comes from `TorEngine::resolve`),
//! feeds the reverse name map, and forwards LAN-only names to an optional LAN resolver when `lan_exempt`.

use crate::names::{answer_addrs, NameMap};
use async_trait::async_trait;
use cirquora_dns::policy::{classify_name, BlockReason, NameClass};
use cirquora_dns::{is_private_ip, wire, ClientId, DnsService, Transport};
use cirquora_tunstack::DnsHandler;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Resolves names that must stay on the LAN (single labels, `.local`, `.lan`, private reverse names) when
/// `lan_exempt` is on. The daemon supplies it (it is the only process allowed to talk to the LAN resolver
/// directly, by identity); without one those names get NXDOMAIN from the DNS service.
#[async_trait]
pub trait LanForwarder: Send + Sync {
    /// Raw DNS query in, raw answer out; `None` = no answer.
    async fn forward(&self, query: &[u8]) -> Option<Vec<u8>>;
}

#[derive(Default)]
pub struct DnsCounters {
    pub answered: AtomicU64,
    pub lan_forwarded: AtomicU64,
    pub names_recorded: AtomicU64,
}

pub struct SystemDns {
    pub(crate) svc: DnsService,
    pub(crate) names: Arc<NameMap>,
    pub(crate) lan_exempt: bool,
    pub(crate) lan: Option<Arc<dyn LanForwarder>>,
    pub(crate) extra_blocked: Vec<String>,
    pub(crate) counters: Arc<DnsCounters>,
}

impl SystemDns {
    fn lan_name(&self, name: &str) -> bool {
        matches!(
            classify_name(name, &self.extra_blocked),
            NameClass::Blocked(
                BlockReason::SingleLabel | BlockReason::PrivateSuffix | BlockReason::PrivateReverse
            )
        )
    }
}

impl SystemDns {
    /// Answer one raw query that arrived over `transport`. The transport decides the size limit: UDP answers
    /// larger than the client's advertised payload (512 without EDNS, at most 1232) are truncated (`TC=1`, no
    /// records) so that the client retries over TCP; TCP answers are never truncated (limit 65535).
    pub async fn answer_via(&self, transport: Transport, query: Vec<u8>) -> Option<Vec<u8>> {
        let parsed = wire::parse_query(&query).ok();
        let qname = parsed.as_ref().and_then(|q| q.qname_ascii());
        if let (true, Some(lan), Some(name)) = (self.lan_exempt, &self.lan, &qname) {
            if self.lan_name(name) {
                if let Some(a) = lan.forward(&query).await {
                    self.counters.lan_forwarded.fetch_add(1, Ordering::Relaxed);
                    return Some(a);
                }
            }
        }
        let resp = self
            .svc
            .answer_from(ClientId::ANONYMOUS, transport, &query)
            .await?;
        self.counters.answered.fetch_add(1, Ordering::Relaxed);
        if let Some(name) = qname {
            for (ip, _ttl) in answer_addrs(&resp) {
                if !is_private_ip(ip) {
                    self.names.record(ip, &name);
                    self.counters.names_recorded.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        Some(resp)
    }

    /// DNS over TCP, one query (RFC 1035 section 4.2.2: the caller strips and adds the 2-byte length). No
    /// truncation: a large answer is delivered whole.
    pub async fn answer_tcp(&self, query: Vec<u8>) -> Option<Vec<u8>> {
        self.answer_via(Transport::Tcp, query).await
    }

    /// Serve a whole DNS-over-TCP connection: length-prefixed queries in sequence until EOF, answers framed the
    /// same way. A zero or oversized frame, a short read or a failed answer closes the connection (no resolver
    /// fallback of any kind). `max_query` bounds one query (the stack's limit is 4096).
    ///
    /// The stack reaches the TCP path through [`DnsHandler::answer_tcp`].
    pub async fn serve_tcp<S>(&self, stream: &mut S, max_query: usize) -> std::io::Result<()>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        loop {
            let Some(q) = wire::read_frame(stream, max_query).await? else {
                return Ok(());
            };
            let Some(ans) = self.answer_tcp(q).await else {
                return Ok(());
            };
            wire::write_frame(stream, &ans).await?;
        }
    }
}

#[async_trait]
impl DnsHandler for SystemDns {
    /// The stack's single entry point: UDP semantics (see [`SystemDns::answer_via`]).
    async fn answer(&self, query: Vec<u8>) -> Option<Vec<u8>> {
        self.answer_via(Transport::Udp, query).await
    }

    /// DNS over TCP from the stack: no truncation.
    async fn answer_tcp(&self, query: Vec<u8>) -> Option<Vec<u8>> {
        SystemDns::answer_tcp(self, query).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::{GeoPolicy, Ipv6Policy};
    use cirquora_dns::{DnsConfig, FixedIsolation};
    use cirquora_engine::{IsolationKey, MockBehavior, MockEngine, StreamOptions, TorEngine};
    use std::net::IpAddr;
    use std::time::Duration;

    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut m = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.') {
            m.push(l.len() as u8);
            m.extend_from_slice(l.as_bytes());
        }
        m.push(0);
        m.extend_from_slice(&qtype.to_be_bytes());
        m.extend_from_slice(&[0, 1]);
        m
    }

    /// Tor answers hold at most 16 addresses, so a >512-byte answer needs a long owner name plus 16 AAAA records
    /// (the question is echoed): 12 + ~254 + 16 * 28 = ~714 bytes.
    fn long_name() -> String {
        let l = "a".repeat(60);
        format!("{l}.{l}.{l}.{l}.com")
    }

    async fn dns_with_many_answers(n: usize) -> (SystemDns, Arc<MockEngine>) {
        let eng = MockEngine::new(MockBehavior::default());
        eng.start().await.unwrap();
        let ips: Vec<IpAddr> = (0..n)
            .map(|i| {
                IpAddr::V6(std::net::Ipv6Addr::new(
                    0x2606,
                    0x4700,
                    0,
                    0,
                    0,
                    0,
                    1,
                    i as u16 + 1,
                ))
            })
            .collect();
        eng.script_dns(&long_name(), Some(ips));
        let iso = Arc::new(FixedIsolation(StreamOptions {
            isolation: IsolationKey("system:dns".into()),
            geo: GeoPolicy::default(),
        }));
        let mut cfg = DnsConfig::new(iso);
        cfg.ipv6 = Ipv6Policy::Route;
        let svc = DnsService::new(eng.clone(), cfg).unwrap();
        let dns = SystemDns {
            svc,
            names: Arc::new(NameMap::new(64, Duration::from_secs(60))),
            lan_exempt: false,
            lan: None,
            extra_blocked: vec![],
            counters: Arc::new(DnsCounters::default()),
        };
        (dns, eng)
    }

    fn flags(m: &[u8]) -> u16 {
        u16::from_be_bytes([m[2], m[3]])
    }
    fn ancount(m: &[u8]) -> u16 {
        u16::from_be_bytes([m[6], m[7]])
    }

    /// A >512-byte answer: UDP gets TC=1 and no records (the client retries over TCP); TCP gets everything,
    /// whole, with proper 2-byte framing, and the reverse name map learned every address.
    #[tokio::test]
    async fn large_answer_is_truncated_over_udp_and_whole_over_tcp() {
        let (dns, _e) = dns_with_many_answers(16).await;
        let q = query(&long_name(), 28);

        let udp = dns.answer(q.clone()).await.unwrap();
        assert!(flags(&udp) & 0x0200 != 0, "UDP answer must carry TC=1");
        assert_eq!(ancount(&udp), 0);
        assert!(udp.len() <= 512);

        let tcp = dns.answer_tcp(q.clone()).await.unwrap();
        assert!(tcp.len() > 512, "test needs a large answer: {}", tcp.len());
        assert_eq!(flags(&tcp) & 0x0200, 0, "TCP answer must not be truncated");
        assert_eq!(ancount(&tcp), 16);
        assert_eq!(dns.names.len(), 16);

        // Framed round trip over an in-memory stream, two queries on one connection, then EOF.
        let (mut client, mut server) = tokio::io::duplex(64 * 1024);
        let serve = {
            let dns = &dns;
            async move { dns.serve_tcp(&mut server, 4096).await }
        };
        let client_side = async {
            use tokio::io::AsyncWriteExt;
            for _ in 0..2 {
                wire::write_frame(&mut client, &q).await.unwrap();
                let a = wire::read_frame(&mut client, 65_535)
                    .await
                    .unwrap()
                    .unwrap();
                assert!(a.len() > 512);
                assert_eq!(ancount(&a), 16);
                assert_eq!(flags(&a) & 0x0200, 0);
            }
            client.shutdown().await.unwrap();
        };
        let (r, ()) = tokio::join!(serve, client_side);
        r.unwrap();
    }

    #[tokio::test]
    async fn tcp_server_rejects_zero_and_oversized_frames() {
        use tokio::io::AsyncWriteExt;
        let (dns, _e) = dns_with_many_answers(2).await;
        for bad in [vec![0u8, 0], vec![0x10, 0x00, 1, 2]] {
            let (mut c, mut s) = tokio::io::duplex(4096);
            c.write_all(&bad).await.unwrap();
            c.shutdown().await.unwrap();
            let r = dns.serve_tcp(&mut s, 4096).await;
            assert!(r.is_err(), "bad frame {bad:?} must close the connection");
        }
    }

    struct NoFlows;
    #[async_trait]
    impl cirquora_tunstack::FlowHandler for NoFlows {
        async fn on_tcp(
            &self,
            _f: cirquora_tunstack::TcpFlowInfo,
        ) -> cirquora_core::Result<cirquora_engine::BoxStream> {
            Err(cirquora_core::CirquoraError::Engine(
                "no flows in this test".into(),
            ))
        }
    }

    /// End to end through the real tunstack: a client host queries port 53 over TCP and receives the whole
    /// >512-byte answer (the stack must call `answer_tcp`, not `answer`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn large_answer_reaches_a_tcp_client_through_the_stack() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (dns, _e) = dns_with_many_answers(16).await;
        let limits = cirquora_tunstack::StackLimits::default();
        let (a, b) = cirquora_tunstack::MemTun::pair(limits.mtu, 4096);
        let stack = Arc::new(
            cirquora_tunstack::Stack::new(Arc::new(NoFlows), Arc::new(dns), limits).unwrap(),
        );
        let cancel = tokio_util::sync::CancellationToken::new();
        let (s2, c2) = (stack.clone(), cancel.clone());
        let task = tokio::spawn(async move { s2.run(a, c2).await });
        let host = cirquora_tunstack::testkit::ClientHost::start(b, 32 * 1024);
        let mut conn = host.connect("9.9.9.9:53".parse().unwrap()).await.unwrap();
        let q = query(&long_name(), 28);
        conn.write_all(&(q.len() as u16).to_be_bytes())
            .await
            .unwrap();
        conn.write_all(&q).await.unwrap();
        let mut len = [0u8; 2];
        tokio::time::timeout(Duration::from_secs(5), conn.read_exact(&mut len))
            .await
            .unwrap()
            .unwrap();
        let n = u16::from_be_bytes(len) as usize;
        assert!(n > 512, "answer too small: {n}");
        let mut ans = vec![0u8; n];
        tokio::time::timeout(Duration::from_secs(5), conn.read_exact(&mut ans))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(flags(&ans) & 0x0200, 0, "TC must not be set over TCP");
        assert_eq!(ancount(&ans), 16);
        cancel.cancel();
        let _ = task.await;
    }
}
