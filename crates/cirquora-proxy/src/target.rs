//! Target-address validation shared by SOCKS5 and HTTP CONNECT.

use cirquora_engine::TargetAddr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Conservative hostname check (ASCII LDH + underscore). Never resolves anything.
pub(crate) fn valid_domain(h: &str) -> bool {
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

/// Parse `host:port` / `[v6]:port` (HTTP CONNECT authority form).
pub(crate) fn parse_authority(a: &str) -> Option<TargetAddr> {
    let (host, port) = if let Some(rest) = a.strip_prefix('[') {
        let (h, p) = rest.split_once("]:")?;
        (h, p)
    } else {
        a.rsplit_once(':')?
    };
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
    if a.starts_with('[') {
        let ip: Ipv6Addr = host.parse().ok()?;
        return Some(TargetAddr::Ip((IpAddr::V6(ip), port).into()));
    }
    if host.contains(':') {
        return None;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return Some(TargetAddr::Ip((IpAddr::V4(ip), port).into()));
    }
    valid_domain(host).then(|| TargetAddr::Domain(host.to_ascii_lowercase(), port))
}

fn blocked_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || o[0] == 0 // "this network" 0.0.0.0/8
        || (o[0] == 100 && (o[1] & 0xC0) == 64) // CGNAT 100.64.0.0/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments 192.0.0.0/24
        || (o[0] == 198 && (o[1] & 0xFE) == 18) // benchmarking 198.18.0.0/15
        || o[0] >= 240 // reserved / future use
}

fn blocked_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return blocked_v4(v4);
    }
    let s = ip.segments();
    // IPv4-compatible (::a.b.c.d, deprecated) and NAT64 well-known prefix 64:ff9b::/96.
    if s[..6] == [0, 0, 0, 0, 0, 0] {
        return blocked_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return blocked_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xFE00) == 0xFC00 // unique local fc00::/7
        || (s[0] & 0xFFC0) == 0xFE80 // link-local fe80::/10
        || (s[0] & 0xFFC0) == 0xFEC0 // deprecated site-local fec0::/10
        || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
}

/// True when the IP is loopback/private/link-local/CGNAT/unspecified/multicast/reserved
/// (including IPv4 embedded in IPv6). Defense in depth: such targets are never sent to an engine.
pub(crate) fn blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => blocked_v4(v),
        IpAddr::V6(v) => blocked_v6(v),
    }
}

/// True for names that must never be handed to an exit: `localhost`, `*.localhost`, `*.local`,
/// `*.internal`, `*.home.arpa`, and numeric-looking hosts (`2130706433`, `0x7f.1`, `127.1`)
/// that some resolvers turn into IP addresses. Real TLDs are never numeric.
pub(crate) fn blocked_domain(h: &str) -> bool {
    let h = h.strip_suffix('.').unwrap_or(h).to_ascii_lowercase();
    if h == "localhost" || h == "local" || h == "internal" {
        return true;
    }
    for suffix in [".localhost", ".local", ".internal", ".home.arpa"] {
        if h.ends_with(suffix) {
            return true;
        }
    }
    let tld = h.rsplit('.').next().unwrap_or("");
    let numeric = !tld.is_empty() && tld.bytes().all(|b| b.is_ascii_digit());
    let hex = tld
        .strip_prefix("0x")
        .is_some_and(|r| r.bytes().all(|b| b.is_ascii_hexdigit()));
    numeric || hex
}

/// Whether a request target must be refused (see [`blocked_ip`] / [`blocked_domain`]).
pub(crate) fn is_blocked(t: &TargetAddr) -> bool {
    match t {
        TargetAddr::Ip(sa) => blocked_ip(sa.ip()),
        TargetAddr::Domain(d, _) => blocked_domain(d),
    }
}

/// Constant-time equality (length leak only).
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut d = (a.len() != b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        d |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    d == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authority() {
        assert!(matches!(
            parse_authority("example.com:443"),
            Some(TargetAddr::Domain(_, 443))
        ));
        assert!(matches!(
            parse_authority("[::1]:80"),
            Some(TargetAddr::Ip(_))
        ));
        assert!(matches!(
            parse_authority("1.2.3.4:80"),
            Some(TargetAddr::Ip(_))
        ));
        for bad in [
            "example.com",
            "example.com:0",
            "example.com:99999",
            "a b:1",
            "a@b:1",
            "a/b:1",
            ":80",
            "::1:80",
            "[::1]80",
            "exa\r\nmple.com:80",
            "",
        ] {
            assert!(parse_authority(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn blocked_targets() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::7f00:1",
        ] {
            assert!(blocked_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "93.184.216.34",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(!blocked_ip(ip.parse().unwrap()), "{ip}");
        }
        for d in [
            "localhost",
            "LOCALHOST.",
            "a.localhost",
            "printer.local",
            "svc.internal",
            "2130706433",
            "0x7f.1",
            "127.1",
            "x.0x7f000001",
            "017700000001",
        ] {
            assert!(blocked_domain(d), "{d}");
        }
        for d in [
            "example.com",
            "a.example",
            "localhost.example.com",
            "x.onion",
            "a1.b2",
        ] {
            assert!(!blocked_domain(d), "{d}");
        }
    }
}
