//! SOCKS5 (RFC 1928) CONNECT with optional username/password (RFC 1929).

use crate::ctx::{write_timeout, Ctx};
use crate::relay::relay;
use crate::target::{ct_eq, valid_domain};
use cirquora_core::CirquoraError;
use cirquora_engine::TargetAddr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

const REP_OK: u8 = 0x00;
const REP_GENERAL: u8 = 0x01;
const REP_NOT_ALLOWED: u8 = 0x02;
const REP_NET_UNREACH: u8 = 0x03;
const REP_HOST_UNREACH: u8 = 0x04;
const REP_REFUSED: u8 = 0x05;
const REP_TTL: u8 = 0x06;
const REP_CMD: u8 = 0x07;
const REP_ATYP: u8 = 0x08;

fn reply(code: u8) -> [u8; 10] {
    [5, code, 0, 1, 0, 0, 0, 0, 0, 0]
}

/// Map an engine error to a SOCKS5 reply code. Never reports success on failure.
fn map_error(e: &CirquoraError, strict: bool) -> u8 {
    match e {
        // Policy cannot be satisfied: strict -> "not allowed by ruleset", otherwise unreachable.
        CirquoraError::NoExitForPolicy(_) if strict => REP_NOT_ALLOWED,
        CirquoraError::NoExitForPolicy(_) => REP_HOST_UNREACH,
        CirquoraError::Timeout(_) => REP_TTL,
        CirquoraError::Cancelled => REP_GENERAL,
        CirquoraError::Io(m) => {
            let m = m.to_ascii_lowercase();
            if m.contains("refused") {
                REP_REFUSED
            } else if m.contains("network is unreachable") {
                REP_NET_UNREACH
            } else if m.contains("unreachable") {
                REP_HOST_UNREACH
            } else {
                REP_GENERAL
            }
        }
        _ => REP_GENERAL,
    }
}

pub(crate) async fn serve<S>(ctx: &Ctx, mut s: S, peer: IpAddr)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let target =
        match tokio::time::timeout(ctx.handshake_timeout, negotiate(ctx, &mut s, peer)).await {
            Ok(Some(t)) => t,
            _ => {
                ctx.handshake_failed();
                return;
            }
        };
    if ctx.target_blocked(&target) {
        let _ = write_timeout(&mut s, &reply(REP_NOT_ALLOWED), ctx.handshake_timeout).await;
        return;
    }
    // The client must wait for our reply (RFC 1928), so while dialing it should be silent. Watch
    // the socket: EOF/error (or pipelined data, a protocol violation) aborts the dial, which drops
    // the engine connect future and releases the connection permit instead of holding it for up
    // to the connect timeout on behalf of a client that is already gone.
    let dial = async {
        let mut probe = [0u8; 1];
        tokio::select! {
            r = ctx.open_upstream(&target) => Some(r),
            _ = s.read(&mut probe) => None,
        }
    };
    let Some(dialed) = dial.await else {
        tracing::debug!("socks5 client closed during upstream dial; cancelled");
        return;
    };
    match dialed {
        Ok(up) => {
            if !write_timeout(&mut s, &reply(REP_OK), ctx.handshake_timeout).await {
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
        Err(e) => {
            tracing::debug!(code = e.code(), "socks5 connect failed");
            let _ = write_timeout(
                &mut s,
                &reply(map_error(&e, ctx.strict_geo())),
                ctx.handshake_timeout,
            )
            .await;
        }
    }
}

/// Greeting + auth + request. Writes failure replies itself; `None` = close connection.
async fn negotiate<S>(ctx: &Ctx, s: &mut S, peer: IpAddr) -> Option<TargetAddr>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let wt = ctx.handshake_timeout;
    let mut h = [0u8; 2];
    s.read_exact(&mut h).await.ok()?;
    if h[0] != 5 {
        return None;
    }
    let mut methods = vec![0u8; h[1] as usize];
    s.read_exact(&mut methods).await.ok()?;
    let want = if ctx.auth.is_some() { 0x02 } else { 0x00 };
    if !methods.contains(&want) {
        let _ = write_timeout(s, &[5, 0xFF], wt).await;
        return None;
    }
    if !write_timeout(s, &[5, want], wt).await {
        return None;
    }

    if let Some(creds) = &ctx.auth {
        let mut ver = [0u8; 2];
        s.read_exact(&mut ver).await.ok()?;
        if ver[0] != 1 {
            return None;
        }
        let mut user = vec![0u8; ver[1] as usize];
        s.read_exact(&mut user).await.ok()?;
        let mut plen = [0u8; 1];
        s.read_exact(&mut plen).await.ok()?;
        let mut pass = vec![0u8; plen[0] as usize];
        s.read_exact(&mut pass).await.ok()?;
        // Evaluate both comparisons unconditionally.
        let ok = ct_eq(&user, &creds.user) & ct_eq(&pass, &creds.secret);
        if !ok {
            ctx.auth_failed(peer).await;
            let _ = write_timeout(s, &[1, 1], wt).await;
            return None;
        }
        ctx.auth_ok(peer);
        if !write_timeout(s, &[1, 0], wt).await {
            return None;
        }
    }

    let mut r = [0u8; 4];
    s.read_exact(&mut r).await.ok()?;
    if r[0] != 5 {
        return None;
    }
    if r[1] != 1 {
        let _ = write_timeout(s, &reply(REP_CMD), wt).await;
        return None;
    }
    if r[2] != 0 {
        let _ = write_timeout(s, &reply(REP_GENERAL), wt).await;
        return None;
    }
    enum Host {
        Ip(std::net::IpAddr),
        Name(String),
    }
    let host = match r[3] {
        1 => {
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.ok()?;
            Host::Ip(Ipv4Addr::from(b).into())
        }
        4 => {
            let mut b = [0u8; 16];
            s.read_exact(&mut b).await.ok()?;
            Host::Ip(Ipv6Addr::from(b).into())
        }
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await.ok()?;
            let mut b = vec![0u8; l[0] as usize];
            s.read_exact(&mut b).await.ok()?;
            match String::from_utf8(b) {
                Ok(n) if valid_domain(&n) => Host::Name(n.to_ascii_lowercase()),
                _ => {
                    let _ = write_timeout(s, &reply(REP_GENERAL), wt).await;
                    return None;
                }
            }
        }
        _ => {
            let _ = write_timeout(s, &reply(REP_ATYP), wt).await;
            return None;
        }
    };
    let mut p = [0u8; 2];
    s.read_exact(&mut p).await.ok()?;
    let port = u16::from_be_bytes(p);
    if port == 0 {
        let _ = write_timeout(s, &reply(REP_GENERAL), wt).await;
        return None;
    }
    Some(match host {
        Host::Ip(ip) => TargetAddr::Ip((ip, port).into()),
        Host::Name(n) => TargetAddr::Domain(n, port),
    })
}
