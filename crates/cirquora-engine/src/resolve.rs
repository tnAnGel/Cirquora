//! Name validation shared by every `TorEngine::resolve` implementation.
//!
//! Resolution always happens at the Tor exit; this module only decides whether a string is an
//! acceptable thing to put on the wire, and canonicalises it. It never touches the network.

use cirquora_core::{CirquoraError, Result};
use std::net::IpAddr;

/// Longest presentation-form DNS name (RFC 1035: 255 octets on the wire = 253 characters).
pub const MAX_NAME_LEN: usize = 253;
/// Longest single label.
pub const MAX_LABEL_LEN: usize = 63;
/// Upper bound on addresses an engine hands back for one name (extra answers are dropped).
pub const MAX_RESOLVE_ANSWERS: usize = 16;
/// Upper bound on names returned by a reverse lookup.
pub const MAX_PTR_ANSWERS: usize = 8;

/// A validated, canonical resolve request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveName {
    /// Lower-case ASCII (A-label) hostname, no trailing dot.
    Host(String),
    /// The input already is an address: there is nothing to resolve (and nothing to leak).
    Ip(IpAddr),
}

fn bad(msg: impl Into<String>) -> CirquoraError {
    CirquoraError::InvalidConfig(format!("resolve: {}", msg.into()))
}

/// Validate and canonicalise `name`.
///
/// * one trailing dot is accepted and removed; empty names and empty labels are refused
/// * total length <= 253, label length 1..=63 (after IDNA conversion)
/// * non-ASCII input is converted with strict IDNA (UTS 46); the result must be pure ASCII
/// * labels must not start or end with `-`; ASCII labels may contain letters, digits, `-` and `_` (service labels); no control bytes,
///   spaces, `/`, `:` or other separators, so nothing can smuggle extra protocol syntax
/// * IP literals are returned as [`ResolveName::Ip`]
pub fn validate_name(name: &str) -> Result<ResolveName> {
    let trimmed = name.strip_suffix('.').unwrap_or(name);
    if trimmed.is_empty() {
        return Err(bad("empty name"));
    }
    // Cheap hard cap before any Unicode processing (IDNA input can be much longer than output).
    if trimmed.len() > 4 * MAX_NAME_LEN {
        return Err(bad("name too long"));
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Ok(ResolveName::Ip(ip));
    }
    let ascii: String = if trimmed.is_ascii() {
        trimmed.to_ascii_lowercase()
    } else {
        idna::domain_to_ascii_strict(trimmed)
            .map_err(|_| bad("invalid internationalised name"))?
            .to_ascii_lowercase()
    };
    if ascii.is_empty() || ascii.len() > MAX_NAME_LEN {
        return Err(bad("name length must be 1..=253"));
    }
    for label in ascii.split('.') {
        if label.is_empty() || label.len() > MAX_LABEL_LEN {
            return Err(bad("label length must be 1..=63"));
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(bad(
                "label contains characters outside letters, digits, '-' and '_'",
            ));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(bad("label must not start or end with '-'"));
        }
    }
    Ok(ResolveName::Host(ascii))
}

/// Keep at most [`MAX_RESOLVE_ANSWERS`] distinct addresses, preserving order.
pub fn bound_answers(mut v: Vec<IpAddr>) -> Vec<IpAddr> {
    let mut seen = std::collections::HashSet::new();
    v.retain(|ip| seen.insert(*ip));
    v.truncate(MAX_RESOLVE_ANSWERS);
    v
}

const UNSUPPORTED_SUFFIX: &str = " is not supported by this engine";

/// Error every engine without DNS support returns.
pub fn unsupported(what: &str) -> CirquoraError {
    CirquoraError::Engine(format!("{what}{UNSUPPORTED_SUFFIX}"))
}

/// Is `e` the "unsupported" error produced by [`unsupported`]?
pub fn is_unsupported(e: &CirquoraError) -> bool {
    matches!(e, CirquoraError::Engine(m) if m.ends_with(UNSUPPORTED_SUFFIX))
}

/// Extra exits asked before accepting "not found" from one exit. An exit's resolver can be
/// broken or filtered and then answers with a non-transient error that looks like NXDOMAIN
/// (live: ~6 of 8 lookups through German exits). Restricted exit sets get more tries.
pub fn nxdomain_confirmations(geo_applied: bool) -> usize {
    if geo_applied {
        9
    } else {
        2
    }
}

/// Final verdict after every asked exit said "not found". With a country restriction that
/// cannot be told apart from broken exit resolvers, so it is an engine (resolver) failure,
/// never NXDOMAIN: an exit problem must not look like a missing domain.
pub fn not_found_verdict(
    geo_applied: bool,
    asked: usize,
    msg: String,
) -> cirquora_core::CirquoraError {
    use cirquora_core::CirquoraError;
    if geo_applied {
        CirquoraError::Engine(format!(
            "DNS lookup failed on {asked} exits within the geo policy (exit resolver errors, may be NXDOMAIN): {msg}"
        ))
    } else {
        CirquoraError::NotFound(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(s: &str) -> String {
        match validate_name(s).unwrap() {
            ResolveName::Host(h) => h,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn canonicalises() {
        assert_eq!(host("Example.COM."), "example.com");
        assert_eq!(host("_sip._tcp.example.com"), "_sip._tcp.example.com");
        assert_eq!(host("bücher.example"), "xn--bcher-kva.example");
        assert_eq!(host("a"), "a");
    }

    #[test]
    fn ip_literals_are_not_resolved() {
        assert_eq!(
            validate_name("1.2.3.4").unwrap(),
            ResolveName::Ip("1.2.3.4".parse().unwrap())
        );
        assert_eq!(
            validate_name("::1").unwrap(),
            ResolveName::Ip("::1".parse().unwrap())
        );
    }

    #[test]
    fn rejects_bad_names() {
        let long_label = format!("{}.com", "a".repeat(64));
        let long_name = format!("{}.com", vec!["a".repeat(60); 5].join("."));
        for n in [
            "",
            ".",
            "..",
            "a..b",
            ".a",
            "a b",
            "a\r\nb",
            "a\0b",
            "a/b",
            "a:80",
            "a@b",
            "-",
            long_label.as_str(),
            long_name.as_str(),
            "\u{202e}evil.com",
            "xn--.com",
        ] {
            assert!(validate_name(n).is_err(), "{n:?} must be refused");
        }
        assert!(validate_name(&"é".repeat(2000)).is_err());
    }

    #[test]
    fn boundary_lengths() {
        let l63 = "a".repeat(63);
        assert!(validate_name(&format!("{l63}.com")).is_ok());
        // 253 chars: 3 labels of 63 + 1 of 61 + 3 dots
        let n = format!("{l63}.{l63}.{l63}.{}", "a".repeat(61));
        assert_eq!(n.len(), 253);
        assert!(validate_name(&n).is_ok());
        assert!(validate_name(&format!("{n}a")).is_err());
    }

    #[test]
    fn unsupported_is_recognised() {
        assert!(is_unsupported(&unsupported("reverse DNS")));
        assert!(!is_unsupported(&CirquoraError::Engine("x".into())));
    }

    #[test]
    fn answers_are_deduped_and_bounded() {
        let v: Vec<IpAddr> = (0..40u8)
            .map(|i| IpAddr::from([10, 0, 0, i % 30]))
            .collect();
        let b = bound_answers(v);
        assert_eq!(b.len(), MAX_RESOLVE_ANSWERS);
        assert_eq!(b[0], IpAddr::from([10, 0, 0, 0]));
    }
}
