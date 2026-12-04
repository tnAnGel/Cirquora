//! Minimal SOCKS5 client (RFC 1928 + RFC 1929 username/password) as spoken to Tor's SocksPort.
//!
//! Domains are always sent as ATYP 3 (`socks5h` semantics): the exit resolves them, this
//! process never does. The username/password pair is the per-endpoint isolation identity.

use cirquora_engine::TargetAddr;
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug)]
pub enum SocksError {
    Io(std::io::Error),
    /// Method negotiation or credential check refused.
    Auth(String),
    /// Server replied with a non-zero REP code.
    Reply(u8),
    Protocol(String),
    /// Request cannot be encoded (empty/over-long/control-char host, empty creds).
    BadRequest(String),
}

impl std::fmt::Display for SocksError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "socks io: {e}"),
            Self::Auth(m) => write!(f, "socks auth: {m}"),
            Self::Reply(c) => write!(f, "socks reply {c:#04x}: {}", reply_text(*c)),
            Self::Protocol(m) => write!(f, "socks protocol: {m}"),
            Self::BadRequest(m) => write!(f, "bad socks request: {m}"),
        }
    }
}
impl From<std::io::Error> for SocksError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// REP codes including Tor's documented extensions.
pub fn reply_text(code: u8) -> &'static str {
    match code {
        0x00 => "succeeded",
        0x01 => "general failure",
        0x02 => "not allowed (exit policy / refused by exit)",
        0x03 => "network unreachable",
        0x04 => "host unreachable (resolution failed or no route)",
        0x05 => "connection refused",
        0x06 => "TTL expired (timeout)",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        0xF0 => "onion service descriptor cannot be found",
        0xF1 => "onion service descriptor invalid",
        0xF2 => "onion service introduction failed",
        0xF3 => "onion service rendezvous failed",
        0xF4 => "onion service missing client authorization",
        0xF5 => "onion service wrong client authorization",
        0xF6 => "onion service invalid address",
        0xF7 => "onion service introduction timed out",
        _ => "unknown",
    }
}

/// Encode the CONNECT request for `target`.
pub fn encode_connect(target: &TargetAddr) -> Result<Vec<u8>, SocksError> {
    let mut v = vec![0x05, 0x01, 0x00];
    match target {
        TargetAddr::Domain(d, port) => {
            let b = d.as_bytes();
            if b.is_empty() || b.len() > 255 {
                return Err(SocksError::BadRequest(
                    "domain length must be 1..=255".into(),
                ));
            }
            if d.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(SocksError::BadRequest(
                    "domain contains control or whitespace characters".into(),
                ));
            }
            v.push(0x03);
            v.push(b.len() as u8);
            v.extend_from_slice(b);
            v.extend_from_slice(&port.to_be_bytes());
        }
        TargetAddr::Ip(SocketAddr::V4(a)) => {
            v.push(0x01);
            v.extend_from_slice(&a.ip().octets());
            v.extend_from_slice(&a.port().to_be_bytes());
        }
        TargetAddr::Ip(SocketAddr::V6(a)) => {
            v.push(0x04);
            v.extend_from_slice(&a.ip().octets());
            v.extend_from_slice(&a.port().to_be_bytes());
        }
    }
    Ok(v)
}

pub fn encode_auth(user: &str, pass: &str) -> Result<Vec<u8>, SocksError> {
    let (u, p) = (user.as_bytes(), pass.as_bytes());
    if u.is_empty() || u.len() > 255 || p.is_empty() || p.len() > 255 {
        return Err(SocksError::BadRequest(
            "username/password must be 1..=255 bytes".into(),
        ));
    }
    let mut v = vec![0x01, u.len() as u8];
    v.extend_from_slice(u);
    v.push(p.len() as u8);
    v.extend_from_slice(p);
    Ok(v)
}

/// Greeting + username/password sub-negotiation. Offers ONLY username/password: we never want
/// an unauthenticated (non-isolated) session.
async fn negotiate<S>(s: &mut S, auth: &[u8]) -> Result<(), SocksError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    s.write_all(&[0x05, 0x01, 0x02]).await?;
    let mut g = [0u8; 2];
    s.read_exact(&mut g).await?;
    if g[0] != 0x05 {
        return Err(SocksError::Protocol(format!("bad version {:#04x}", g[0])));
    }
    if g[1] != 0x02 {
        return Err(SocksError::Auth(format!(
            "server chose method {:#04x}",
            g[1]
        )));
    }
    s.write_all(auth).await?;
    let mut a = [0u8; 2];
    s.read_exact(&mut a).await?;
    if a[1] != 0x00 {
        return Err(SocksError::Auth("credentials rejected".into()));
    }
    Ok(())
}

/// Perform greeting + auth + CONNECT. On success the stream is a transparent tunnel.
pub async fn socks5_connect<S>(
    s: &mut S,
    user: &str,
    pass: &str,
    target: &TargetAddr,
) -> Result<(), SocksError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let auth = encode_auth(user, pass)?;
    let req = encode_connect(target)?;
    negotiate(s, &auth).await?;

    s.write_all(&req).await?;
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await?;
    if h[0] != 0x05 {
        return Err(SocksError::Protocol(format!("bad version {:#04x}", h[0])));
    }
    if h[1] != 0x00 {
        return Err(SocksError::Reply(h[1]));
    }
    // Consume BND.ADDR / BND.PORT so the tunnel starts at the first payload byte.
    let skip = match h[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await?;
            l[0] as usize + 2
        }
        t => return Err(SocksError::Protocol(format!("bad ATYP {t:#04x}"))),
    };
    let mut sink = vec![0u8; skip];
    s.read_exact(&mut sink).await?;
    Ok(())
}

/// Tor SOCKS extension: RESOLVE (forward lookup).
pub const CMD_RESOLVE: u8 = 0xF0;
/// Tor SOCKS extension: RESOLVE_PTR (reverse lookup).
pub const CMD_RESOLVE_PTR: u8 = 0xF1;

/// Encode a RESOLVE request: the name is sent unresolved (ATYP 3), port 0.
pub fn encode_resolve(name: &str) -> Result<Vec<u8>, SocksError> {
    let b = name.as_bytes();
    if b.is_empty() || b.len() > 253 {
        return Err(SocksError::BadRequest("name length must be 1..=253".into()));
    }
    if !b
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    {
        return Err(SocksError::BadRequest(
            "name contains characters outside letters, digits, '-', '_' and '.'".into(),
        ));
    }
    let mut v = vec![0x05, CMD_RESOLVE, 0x00, 0x03, b.len() as u8];
    v.extend_from_slice(b);
    v.extend_from_slice(&[0, 0]);
    Ok(v)
}

/// Encode a RESOLVE_PTR request for `ip`.
pub fn encode_resolve_ptr(ip: IpAddr) -> Vec<u8> {
    let mut v = vec![0x05, CMD_RESOLVE_PTR, 0x00];
    match ip {
        IpAddr::V4(a) => {
            v.push(0x01);
            v.extend_from_slice(&a.octets());
        }
        IpAddr::V6(a) => {
            v.push(0x04);
            v.extend_from_slice(&a.octets());
        }
    }
    v.extend_from_slice(&[0, 0]);
    v
}

async fn read_reply_head<S>(s: &mut S) -> Result<u8, SocksError>
where
    S: AsyncRead + Unpin,
{
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await?;
    if h[0] != 0x05 {
        return Err(SocksError::Protocol(format!("bad version {:#04x}", h[0])));
    }
    if h[1] != 0x00 {
        return Err(SocksError::Reply(h[1]));
    }
    Ok(h[3])
}

/// Forward lookup through Tor's SOCKS RESOLVE. Tor answers with ONE address (ATYP 1 or 4).
pub async fn socks5_resolve<S>(
    s: &mut S,
    user: &str,
    pass: &str,
    name: &str,
) -> Result<IpAddr, SocksError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let auth = encode_auth(user, pass)?;
    let req = encode_resolve(name)?;
    negotiate(s, &auth).await?;
    s.write_all(&req).await?;
    let atyp = read_reply_head(s).await?;
    let ip = match atyp {
        0x01 => {
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await?;
            IpAddr::from(b)
        }
        0x04 => {
            let mut b = [0u8; 16];
            s.read_exact(&mut b).await?;
            IpAddr::from(b)
        }
        t => return Err(SocksError::Protocol(format!("RESOLVE reply ATYP {t:#04x}"))),
    };
    let mut port = [0u8; 2];
    s.read_exact(&mut port).await?;
    Ok(ip)
}

/// Reverse lookup through Tor's SOCKS RESOLVE_PTR. The answer is a domain name (ATYP 3).
pub async fn socks5_resolve_ptr<S>(
    s: &mut S,
    user: &str,
    pass: &str,
    ip: IpAddr,
) -> Result<String, SocksError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let auth = encode_auth(user, pass)?;
    let req = encode_resolve_ptr(ip);
    negotiate(s, &auth).await?;
    s.write_all(&req).await?;
    let atyp = read_reply_head(s).await?;
    if atyp != 0x03 {
        return Err(SocksError::Protocol(format!(
            "RESOLVE_PTR reply ATYP {atyp:#04x}"
        )));
    }
    let mut l = [0u8; 1];
    s.read_exact(&mut l).await?;
    let mut name = vec![0u8; l[0] as usize];
    s.read_exact(&mut name).await?;
    let mut port = [0u8; 2];
    s.read_exact(&mut port).await?;
    let name = String::from_utf8(name)
        .map_err(|_| SocksError::Protocol("PTR answer is not UTF-8".into()))?;
    if name.is_empty()
        || name.len() > 253
        || name.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(SocksError::Protocol(
            "PTR answer is not a valid name".into(),
        ));
    }
    Ok(name)
}

/// Refuse targets that must never be reached through an exit (loopback, private, ...).
pub fn is_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.octets()[0] == 0
        }
        IpAddr::V6(v) => {
            v.is_loopback()
                || v.is_unspecified()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[test]
    fn domain_is_sent_unresolved() {
        let r = encode_connect(&TargetAddr::Domain("example.com".into(), 443)).unwrap();
        assert_eq!(&r[..4], &[5, 1, 0, 3]);
        assert_eq!(r[4] as usize, "example.com".len());
        assert_eq!(&r[5..16], b"example.com");
        assert_eq!(&r[16..], &443u16.to_be_bytes());
    }

    #[test]
    fn ip_targets() {
        let r = encode_connect(&TargetAddr::Ip("1.2.3.4:80".parse().unwrap())).unwrap();
        assert_eq!(r, vec![5, 1, 0, 1, 1, 2, 3, 4, 0, 80]);
        let r = encode_connect(&TargetAddr::Ip("[::1]:80".parse().unwrap())).unwrap();
        assert_eq!(r[3], 4);
        assert_eq!(r.len(), 4 + 16 + 2);
    }

    #[test]
    fn bad_domains_rejected() {
        for d in ["", &"a".repeat(256), "a b", "a\r\nb", "a\0b"] {
            assert!(
                encode_connect(&TargetAddr::Domain(d.into(), 80)).is_err(),
                "{d:?}"
            );
        }
        assert!(encode_connect(&TargetAddr::Domain("a".repeat(255), 80)).is_ok());
    }

    #[test]
    fn auth_encoding_and_limits() {
        assert_eq!(
            encode_auth("ab", "c").unwrap(),
            vec![1, 2, b'a', b'b', 1, b'c']
        );
        assert!(encode_auth("", "c").is_err());
        assert!(encode_auth("a", &"p".repeat(256)).is_err());
    }

    async fn server(
        mut s: tokio::io::DuplexStream,
        rep: u8,
        bnd_atyp: u8,
    ) -> (String, String, Vec<u8>) {
        let mut g = [0u8; 3];
        s.read_exact(&mut g).await.unwrap();
        assert_eq!(g, [5, 1, 2]);
        s.write_all(&[5, 2]).await.unwrap();
        let mut h = [0u8; 2];
        s.read_exact(&mut h).await.unwrap();
        let mut u = vec![0u8; h[1] as usize];
        s.read_exact(&mut u).await.unwrap();
        let mut pl = [0u8; 1];
        s.read_exact(&mut pl).await.unwrap();
        let mut p = vec![0u8; pl[0] as usize];
        s.read_exact(&mut p).await.unwrap();
        s.write_all(&[1, 0]).await.unwrap();
        let mut req = vec![0u8; 5];
        s.read_exact(&mut req).await.unwrap();
        let mut rest = vec![0u8; req[4] as usize + 2];
        s.read_exact(&mut rest).await.unwrap();
        req.extend(rest);
        let mut reply = vec![5, rep, 0, bnd_atyp];
        match bnd_atyp {
            1 => reply.extend([0; 6]),
            4 => reply.extend([0; 18]),
            3 => reply.extend([3, b'a', b'b', b'c', 0, 0]),
            _ => {}
        }
        s.write_all(&reply).await.unwrap();
        s.write_all(b"PAYLOAD").await.unwrap();
        (
            String::from_utf8(u).unwrap(),
            String::from_utf8(p).unwrap(),
            req,
        )
    }

    #[tokio::test]
    async fn full_handshake_leaves_clean_tunnel() {
        for atyp in [1u8, 3, 4] {
            let (mut c, s) = duplex(4096);
            let srv = tokio::spawn(server(s, 0, atyp));
            socks5_connect(&mut c, "user", "pw", &TargetAddr::Domain("a.b".into(), 80))
                .await
                .unwrap();
            let mut buf = [0u8; 7];
            c.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"PAYLOAD", "atyp {atyp}");
            let (u, p, req) = srv.await.unwrap();
            assert_eq!((u.as_str(), p.as_str()), ("user", "pw"));
            assert_eq!(&req[..4], &[5, 1, 0, 3]);
        }
    }

    #[tokio::test]
    async fn reply_codes_surface() {
        for code in [1u8, 2, 4, 5, 6, 0xF0] {
            let (mut c, s) = duplex(4096);
            tokio::spawn(server(s, code, 1));
            let e = socks5_connect(&mut c, "u", "p", &TargetAddr::Domain("a.b".into(), 80))
                .await
                .unwrap_err();
            assert!(matches!(e, SocksError::Reply(x) if x == code));
        }
    }

    #[tokio::test]
    async fn server_without_auth_method_refused() {
        let (mut c, mut s) = duplex(64);
        tokio::spawn(async move {
            let mut b = [0u8; 3];
            s.read_exact(&mut b).await.unwrap();
            s.write_all(&[5, 0]).await.unwrap(); // "no auth": we must not accept that
        });
        let e = socks5_connect(&mut c, "u", "p", &TargetAddr::Domain("a.b".into(), 80))
            .await
            .unwrap_err();
        assert!(matches!(e, SocksError::Auth(_)));
    }

    #[test]
    fn resolve_encoding() {
        let r = encode_resolve("example.com").unwrap();
        assert_eq!(&r[..5], &[5, 0xF0, 0, 3, 11]);
        assert_eq!(&r[5..16], b"example.com");
        assert_eq!(&r[16..], &[0, 0]);
        for bad in ["", "a b", "a\r\nb", "a/b", &"a".repeat(254)] {
            assert!(encode_resolve(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            encode_resolve_ptr("1.2.3.4".parse().unwrap()),
            vec![5, 0xF1, 0, 1, 1, 2, 3, 4, 0, 0]
        );
        assert_eq!(encode_resolve_ptr("::1".parse().unwrap()).len(), 4 + 16 + 2);
    }

    async fn resolve_server(mut s: tokio::io::DuplexStream, reply: Vec<u8>) -> Vec<u8> {
        let mut g = [0u8; 3];
        s.read_exact(&mut g).await.unwrap();
        s.write_all(&[5, 2]).await.unwrap();
        let mut h = [0u8; 2];
        s.read_exact(&mut h).await.unwrap();
        let mut rest = vec![0u8; h[1] as usize + 1];
        s.read_exact(&mut rest).await.unwrap();
        let mut pl = vec![0u8; *rest.last().unwrap() as usize];
        s.read_exact(&mut pl).await.unwrap();
        s.write_all(&[1, 0]).await.unwrap();
        let mut req = vec![0u8; 4];
        s.read_exact(&mut req).await.unwrap();
        let more = match req[3] {
            3 => {
                let mut l = [0u8; 1];
                s.read_exact(&mut l).await.unwrap();
                req.push(l[0]);
                l[0] as usize + 2
            }
            1 => 6,
            _ => 18,
        };
        let mut m = vec![0u8; more];
        s.read_exact(&mut m).await.unwrap();
        req.extend(m);
        s.write_all(&reply).await.unwrap();
        req
    }

    #[tokio::test]
    async fn resolve_roundtrip_and_errors() {
        let (mut c, s) = duplex(4096);
        let srv = tokio::spawn(resolve_server(s, vec![5, 0, 0, 1, 93, 184, 216, 34, 0, 0]));
        let ip = socks5_resolve(&mut c, "u", "p", "example.com")
            .await
            .unwrap();
        assert_eq!(ip, "93.184.216.34".parse::<IpAddr>().unwrap());
        assert_eq!(srv.await.unwrap()[1], 0xF0);

        let mut v6 = vec![5, 0, 0, 4];
        v6.extend(
            "2001:db8::1"
                .parse::<std::net::Ipv6Addr>()
                .unwrap()
                .octets(),
        );
        v6.extend([0, 0]);
        let (mut c, s) = duplex(4096);
        tokio::spawn(resolve_server(s, v6));
        assert_eq!(
            socks5_resolve(&mut c, "u", "p", "a.b").await.unwrap(),
            "2001:db8::1".parse::<IpAddr>().unwrap()
        );

        let (mut c, s) = duplex(4096);
        tokio::spawn(resolve_server(s, vec![5, 4, 0, 1, 0, 0, 0, 0, 0, 0]));
        assert!(matches!(
            socks5_resolve(&mut c, "u", "p", "a.b").await,
            Err(SocksError::Reply(4))
        ));

        // A domain-typed answer to a forward RESOLVE is a protocol violation.
        let (mut c, s) = duplex(4096);
        tokio::spawn(resolve_server(s, vec![5, 0, 0, 3, 1, b'x', 0, 0]));
        assert!(matches!(
            socks5_resolve(&mut c, "u", "p", "a.b").await,
            Err(SocksError::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn resolve_ptr_roundtrip() {
        let (mut c, s) = duplex(4096);
        let srv = tokio::spawn(resolve_server(
            s,
            vec![5, 0, 0, 3, 3, b'a', b'.', b'b', 0, 0],
        ));
        let n = socks5_resolve_ptr(&mut c, "u", "p", "1.2.3.4".parse().unwrap())
            .await
            .unwrap();
        assert_eq!(n, "a.b");
        assert_eq!(srv.await.unwrap()[1], 0xF1);
        let (mut c, s) = duplex(4096);
        tokio::spawn(resolve_server(s, vec![5, 0, 0, 3, 2, b'a', b' ', 0, 0]));
        assert!(
            socks5_resolve_ptr(&mut c, "u", "p", "1.2.3.4".parse().unwrap())
                .await
                .is_err()
        );
    }

    #[test]
    fn local_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "169.254.1.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(is_local_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "2606:4700::1111"] {
            assert!(!is_local_ip(ip.parse().unwrap()), "{ip}");
        }
    }
}
