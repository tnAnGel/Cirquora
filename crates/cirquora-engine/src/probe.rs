//! Authenticated exit probe shared by the Tor backends (closes audit item L3).
//!
//! The exit relay is untrusted: over plain HTTP it can forge the answer. The probe therefore
//! speaks **HTTPS only** through the Tor stream, validates the server certificate against the
//! Mozilla root store (`webpki-roots`), pins the certificate hostname to the probe host, and by
//! default cross-checks the IP with a **second independent HTTPS source**.
//!
//! Policy (fail closed, never fabricate): the probe succeeds only if every configured source
//! answers `200` with a well-formed, size-limited body naming the *same* public IP. Any TLS
//! failure, timeout, oversized response, malformed body, `IsTor:false` flag or disagreement
//! between sources makes the whole probe fail. With the secondary source disabled the result is
//! single-source (still authenticated by TLS, but one third party is trusted).
//!
//! A malicious exit can still refuse service or delay, and a *colluding* pair of HTTPS
//! endpoints would be needed to forge both answers with valid certificates; that is outside the
//! threat model. The GeoIP country is derived by the caller from the verified IP.

use crate::{BoxStream, TargetAddr};
use cirquora_core::{CirquoraError, Result};
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

pub const DEFAULT_PRIMARY_URL: &str = "https://api.ipify.org/";
/// Tor Project's own check service: also reports `IsTor`.
pub const DEFAULT_SECONDARY_URL: &str = "https://check.torproject.org/api/ip";
/// Upper bound of one raw response (status line + headers + body).
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 16 * 1024;

/// Probe settings (shared by the Arti and C Tor backends).
#[derive(Clone, Debug)]
pub struct ProbeConfig {
    /// First `https://` source; the body must contain the caller's IP.
    pub primary_url: String,
    /// Second, independent `https://` source (different host). `None` = single-source probe.
    pub secondary_url: Option<String>,
    /// Hard limit of one raw response, headers included. Larger responses are rejected.
    pub max_response_bytes: usize,
    /// Replace the built-in `webpki-roots` trust store. **Tests only**; leave `None` in products.
    pub roots_override: Option<RootCertStore>,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            primary_url: DEFAULT_PRIMARY_URL.into(),
            secondary_url: Some(DEFAULT_SECONDARY_URL.into()),
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            roots_override: None,
        }
    }
}

impl ProbeConfig {
    pub fn validate(&self) -> Result<()> {
        let a = ProbeUrl::parse(&self.primary_url)?;
        if let Some(s) = &self.secondary_url {
            let b = ProbeUrl::parse(s)?;
            if a.host.eq_ignore_ascii_case(&b.host) {
                return Err(CirquoraError::InvalidConfig(
                    "probe sources must be on different hosts".into(),
                ));
            }
        }
        if !(256..=1024 * 1024).contains(&self.max_response_bytes) {
            return Err(CirquoraError::InvalidConfig(
                "probe max_response_bytes must be within 256..=1048576".into(),
            ));
        }
        Ok(())
    }

    fn tls(&self) -> Arc<ClientConfig> {
        let roots = match &self.roots_override {
            Some(r) => r.clone(),
            None => RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            },
        };
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring provider supports the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    }
}

/// Parsed `https://host[:port]/path` probe URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeUrl {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl ProbeUrl {
    pub fn parse(url: &str) -> Result<Self> {
        let bad = |m: &str| CirquoraError::InvalidConfig(format!("probe_url {url:?}: {m}"));
        let rest = url
            .strip_prefix("https://")
            .ok_or_else(|| bad("only https:// is supported"))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
            return Err(bad("invalid host"));
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| bad("invalid port"))?),
            None => (authority, 443),
        };
        if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(bad("invalid host"));
        }
        if ServerName::try_from(host.to_string()).is_err() {
            return Err(bad("invalid host"));
        }
        if path.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(bad("invalid path"));
        }
        Ok(Self {
            host: host.into(),
            port,
            path: path.into(),
        })
    }

    pub fn request(&self) -> String {
        format!(
            "GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: cirquora-probe\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            self.path, self.host
        )
    }
}

/// One source's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeAnswer {
    pub ip: IpAddr,
    /// `IsTor` flag when the source reports one (Tor Project check).
    pub is_tor: Option<bool>,
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_broadcast())
        }
        IpAddr::V6(v) => !(v.is_loopback() || v.is_unspecified() || v.is_multicast()),
    }
}

fn json_str<'a>(t: &'a str, lower: &str, key: &str) -> Option<&'a str> {
    let i = lower.find(key)?;
    let rest = t[i + key.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

/// Extract the exit IP from a body: a bare IP, or JSON containing `"ip"` / `"IP"` / `"origin"`.
/// `None` when nothing parses (never guesses).
pub fn parse_exit_ip(body: &str) -> Option<IpAddr> {
    let t = body.trim();
    if let Ok(ip) = t.parse::<IpAddr>() {
        return Some(ip);
    }
    let lower = t.to_ascii_lowercase();
    for key in ["\"ip\"", "\"origin\""] {
        if let Some(s) = json_str(t, &lower, key) {
            if let Ok(ip) = s.trim().parse::<IpAddr>() {
                return Some(ip);
            }
        }
    }
    None
}

/// Parse a response body into an answer; the IP must be a public address.
pub fn parse_answer(body: &str) -> Option<ProbeAnswer> {
    let ip = parse_exit_ip(body).filter(|ip| is_public(*ip))?;
    let lower = body.to_ascii_lowercase();
    let is_tor = lower.find("\"istor\"").and_then(|i| {
        let rest = lower[i + 7..].trim_start().strip_prefix(':')?.trim_start();
        if rest.starts_with("true") {
            Some(true)
        } else if rest.starts_with("false") {
            Some(false)
        } else {
            None
        }
    });
    Some(ProbeAnswer { ip, is_tor })
}

/// Split a raw HTTP response into (status, header block, body bytes).
fn split_http(raw: &[u8]) -> Option<(u16, String, &[u8])> {
    let pos = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..pos]).ok()?;
    let status = head
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((status, head.to_string(), &raw[pos + 4..]))
}

fn fail(msg: impl Into<String>) -> CirquoraError {
    CirquoraError::Engine(msg.into())
}

/// Interpret a raw response. `clean_eof`: the TLS peer closed with `close_notify`.
fn evaluate(raw: &[u8], clean_eof: bool, host: &str) -> Result<ProbeAnswer> {
    let (status, head, body) =
        split_http(raw).ok_or_else(|| fail(format!("malformed probe response from {host}")))?;
    if status != 200 {
        return Err(fail(format!("probe {host} returned HTTP {status}")));
    }
    let mut content_length = None;
    for line in head.lines().skip(1) {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "transfer-encoding" && !v.eq_ignore_ascii_case("identity") {
            return Err(fail(format!("probe {host}: unsupported transfer encoding")));
        }
        if k == "content-length" {
            content_length = Some(
                v.parse::<usize>()
                    .map_err(|_| fail(format!("probe {host}: bad content-length")))?,
            );
        }
    }
    match content_length {
        Some(n) if n != body.len() => {
            return Err(fail(format!("probe {host}: truncated or padded body")))
        }
        None if !clean_eof => return Err(fail(format!("probe {host}: truncated response"))),
        _ => {}
    }
    let text =
        std::str::from_utf8(body).map_err(|_| fail(format!("probe {host}: non-UTF-8 body")))?;
    parse_answer(text).ok_or_else(|| fail(format!("probe {host}: no valid public IP in body")))
}

async fn fetch<F, Fut>(
    url: &ProbeUrl,
    tls: &TlsConnector,
    max: usize,
    connect: &F,
) -> Result<ProbeAnswer>
where
    F: Fn(TargetAddr) -> Fut,
    Fut: Future<Output = Result<BoxStream>>,
{
    let tcp = connect(TargetAddr::Domain(url.host.clone(), url.port)).await?;
    // The certificate must be valid for exactly the probe host (pinned name, not what the
    // exit says).
    let name = ServerName::try_from(url.host.clone()).map_err(|_| fail("invalid probe host"))?;
    let mut s = tls
        .connect(name, tcp)
        .await
        .map_err(|e| fail(format!("probe TLS to {} failed: {e}", url.host)))?;
    s.write_all(url.request().as_bytes()).await?;
    s.flush().await?;
    let mut buf = Vec::new();
    let r = (&mut s).take(max as u64 + 1).read_to_end(&mut buf).await;
    if buf.len() > max {
        return Err(fail(format!(
            "probe {}: response larger than {max} bytes",
            url.host
        )));
    }
    let clean_eof = match r {
        Ok(_) => true,
        // Peer closed without close_notify: only acceptable with a matching Content-Length.
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => false,
        Err(e) => return Err(e.into()),
    };
    evaluate(&buf, clean_eof, &url.host)
}

/// Attempts when the sources disagree: Tor may carry the two streams over different circuits
/// (hence different exits), which is not forgery. Persistent disagreement still fails.
const DISAGREEMENT_ATTEMPTS: usize = 3;

enum Round {
    Agreed(IpAddr),
    Disagree(String),
}

async fn one_round<F, Fut>(
    cfg: &ProbeConfig,
    urls: &[ProbeUrl],
    tls: &TlsConnector,
    connect: &F,
) -> Result<Round>
where
    F: Fn(TargetAddr) -> Fut,
    Fut: Future<Output = Result<BoxStream>>,
{
    let mut first: Option<(String, ProbeAnswer)> = None;
    for u in urls {
        let a = fetch(u, tls, cfg.max_response_bytes, connect).await?;
        if a.is_tor == Some(false) {
            return Err(fail(format!(
                "{} reports the connection is not from Tor",
                u.host
            )));
        }
        match &first {
            None => first = Some((u.host.clone(), a)),
            Some((h, f)) if f.ip != a.ip => {
                return Ok(Round::Disagree(format!(
                    "probe sources disagree ({h}={} vs {}={}); refusing to report an exit",
                    f.ip, u.host, a.ip
                )))
            }
            Some(_) => {}
        }
    }
    let (_, a) = first.ok_or_else(|| fail("no probe source"))?;
    Ok(Round::Agreed(a.ip))
}

/// Run the probe over streams produced by `connect` (which must route through the Tor exit under
/// test and reuse the same isolation for every call). Apply the overall deadline in the caller.
pub async fn probe_exit_ip<F, Fut>(cfg: &ProbeConfig, connect: F) -> Result<IpAddr>
where
    F: Fn(TargetAddr) -> Fut,
    Fut: Future<Output = Result<BoxStream>>,
{
    cfg.validate()?;
    let tls = TlsConnector::from(cfg.tls());
    let mut urls = vec![ProbeUrl::parse(&cfg.primary_url)?];
    if let Some(s) = &cfg.secondary_url {
        urls.push(ProbeUrl::parse(s)?);
    }
    let mut last = String::new();
    for _ in 0..DISAGREEMENT_ATTEMPTS {
        match one_round(cfg, &urls, &tls, &connect).await? {
            Round::Agreed(ip) => return Ok(ip),
            Round::Disagree(m) => last = m,
        }
    }
    Err(fail(last))
}

/// Local TLS PKI for tests (feature `test-tls`): a throw-away CA, leaf servers, and forged ones.
#[cfg(any(test, feature = "test-tls"))]
pub mod testing {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
    use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio_rustls::rustls::ServerConfig;

    pub struct TestPki {
        ca: rcgen::Certificate,
        ca_key: KeyPair,
    }

    fn server_cfg(chain: Vec<CertificateDer<'static>>, key: Vec<u8>) -> Arc<ServerConfig> {
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(chain, PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))
                .unwrap(),
        )
    }

    impl Default for TestPki {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TestPki {
        pub fn new() -> Self {
            let mut p = CertificateParams::new(Vec::<String>::new()).unwrap();
            p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            p.distinguished_name
                .push(DnType::CommonName, "cirquora test CA");
            let ca_key = KeyPair::generate().unwrap();
            let ca = p.self_signed(&ca_key).unwrap();
            Self { ca, ca_key }
        }

        /// Trust store containing only this CA.
        pub fn roots(&self) -> RootCertStore {
            let mut r = RootCertStore::empty();
            r.add(self.ca.der().clone()).unwrap();
            r
        }

        /// Server certificate signed by this CA, valid for `hosts`.
        pub fn server(&self, hosts: &[&str]) -> Arc<ServerConfig> {
            let p = CertificateParams::new(hosts.iter().map(|h| h.to_string()).collect::<Vec<_>>())
                .unwrap();
            let k = KeyPair::generate().unwrap();
            let c = p.signed_by(&k, &self.ca, &self.ca_key).unwrap();
            server_cfg(vec![c.der().clone()], k.serialize_der())
        }

        /// Certificate NOT chained to any trusted root (self-signed, "forged by the exit").
        pub fn forged_self_signed(hosts: &[&str]) -> Arc<ServerConfig> {
            let k = KeyPair::generate().unwrap();
            let c = CertificateParams::new(hosts.iter().map(|h| h.to_string()).collect::<Vec<_>>())
                .unwrap()
                .self_signed(&k)
                .unwrap();
            server_cfg(vec![c.der().clone()], k.serialize_der())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TestPki;
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;
    use tokio_rustls::rustls::ServerConfig;
    use tokio_rustls::TlsAcceptor;

    #[derive(Clone)]
    enum Reply {
        Body(String),
        Raw(Vec<u8>),
        Slow,
    }

    /// Spawn a TLS server answering every connection with `reply`; returns its address.
    async fn serve(cfg: Arc<ServerConfig>, reply: Reply) -> std::net::SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let acc = TlsAcceptor::from(cfg);
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = l.accept().await else {
                    return;
                };
                let acc = acc.clone();
                let reply = reply.clone();
                tokio::spawn(async move {
                    let Ok(mut s) = acc.accept(tcp).await else {
                        return;
                    };
                    let mut b = [0u8; 1024];
                    let _ = s.read(&mut b).await;
                    match reply {
                        Reply::Body(body) => {
                            let r = format!(
                                "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = s.write_all(r.as_bytes()).await;
                            let _ = s.shutdown().await;
                        }
                        Reply::Raw(v) => {
                            let _ = s.write_all(&v).await;
                            let _ = s.shutdown().await;
                        }
                        Reply::Slow => {
                            tokio::time::sleep(std::time::Duration::from_secs(3600)).await
                        }
                    }
                });
            }
        });
        addr
    }

    type Routes = Vec<(&'static str, std::net::SocketAddr)>;

    /// Connector that maps probe hostnames to local servers (stands in for the Tor stream).
    fn connector(
        routes: Routes,
        hits: Arc<AtomicUsize>,
    ) -> impl Fn(TargetAddr) -> std::pin::Pin<Box<dyn Future<Output = Result<BoxStream>> + Send>>
    {
        move |t| {
            let routes = routes.clone();
            let hits = hits.clone();
            Box::pin(async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let TargetAddr::Domain(h, _) = t else {
                    panic!("domain expected")
                };
                let a = routes.iter().find(|(n, _)| *n == h).expect("route").1;
                let s = tokio::net::TcpStream::connect(a).await?;
                Ok(Box::new(s) as BoxStream)
            })
        }
    }

    fn cfg(pki: &TestPki, two: bool) -> ProbeConfig {
        ProbeConfig {
            primary_url: "https://one.probe.test/".into(),
            secondary_url: two.then(|| "https://two.probe.test/api/ip".into()),
            max_response_bytes: 2048,
            roots_override: Some(pki.roots()),
        }
    }

    const IP: &str = "198.51.100.9";

    async fn run(c: &ProbeConfig, r: Routes) -> Result<IpAddr> {
        probe_exit_ip(c, connector(r, Arc::new(AtomicUsize::new(0)))).await
    }

    #[tokio::test]
    async fn valid_certs_and_agreeing_sources_accepted() {
        let pki = TestPki::new();
        let a = serve(
            pki.server(&["one.probe.test"]),
            Reply::Body(format!("{IP}\n")),
        )
        .await;
        let b = serve(
            pki.server(&["two.probe.test"]),
            Reply::Body(format!(r#"{{"IsTor":true,"IP":"{IP}"}}"#)),
        )
        .await;
        let ip = run(
            &cfg(&pki, true),
            vec![("one.probe.test", a), ("two.probe.test", b)],
        )
        .await
        .unwrap();
        assert_eq!(ip, IP.parse::<IpAddr>().unwrap());
    }

    #[tokio::test]
    async fn single_source_mode_works() {
        let pki = TestPki::new();
        let a = serve(pki.server(&["one.probe.test"]), Reply::Body(IP.into())).await;
        let ip = run(&cfg(&pki, false), vec![("one.probe.test", a)])
            .await
            .unwrap();
        assert_eq!(ip.to_string(), IP);
    }

    #[tokio::test]
    async fn forged_self_signed_cert_rejected() {
        let pki = TestPki::new();
        let a = serve(
            TestPki::forged_self_signed(&["one.probe.test"]),
            Reply::Body(IP.into()),
        )
        .await;
        let e = run(&cfg(&pki, false), vec![("one.probe.test", a)])
            .await
            .unwrap_err();
        assert!(e.to_string().contains("TLS"), "{e}");
    }

    #[tokio::test]
    async fn cert_from_untrusted_ca_rejected() {
        let pki = TestPki::new();
        let other = TestPki::new();
        let a = serve(other.server(&["one.probe.test"]), Reply::Body(IP.into())).await;
        assert!(run(&cfg(&pki, false), vec![("one.probe.test", a)])
            .await
            .is_err());
    }

    #[tokio::test]
    async fn wrong_hostname_cert_rejected() {
        let pki = TestPki::new();
        // Valid chain, but for another host: the exit cannot swap in a different valid cert.
        let a = serve(pki.server(&["evil.example"]), Reply::Body(IP.into())).await;
        let e = run(&cfg(&pki, false), vec![("one.probe.test", a)])
            .await
            .unwrap_err();
        assert!(e.to_string().contains("TLS"), "{e}");
    }

    #[tokio::test]
    async fn disagreeing_sources_rejected() {
        let pki = TestPki::new();
        let a = serve(pki.server(&["one.probe.test"]), Reply::Body(IP.into())).await;
        let b = serve(
            pki.server(&["two.probe.test"]),
            Reply::Body("203.0.113.77".into()),
        )
        .await;
        let e = run(
            &cfg(&pki, true),
            vec![("one.probe.test", a), ("two.probe.test", b)],
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("disagree"), "{e}");
        // Persistent disagreement is retried a bounded number of times, then rejected.
        let hits = Arc::new(AtomicUsize::new(0));
        let r = vec![("one.probe.test", a), ("two.probe.test", b)];
        assert!(probe_exit_ip(&cfg(&pki, true), connector(r, hits.clone()))
            .await
            .is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 2 * DISAGREEMENT_ATTEMPTS);
    }

    #[tokio::test]
    async fn istor_false_rejected() {
        let pki = TestPki::new();
        let a = serve(pki.server(&["one.probe.test"]), Reply::Body(IP.into())).await;
        let b = serve(
            pki.server(&["two.probe.test"]),
            Reply::Body(format!(r#"{{"IsTor":false,"IP":"{IP}"}}"#)),
        )
        .await;
        let e = run(
            &cfg(&pki, true),
            vec![("one.probe.test", a), ("two.probe.test", b)],
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("not from Tor"), "{e}");
    }

    #[tokio::test]
    async fn oversized_response_rejected() {
        let pki = TestPki::new();
        let big = format!("{IP}\n{}", " ".repeat(10_000));
        let a = serve(pki.server(&["one.probe.test"]), Reply::Body(big)).await;
        let e = run(&cfg(&pki, false), vec![("one.probe.test", a)])
            .await
            .unwrap_err();
        assert!(e.to_string().contains("larger"), "{e}");
    }

    #[tokio::test(start_paused = true)]
    async fn slow_response_hits_deadline() {
        let pki = TestPki::new();
        let a = serve(pki.server(&["one.probe.test"]), Reply::Slow).await;
        let c = cfg(&pki, false);
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run(&c, vec![("one.probe.test", a)]),
        )
        .await;
        assert!(r.is_err(), "a stalled source must not complete the probe");
    }

    #[tokio::test]
    async fn bad_http_rejected() {
        let pki = TestPki::new();
        for raw in [
            &b"HTTP/1.0 500 Oops\r\nContent-Length: 3\r\n\r\nabc"[..],
            b"HTTP/1.0 200 OK\r\nContent-Length: 50\r\n\r\n198.51.100.9",
            b"HTTP/1.0 200 OK\r\n\r\n198.51.100.9", // no length + TLS ok => accepted below
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            b"HTTP/1.0 200 OK\r\nContent-Length: 9\r\n\r\n127.0.0.1\n",
            b"garbage",
        ] {
            let a = serve(pki.server(&["one.probe.test"]), Reply::Raw(raw.to_vec())).await;
            let r = run(&cfg(&pki, false), vec![("one.probe.test", a)]).await;
            if raw.starts_with(b"HTTP/1.0 200 OK\r\n\r\n") {
                assert!(r.is_ok());
            } else {
                assert!(r.is_err(), "{:?}", String::from_utf8_lossy(raw));
            }
        }
    }

    #[test]
    fn config_validation_and_parsing() {
        ProbeConfig::default().validate().unwrap();
        let bad = |c: ProbeConfig| assert!(c.validate().is_err());
        bad(ProbeConfig {
            primary_url: "http://api.ipify.org/".into(),
            ..Default::default()
        });
        // same host is not an independent source
        bad(ProbeConfig {
            secondary_url: Some("https://API.ipify.org/x".into()),
            ..Default::default()
        });
        bad(ProbeConfig {
            max_response_bytes: 10,
            ..Default::default()
        });
        let u = ProbeUrl::parse("https://example.com:8443/a").unwrap();
        assert_eq!((u.port, u.path.as_str()), (8443, "/a"));
        assert!(ProbeUrl::parse("https://a b/").is_err());
        assert!(ProbeUrl::parse("https://h:99999/").is_err());
        assert!(ProbeUrl::parse("https://u@h/").is_err());
    }

    #[test]
    fn answer_parsing() {
        assert_eq!(parse_exit_ip("203.0.113.7\n"), "203.0.113.7".parse().ok());
        let a = parse_answer(r#"{"IsTor":true,"IP":"198.51.100.2"}"#).unwrap();
        assert_eq!(a.is_tor, Some(true));
        assert_eq!(
            parse_exit_ip(r#"{"origin": "2001:db8::1"}"#),
            "2001:db8::1".parse().ok()
        );
        assert!(parse_answer("10.0.0.1").is_none());
        assert!(parse_answer("<html>").is_none());
    }
}
