//! HTTP CONNECT proxy with strict, smuggling-safe head parsing.

use crate::ctx::{write_timeout, Ctx};
use crate::relay::relay;
use crate::target::{ct_eq, parse_authority};
use cirquora_core::CirquoraError;
use cirquora_engine::TargetAddr;
use std::net::IpAddr;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(crate) const MAX_HEAD: usize = 8192;
const MAX_HEADERS: usize = 64;

enum Reject {
    /// Send this status then close.
    Status(u16, &'static str),
    /// Close silently.
    Close,
}

struct Parsed {
    target: TargetAddr,
    leftover: Vec<u8>,
}

async fn respond<W: AsyncWrite + Unpin>(w: &mut W, ctx: &Ctx, code: u16, extra: &str) {
    let reason = match code {
        200 => "Connection Established",
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        407 => "Proxy Authentication Required",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let msg = if code == 200 {
        format!("HTTP/1.1 200 {reason}\r\n\r\n")
    } else {
        format!("HTTP/1.1 {code} {reason}\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n")
    };
    let _ = write_timeout(w, msg.as_bytes(), ctx.handshake_timeout).await;
    let _ = w.shutdown().await;
}

pub(crate) async fn serve<S>(ctx: &Ctx, mut s: S, peer: IpAddr)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let parsed =
        match tokio::time::timeout(ctx.handshake_timeout, read_request(ctx, &mut s, peer)).await {
            Ok(Ok(p)) => p,
            Ok(Err(Reject::Status(code, extra))) => {
                ctx.handshake_failed();
                respond(&mut s, ctx, code, extra).await;
                return;
            }
            _ => {
                ctx.handshake_failed();
                return;
            }
        };
    let mut up = match ctx.open_upstream(&parsed.target).await {
        Ok(u) => u,
        Err(e) => {
            tracing::debug!(code = e.code(), "http connect failed");
            let code = match e {
                CirquoraError::Timeout(_) => 504,
                _ => 502,
            };
            let hdr = format!("X-Cirquora-Error: {}\r\n", e.code());
            respond(&mut s, ctx, code, &hdr).await;
            return;
        }
    };
    if !parsed.leftover.is_empty() {
        if up.write_all(&parsed.leftover).await.is_err() || up.flush().await.is_err() {
            return;
        }
        ctx.counters.bytes_out.fetch_add(
            parsed.leftover.len() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    if !write_timeout(
        &mut s,
        b"HTTP/1.1 200 Connection Established\r\n\r\n",
        ctx.handshake_timeout,
    )
    .await
    {
        return;
    }
    relay(
        s,
        up,
        &ctx.counters.bytes_out,
        &ctx.counters.bytes_in,
        ctx.idle_timeout,
        &ctx.cancel,
    )
    .await;
}

async fn read_request<S>(ctx: &Ctx, s: &mut S, peer: IpAddr) -> Result<Parsed, Reject>
where
    S: AsyncRead + Unpin,
{
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    let end = loop {
        if let Some(i) = find_crlfcrlf(&buf) {
            break i;
        }
        // A head of exactly MAX_HEAD bytes is legal; up to 3 bytes of its CRLFCRLF terminator may
        // already be buffered without the terminator being complete, so allow for them here
        // (otherwise acceptance would depend on how TCP segments the request).
        if buf.len() > MAX_HEAD + 3 {
            return Err(Reject::Status(431, ""));
        }
        let n = s.read(&mut tmp).await.map_err(|_| Reject::Close)?;
        if n == 0 {
            return Err(Reject::Close);
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    if end > MAX_HEAD {
        return Err(Reject::Status(431, ""));
    }
    let leftover = buf[end + 4..].to_vec();
    let head = &buf[..end];
    let bad = Reject::Status(400, "");
    // Only printable ASCII, SP and HTAB, plus CRLF line ends. No bare CR/LF, NUL, 8-bit.
    if !head
        .iter()
        .all(|&b| b == b'\r' || b == b'\n' || b == b'\t' || (0x20..0x7f).contains(&b))
    {
        return Err(bad);
    }
    let head = std::str::from_utf8(head).map_err(|_| Reject::Status(400, ""))?;
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    if first.contains(['\r', '\n']) {
        return Err(Reject::Status(400, ""));
    }
    let mut parts = first.split(' ');
    let (method, authority, version) =
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(m), Some(a), Some(v), None) if !m.is_empty() && !a.is_empty() => (m, a, v),
            _ => return Err(Reject::Status(400, "")),
        };
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(Reject::Status(400, ""));
    }

    let mut auth_hdr: Option<&str> = None;
    let mut count = 0usize;
    for line in lines {
        count += 1;
        if count > MAX_HEADERS || line.is_empty() || line.contains(['\r', '\n']) {
            return Err(Reject::Status(400, ""));
        }
        // obs-fold is forbidden (header-injection / smuggling vector).
        if line.starts_with([' ', '\t']) {
            return Err(Reject::Status(400, ""));
        }
        let (name, value) = line.split_once(':').ok_or(Reject::Status(400, ""))?;
        if name.is_empty() || !name.bytes().all(is_tchar) {
            return Err(Reject::Status(400, ""));
        }
        let name = name.to_ascii_lowercase();
        let value = value.trim_matches([' ', '\t']);
        match name.as_str() {
            "content-length" | "transfer-encoding" => return Err(Reject::Status(400, "")),
            "proxy-authorization" => {
                if auth_hdr.is_some() {
                    return Err(Reject::Status(400, ""));
                }
                auth_hdr = Some(value);
            }
            _ => {}
        }
    }

    if method != "CONNECT" {
        return Err(Reject::Status(405, "Allow: CONNECT\r\n"));
    }
    if let Some(creds) = &ctx.auth {
        let ok = auth_hdr
            .and_then(check_basic)
            .map(|(u, p)| ct_eq(&u, &creds.user) & ct_eq(&p, &creds.secret))
            .unwrap_or(false);
        if !ok {
            ctx.auth_failed(peer).await;
            return Err(Reject::Status(
                407,
                "Proxy-Authenticate: Basic realm=\"cirquora\"\r\n",
            ));
        }
    }
    if ctx.auth.is_some() {
        ctx.auth_ok(peer);
    }
    let target = parse_authority(authority).ok_or(Reject::Status(400, ""))?;
    if ctx.target_blocked(&target) {
        return Err(Reject::Status(
            403,
            "X-Cirquora-Error: target_not_allowed\r\n",
        ));
    }
    Ok(Parsed { target, leftover })
}

fn find_crlfcrlf(b: &[u8]) -> Option<usize> {
    b.windows(4).position(|w| w == b"\r\n\r\n")
}

fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn check_basic(v: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let (scheme, rest) = v.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let dec = b64_decode(rest.trim_matches(' '))?;
    let i = dec.iter().position(|&b| b == b':')?;
    Some((dec[..i].to_vec(), dec[i + 1..].to_vec()))
}

/// Strict standard-alphabet base64 with padding.
#[allow(clippy::manual_is_multiple_of)] // MSRV 1.80
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.is_empty() || b.len() % 4 != 0 || b.len() > 1024 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    let chunks = b.len() / 4;
    for (i, c) in b.chunks(4).enumerate() {
        let last = i + 1 == chunks;
        let pad = if last {
            c.iter().rev().take_while(|&&x| x == b'=').count()
        } else {
            0
        };
        if pad > 2 {
            return None;
        }
        let mut n = 0u32;
        for (j, &ch) in c.iter().enumerate() {
            n <<= 6;
            if j >= 4 - pad {
                continue;
            }
            n |= val(ch)?;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn b64() {
        assert_eq!(b64_decode("dTpw").unwrap(), b"u:p");
        assert_eq!(b64_decode("dTpwcQ==").unwrap(), b"u:pq");
        assert_eq!(b64_decode("dTpwcXI=").unwrap(), b"u:pqr");
        assert!(b64_decode("dTp").is_none());
        assert!(b64_decode("dT=w").is_none());
        assert!(b64_decode("dTp!").is_none());
    }
}
