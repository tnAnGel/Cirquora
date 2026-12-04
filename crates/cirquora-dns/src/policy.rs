//! Which names and addresses must never be sent through Tor, and how reverse names are parsed.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Why a query was answered locally instead of through Tor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// Single-label name (`printer`, `nas`): resolved by search domains on a LAN, meaningless
    /// (and identifying) at a Tor exit.
    SingleLabel,
    /// Special-use or conventional private suffix (`.local`, `.lan`, `.home.arpa`, `.internal`, ...).
    PrivateSuffix,
    /// Reverse lookup of a private/loopback/link-local address.
    PrivateReverse,
    /// `.onion`: not resolvable by DNS; applications must hand the name to the proxy.
    Onion,
    /// `.invalid` (RFC 2606): guaranteed not to exist.
    Invalid,
    /// Operator-configured extra suffix.
    Configured,
}

/// Outcome of classifying a query name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameClass {
    /// `localhost` and `*.localhost` (RFC 6761): answered locally with loopback.
    Localhost,
    /// Never sent to Tor: NXDOMAIN, reported through the hook.
    Blocked(BlockReason),
    /// Resolve through Tor.
    Tor,
}

/// Conventional private/special-use suffixes (lower-case, no dots at the ends).
const PRIVATE_SUFFIXES: &[&str] = &[
    "local",
    "lan",
    "localdomain",
    "home.arpa",
    "internal",
    "intranet",
    "corp",
    "home",
    "private",
    "localnet",
    "fritz.box",
];

fn has_suffix(name: &str, suffix: &str) -> bool {
    name == suffix
        || name
            .strip_suffix(suffix)
            .is_some_and(|rest| rest.ends_with('.'))
}

/// Classify a canonical (lower-case, no trailing dot) query name. `extra` are additional
/// operator suffixes (already lower-case, no dots at the ends).
pub fn classify_name(name: &str, extra: &[String]) -> NameClass {
    if has_suffix(name, "localhost") {
        return NameClass::Localhost;
    }
    if has_suffix(name, "onion") {
        return NameClass::Blocked(BlockReason::Onion);
    }
    if has_suffix(name, "invalid") {
        return NameClass::Blocked(BlockReason::Invalid);
    }
    if !name.contains('.') {
        return NameClass::Blocked(BlockReason::SingleLabel);
    }
    if PRIVATE_SUFFIXES.iter().any(|s| has_suffix(name, s)) {
        return NameClass::Blocked(BlockReason::PrivateSuffix);
    }
    if extra.iter().any(|s| has_suffix(name, s)) {
        return NameClass::Blocked(BlockReason::Configured);
    }
    NameClass::Tor
}

/// Addresses whose reverse lookup must stay off Tor.
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => is_private_v4(v),
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_private_v4(m);
            }
            let s = v.segments();
            // Transition mechanisms that embed an IPv4 address: judge the embedded address.
            let embedded = |hi: u16, lo: u16| {
                is_private_v4(Ipv4Addr::new(
                    (hi >> 8) as u8,
                    hi as u8,
                    (lo >> 8) as u8,
                    lo as u8,
                ))
            };
            // NAT64 64:ff9b::/96 (RFC 6052)
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] && embedded(s[6], s[7]) {
                return true;
            }
            // 6to4 2002::/16 (RFC 3056): the IPv4 address is in bits 16..48
            if s[0] == 0x2002 && embedded(s[1], s[2]) {
                return true;
            }
            // IPv4-compatible ::/96 (deprecated, RFC 4291): never a legitimate answer
            if s[..6] == [0; 6] {
                return true;
            }
            v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
                || (s[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        }
    }
}

fn is_private_v4(v: Ipv4Addr) -> bool {
    let o = v.octets();
    v.is_loopback()
        || v.is_private()
        || v.is_link_local()
        || v.is_unspecified()
        || v.is_broadcast()
        || v.is_multicast()
        || o[0] == 0
        || o[0] >= 240 // 240.0.0.0/4 reserved (also covers the broadcast address)
        // 198.18.0.0/15 (benchmarking, also the TUN's own range) is deliberately NOT filtered: the mock engine
        // and several suites answer from it.
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 IETF protocol assignments
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 CGNAT
}

/// Parse `d.c.b.a.in-addr.arpa` / 32-nibble `ip6.arpa` names (canonical form) into an address.
pub fn parse_ptr_name(name: &str) -> Option<IpAddr> {
    if let Some(rest) = name.strip_suffix(".in-addr.arpa") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() != 4 {
            return None;
        }
        let mut o = [0u8; 4];
        for (i, p) in parts.iter().rev().enumerate() {
            // Reject "01", "+1", "" and other non-canonical octets.
            if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if p.len() > 1 && p.starts_with('0') {
                return None;
            }
            o[i] = p.parse().ok()?;
        }
        return Some(IpAddr::V4(Ipv4Addr::from(o)));
    }
    if let Some(rest) = name.strip_suffix(".ip6.arpa") {
        let nibbles: Vec<&str> = rest.split('.').collect();
        if nibbles.len() != 32 || nibbles.iter().any(|n| n.len() != 1) {
            return None;
        }
        let mut b = [0u8; 16];
        for (i, n) in nibbles.iter().rev().enumerate() {
            let d = n.chars().next()?.to_digit(16)? as u8;
            b[i / 2] |= if i % 2 == 0 { d << 4 } else { d };
        }
        return Some(IpAddr::V6(Ipv6Addr::from(b)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        use BlockReason::*;
        use NameClass::*;
        for (n, c) in [
            ("example.com", Tor),
            ("localhost", Localhost),
            ("a.b.localhost", Localhost),
            ("printer", Blocked(SingleLabel)),
            ("nas.local", Blocked(PrivateSuffix)),
            ("x.home.arpa", Blocked(PrivateSuffix)),
            ("mylan.com", Tor),
            ("notlocal", Blocked(SingleLabel)),
            ("foo.notlocal", Tor),
            ("abc.onion", Blocked(Onion)),
            ("a.invalid", Blocked(Invalid)),
            ("xlocalhost.com", Tor),
        ] {
            assert_eq!(classify_name(n, &[]), c, "{n}");
        }
        assert_eq!(
            classify_name("db.corp.example", &["corp.example".into()]),
            Blocked(Configured)
        );
    }

    #[test]
    fn private_addresses() {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.5.5",
            "192.168.1.1",
            "169.254.0.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "224.0.0.1",
        ] {
            assert!(is_private_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "100.128.0.1",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_private_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn ptr_names() {
        assert_eq!(
            parse_ptr_name("4.3.2.1.in-addr.arpa"),
            Some("1.2.3.4".parse().unwrap())
        );
        for bad in [
            "3.2.1.in-addr.arpa",
            "04.3.2.1.in-addr.arpa",
            "256.3.2.1.in-addr.arpa",
            "a.3.2.1.in-addr.arpa",
            "5.4.3.2.1.in-addr.arpa",
            "example.com",
            "1.ip6.arpa",
        ] {
            assert_eq!(parse_ptr_name(bad), None, "{bad}");
        }
        let v6 = "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.ip6.arpa";
        // nibble order: first label is the LAST nibble
        assert_eq!(parse_ptr_name(v6), Some("::1".parse().unwrap()));
        let g = "b.a.9.8.7.6.5.0.4.0.0.0.3.0.0.0.2.0.0.0.1.0.0.0.0.0.0.0.1.2.3.4.ip6.arpa";
        assert_eq!(
            parse_ptr_name(g),
            Some("4321:0:1:2:3:4:567:89ab".parse().unwrap())
        );
    }
}
