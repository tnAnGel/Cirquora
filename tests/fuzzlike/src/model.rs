//! Independent reference models of the SOCKS5 and HTTP CONNECT request grammars, written from
//! the RFCs (1928/1929, 7231 subset) and the documented strictness policy, not copied control
//! flow. A model verdict is compared with what the real server does on the wire.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const USER: &str = "user";
pub const PASS: &str = "pw";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Clearly public: the server MUST forward.
    Public,
    /// Clearly non-public: the server MUST refuse.
    Blocked,
    /// Ambiguous: either outcome accepted (one-sided checks only).
    Maybe,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Reject,
    Accept {
        host: String,
        port: u16,
        class: Class,
        /// Bytes of `data` consumed by the handshake; the rest is early tunnel data.
        consumed: usize,
    },
}

pub fn valid_domain(h: &str) -> bool {
    let h = h.strip_suffix('.').unwrap_or(h);
    if h.is_empty() || h.len() > 253 {
        return false;
    }
    h.split('.').all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

pub fn class_v4(ip: Ipv4Addr) -> Class {
    let o = ip.octets();
    let blocked = o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 100 && (64..128).contains(&o[1]))
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (16..32).contains(&o[1]))
        || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 224;
    if blocked {
        Class::Blocked
    } else {
        Class::Public
    }
}

pub fn class_v6(ip: Ipv6Addr) -> Class {
    let s = ip.segments();
    // Embedded-IPv4 forms follow the v4 verdict.
    if s[..5] == [0; 5] && s[5] == 0xffff {
        return class_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    if s[..6] == [0; 6] {
        return class_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return class_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    if (s[0] & 0xff00) == 0xff00        // multicast
        || (s[0] & 0xfe00) == 0xfc00    // ULA
        || (s[0] & 0xffc0) == 0xfe80    // link-local
        || (s[0] & 0xffc0) == 0xfec0    // site-local
        || (s[0] == 0x2001 && s[1] == 0x0db8)
    {
        return Class::Blocked;
    }
    // Plain global unicast 2000::/3 outside special-purpose space is clearly public.
    if (s[0] & 0xe000) == 0x2000 && s[0] != 0x2001 && s[0] != 0x2002 && s[0] != 0x3fff {
        return Class::Public;
    }
    Class::Maybe
}

pub fn class_domain(h: &str) -> Class {
    let h = h.strip_suffix('.').unwrap_or(h).to_ascii_lowercase();
    if h == "localhost" || h == "local" || h == "internal" {
        return Class::Blocked;
    }
    for suf in [".localhost", ".local", ".internal", ".home.arpa"] {
        if h.ends_with(suf) {
            return Class::Blocked;
        }
    }
    let tld = h.rsplit('.').next().unwrap_or("");
    let numeric = !tld.is_empty() && tld.bytes().all(|b| b.is_ascii_digit());
    let hex = tld
        .strip_prefix("0x")
        .is_some_and(|r| r.bytes().all(|b| b.is_ascii_hexdigit()));
    if numeric || hex {
        return Class::Blocked;
    }
    // A TLD with a letter that is not hex-numeric-looking is a real-name host. Names whose
    // TLD merely starts with "0x" are left ambiguous.
    if tld.bytes().any(|b| b.is_ascii_alphabetic()) && !tld.starts_with("0x") {
        Class::Public
    } else {
        Class::Maybe
    }
}

// ------------------------------------------------------------------ SOCKS5

struct Cur<'a> {
    d: &'a [u8],
    i: usize,
}
impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.i..self.i.checked_add(n)?)?;
        self.i += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
}

/// Reference verdict for a complete client byte stream (client then half-closes).
pub fn socks5(data: &[u8], auth: bool) -> Verdict {
    socks5_inner(data, auth).unwrap_or(Verdict::Reject)
}

fn socks5_inner(data: &[u8], auth: bool) -> Option<Verdict> {
    let mut c = Cur { d: data, i: 0 };
    if c.u8()? != 5 {
        return None;
    }
    let n = c.u8()? as usize;
    let methods = c.take(n)?;
    let want = if auth { 2 } else { 0 };
    if !methods.contains(&want) {
        return None;
    }
    if auth {
        if c.u8()? != 1 {
            return None;
        }
        let ul = c.u8()? as usize;
        let user = c.take(ul)?;
        let pl = c.u8()? as usize;
        let pass = c.take(pl)?;
        if user != USER.as_bytes() || pass != PASS.as_bytes() {
            return None;
        }
    }
    let (ver, cmd, rsv, atyp) = (c.u8()?, c.u8()?, c.u8()?, c.u8()?);
    if ver != 5 || cmd != 1 || rsv != 0 {
        return None;
    }
    let (host, class) = match atyp {
        1 => {
            let b = c.take(4)?;
            let ip = Ipv4Addr::new(b[0], b[1], b[2], b[3]);
            (ip.to_string(), class_v4(ip))
        }
        4 => {
            let b: [u8; 16] = c.take(16)?.try_into().ok()?;
            let ip = Ipv6Addr::from(b);
            (ip.to_string(), class_v6(ip))
        }
        3 => {
            let l = c.u8()? as usize;
            let b = c.take(l)?;
            let s = std::str::from_utf8(b).ok()?;
            if !valid_domain(s) {
                return None;
            }
            (s.to_ascii_lowercase(), class_domain(s))
        }
        _ => return None,
    };
    let p = c.take(2)?;
    let port = u16::from_be_bytes([p[0], p[1]]);
    if port == 0 {
        return None;
    }
    Some(Verdict::Accept {
        host,
        port,
        class,
        consumed: c.i,
    })
}

// ------------------------------------------------------------------ HTTP CONNECT

pub const MAX_HEAD: usize = 8192;

fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

pub fn b64_std(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.is_empty() || b.len() % 4 != 0 || b.len() > 1024 {
        return None;
    }
    let v = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a') as u32 + 26),
            b'0'..=b'9' => Some((c - b'0') as u32 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = vec![];
    let nq = b.len() / 4;
    for (qi, q) in b.chunks(4).enumerate() {
        let pad = q.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && qi + 1 != nq) {
            return None;
        }
        let mut acc = 0u32;
        for (k, ch) in q.iter().enumerate() {
            acc <<= 6;
            if k < 4 - pad {
                acc |= v(*ch)?;
            }
        }
        out.push((acc >> 16) as u8);
        if pad < 2 {
            out.push((acc >> 8) as u8);
        }
        if pad < 1 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

fn authority(a: &str) -> Option<(String, u16, Class)> {
    let (host, port, bracket) = if let Some(rest) = a.strip_prefix('[') {
        let (h, p) = rest.split_once("]:")?;
        (h, p, true)
    } else {
        let (h, p) = a.rsplit_once(':')?;
        (h, p, false)
    };
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
    if bracket {
        let ip: Ipv6Addr = host.parse().ok()?;
        return Some((ip.to_string(), port, class_v6(ip)));
    }
    if host.contains(':') {
        return None;
    }
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Some((ip.to_string(), port, class_v4(ip)));
    }
    if valid_domain(host) {
        return Some((host.to_ascii_lowercase(), port, class_domain(host)));
    }
    None
}

/// Reference verdict for an HTTP CONNECT request stream.
pub fn http_connect(data: &[u8], auth: bool) -> Verdict {
    http_inner(data, auth).unwrap_or(Verdict::Reject)
}

fn http_inner(data: &[u8], auth: bool) -> Option<Verdict> {
    let end = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    if end > MAX_HEAD {
        return None;
    }
    let head = &data[..end];
    if !head
        .iter()
        .all(|&b| matches!(b, b'\r' | b'\n' | b'\t') || (0x20..0x7f).contains(&b))
    {
        return None;
    }
    let head = std::str::from_utf8(head).ok()?;
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    if first.contains(['\r', '\n']) {
        return None;
    }
    let f: Vec<&str> = first.split(' ').collect();
    if f.len() != 3 || f[0].is_empty() || f[1].is_empty() {
        return None;
    }
    if f[2] != "HTTP/1.1" && f[2] != "HTTP/1.0" {
        return None;
    }
    let mut pa: Option<&str> = None;
    let mut count = 0;
    for l in lines {
        count += 1;
        if count > 64 || l.is_empty() || l.contains(['\r', '\n']) || l.starts_with([' ', '\t']) {
            return None;
        }
        let (name, value) = l.split_once(':')?;
        if name.is_empty() || !name.bytes().all(is_tchar) {
            return None;
        }
        let name = name.to_ascii_lowercase();
        let value = value.trim_matches([' ', '\t']);
        match name.as_str() {
            "content-length" | "transfer-encoding" => return None,
            "proxy-authorization" => {
                if pa.is_some() {
                    return None;
                }
                pa = Some(value);
            }
            _ => {}
        }
    }
    if f[0] != "CONNECT" {
        return None;
    }
    if auth {
        let v = pa?;
        let (scheme, rest) = v.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("basic") {
            return None;
        }
        let dec = b64_std(rest.trim_matches(' '))?;
        let i = dec.iter().position(|&b| b == b':')?;
        if &dec[..i] != USER.as_bytes() || &dec[i + 1..] != PASS.as_bytes() {
            return None;
        }
    }
    let (host, port, class) = authority(f[1])?;
    Some(Verdict::Accept {
        host,
        port,
        class,
        consumed: end + 4,
    })
}

#[allow(dead_code)]
pub fn is_ip(h: &str) -> bool {
    h.parse::<IpAddr>().is_ok()
}
