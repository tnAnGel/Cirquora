//! A deliberately tiny HTTP/1.1 GET client for fetching one file.
//!
//! The transport is pluggable ([`Dial`]): the daemon provides a dialer that goes through the Tor
//! client, tests use loopback. `https://` is spoken with rustls (webpki roots); `http://` exists for
//! loopback tests and is refused for non-loopback hosts.

use crate::error::{GeoError, Result};
use async_trait::async_trait;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type BoxIo = Box<dyn Io>;

/// Opens a byte stream to `host:port` (the host is a name: resolution is the dialer's business, so
/// a Tor dialer resolves it at the exit and nothing leaks to the local resolver).
#[async_trait]
pub trait Dial: Send + Sync {
    async fn dial(&self, host: &str, port: u16) -> Result<BoxIo>;
}

/// Plain TCP (direct mode, tests).
pub struct DirectDial;

#[async_trait]
impl Dial for DirectDial {
    async fn dial(&self, host: &str, port: u16) -> Result<BoxIo> {
        let s = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|e| GeoError::Network(format!("connect: {e}")))?;
        Ok(Box::new(s))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Url {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Url {
    pub(crate) fn parse(s: &str) -> Result<Url> {
        let (tls, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(GeoError::Network("unsupported URL scheme".into()));
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (
                h.trim_matches(|c| c == '[' || c == ']'),
                p.parse::<u16>()
                    .map_err(|_| GeoError::Network("bad port in URL".into()))?,
            ),
            _ => (authority, if tls { 443 } else { 80 }),
        };
        if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '\r' || c == '\n') {
            return Err(GeoError::Network("bad host in URL".into()));
        }
        if !tls {
            let loopback = host == "localhost"
                || host.ends_with(".test")
                || host
                    .parse::<IpAddr>()
                    .map(|i| i.is_loopback())
                    .unwrap_or(false);
            if !loopback {
                return Err(GeoError::Network(
                    "plain http is only allowed for loopback test hosts".into(),
                ));
            }
        }
        Ok(Url {
            tls,
            host: host.to_string(),
            port,
            path: path.to_string(),
        })
    }
}

fn tls_config() -> Arc<tokio_rustls::rustls::ClientConfig> {
    use tokio_rustls::rustls;
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("ring supports the default protocol versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    Arc::new(cfg)
}

/// Result of a conditional GET.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Fetched {
    /// 304: our copy is current.
    NotModified,
    /// 200: body was written to the target file.
    Body { etag: Option<String>, bytes: u64 },
}

pub(crate) struct FetchLimits {
    pub max_bytes: u64,
    /// No byte arriving for this long aborts the transfer.
    pub idle: Duration,
    /// Hard bound for the whole request.
    pub total: Duration,
}

const MAX_HEADER_BYTES: usize = 16 * 1024;

/// GET `url`, sending `If-None-Match: etag` when given. A 200 body is streamed to `dest`
/// (created/truncated, fsynced) without ever exceeding `limits.max_bytes`.
pub(crate) async fn fetch_to_file(
    dial: &dyn Dial,
    url: &Url,
    etag: Option<&str>,
    dest: &Path,
    limits: &FetchLimits,
) -> Result<Fetched> {
    let run = async {
        let mut cur = url.clone();
        // Redirects are followed only to the allow-listed hosts (or the same origin), at most
        // MAX_REDIRECTS times: a loop or an off-list target is an error, never a detour.
        for _ in 0..=MAX_REDIRECTS {
            match fetch_inner(dial, &cur, etag, dest, limits).await? {
                Step::Done(f) => return Ok(f),
                Step::Redirect(loc) => {
                    let next = resolve_location(&cur, &loc)?;
                    if !redirect_allowed(&cur, &next) {
                        return Err(GeoError::Network(format!(
                            "refused redirect to {}",
                            next.host
                        )));
                    }
                    cur = next;
                }
            }
        }
        Err(GeoError::Network("too many redirects".into()))
    };
    match tokio::time::timeout(limits.total, run).await {
        Ok(r) => r,
        Err(_) => Err(GeoError::Timeout),
    }
}

const MAX_REDIRECTS: usize = 3;
/// Hosts a redirect may lead to (besides the origin that issued it).
const REDIRECT_HOSTS: [&str; 3] = [
    "raw.githubusercontent.com",
    "github.com",
    "cdn.jsdelivr.net",
];

pub(crate) fn redirect_allowed(from: &Url, to: &Url) -> bool {
    let same_origin = from.tls == to.tls && from.host == to.host && from.port == to.port;
    let listed = to.tls && to.port == 443 && REDIRECT_HOSTS.contains(&to.host.as_str());
    same_origin || listed
}

fn resolve_location(base: &Url, loc: &str) -> Result<Url> {
    let loc = loc.trim();
    if loc.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return Err(GeoError::Network("malformed redirect".into()));
    }
    if loc.starts_with('/') && !loc.starts_with("//") {
        let scheme = if base.tls { "https" } else { "http" };
        return Url::parse(&format!(
            "{scheme}://{}:{}{loc}",
            bracket(&base.host),
            base.port
        ));
    }
    Url::parse(loc)
}

fn bracket(h: &str) -> String {
    if h.contains(':') {
        format!("[{h}]")
    } else {
        h.to_string()
    }
}

enum Step {
    Done(Fetched),
    Redirect(String),
}

async fn io_timeout<T>(
    d: Duration,
    f: impl std::future::Future<Output = std::io::Result<T>>,
) -> Result<T> {
    match tokio::time::timeout(d, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(GeoError::Network(e.to_string())),
        Err(_) => Err(GeoError::Timeout),
    }
}

async fn fetch_inner(
    dial: &dyn Dial,
    url: &Url,
    etag: Option<&str>,
    dest: &Path,
    limits: &FetchLimits,
) -> Result<Step> {
    let raw = tokio::time::timeout(
        limits.idle.max(Duration::from_secs(30)),
        dial.dial(&url.host, url.port),
    )
    .await
    .map_err(|_| GeoError::Timeout)??;
    let io: BoxIo = if url.tls {
        let name = tokio_rustls::rustls::pki_types::ServerName::try_from(url.host.clone())
            .map_err(|_| GeoError::Network("bad TLS server name".into()))?;
        let c = tokio_rustls::TlsConnector::from(tls_config());
        let s = io_timeout(
            limits.idle.max(Duration::from_secs(30)),
            c.connect(name, raw),
        )
        .await?;
        Box::new(s)
    } else {
        raw
    };
    let mut io = BufReader::with_capacity(64 * 1024, io);

    let mut req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: cirquora-geoip\r\nAccept: application/octet-stream\r\nAccept-Encoding: identity\r\nConnection: close\r\n",
        url.path, url.host
    );
    if let Some(t) = etag {
        // The tag came from a server header earlier; refuse anything that could split the request.
        if !t.contains(['\r', '\n']) {
            req.push_str(&format!("If-None-Match: {t}\r\n"));
        }
    }
    req.push_str("\r\n");
    io_timeout(limits.idle, io.write_all(req.as_bytes())).await?;
    io_timeout(limits.idle, io.flush()).await?;

    // ---- status line + headers
    let mut head = Vec::new();
    loop {
        let room = (MAX_HEADER_BYTES + 1).saturating_sub(head.len()) as u64;
        let n = io_timeout(
            limits.idle,
            (&mut io).take(room).read_until(b'\n', &mut head),
        )
        .await?;
        if n == 0 {
            return Err(GeoError::Network("connection closed before headers".into()));
        }
        if head.len() > MAX_HEADER_BYTES {
            return Err(GeoError::Network("response headers too large".into()));
        }
        let last = &head[head.len() - n..];
        if last == b"\r\n" || last == b"\n" {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n").flat_map(|l| l.split('\n'));
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| GeoError::Network("malformed status line".into()))?;
    let mut content_length: Option<u64> = None;
    let mut chunked = false;
    let mut resp_etag = None;
    let mut encoded = false;
    let mut content_type = String::new();
    let mut location = None;
    let mut retry_after = None;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "content-length" => content_length = v.parse().ok(),
            "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
            "etag" => resp_etag = Some(v.to_string()),
            "content-encoding" => encoded = !v.eq_ignore_ascii_case("identity"),
            "content-type" => content_type = v.to_ascii_lowercase(),
            "location" => location = Some(v.to_string()),
            "retry-after" => retry_after = v.parse::<u64>().ok(),
            _ => {}
        }
    }
    if status == 304 {
        return Ok(Step::Done(Fetched::NotModified));
    }
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        return match location {
            Some(l) => Ok(Step::Redirect(l)),
            None => Err(GeoError::Network("redirect without a location".into())),
        };
    }
    if status != 200 {
        return Err(match retry_after {
            Some(secs) if matches!(status, 429 | 503) => GeoError::Throttled {
                status,
                retry_after: Duration::from_secs(secs.min(24 * 3600)),
            },
            _ => GeoError::Http(status),
        });
    }
    // An error page or a login wall dressed up as 200 is not a database.
    if content_type.starts_with("text/")
        || content_type.contains("html")
        || content_type.contains("json")
    {
        return Err(GeoError::Invalid(format!(
            "the server sent '{content_type}' instead of a database"
        )));
    }
    if encoded {
        return Err(GeoError::Network("unexpected content encoding".into()));
    }
    if let Some(n) = content_length {
        if n > limits.max_bytes {
            return Err(GeoError::TooLarge(limits.max_bytes));
        }
    }

    // ---- body
    let mut file = tokio::fs::File::create(dest).await?;
    let mut total: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    if chunked {
        loop {
            let mut line = String::new();
            let n = io_timeout(limits.idle, (&mut io).take(80).read_line(&mut line)).await?;
            if n == 0 || line.len() > 64 {
                return Err(GeoError::Network("bad chunk header".into()));
            }
            let size_str = line.trim().split(';').next().unwrap_or("");
            let mut remaining = u64::from_str_radix(size_str, 16)
                .map_err(|_| GeoError::Network("bad chunk size".into()))?;
            if remaining == 0 {
                break;
            }
            while remaining > 0 {
                let want = remaining.min(buf.len() as u64) as usize;
                let n = io_timeout(limits.idle, io.read(&mut buf[..want])).await?;
                if n == 0 {
                    return Err(GeoError::Network("connection closed mid-body".into()));
                }
                total += n as u64;
                if total > limits.max_bytes {
                    return Err(GeoError::TooLarge(limits.max_bytes));
                }
                file.write_all(&buf[..n]).await?;
                remaining -= n as u64;
            }
            let mut crlf = String::new();
            io_timeout(limits.idle, io.read_line(&mut crlf)).await?;
        }
    } else {
        loop {
            let n = io_timeout(limits.idle, io.read(&mut buf)).await?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > limits.max_bytes {
                return Err(GeoError::TooLarge(limits.max_bytes));
            }
            file.write_all(&buf[..n]).await?;
            if content_length.is_some_and(|c| total >= c) {
                break;
            }
        }
        if let Some(c) = content_length {
            if total != c {
                return Err(GeoError::Network(format!(
                    "truncated download ({total} of {c} bytes)"
                )));
            }
        }
    }
    file.flush().await?;
    file.sync_all().await?;
    if total == 0 {
        return Err(GeoError::Network("empty download".into()));
    }
    Ok(Step::Done(Fetched::Body {
        etag: resp_etag,
        bytes: total,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parsing() {
        let u = Url::parse("https://raw.githubusercontent.com/a/b/c.mmdb").unwrap();
        assert_eq!(
            (u.tls, u.host.as_str(), u.port, u.path.as_str()),
            (true, "raw.githubusercontent.com", 443, "/a/b/c.mmdb")
        );
        let u = Url::parse("http://127.0.0.1:8080/x").unwrap();
        assert_eq!((u.tls, u.port), (false, 8080));
        assert!(
            Url::parse("http://example.com/x").is_err(),
            "plain http to the internet is refused"
        );
        assert!(Url::parse("ftp://x/y").is_err());
        assert!(Url::parse("https://bad host/x").is_err());
    }
}
