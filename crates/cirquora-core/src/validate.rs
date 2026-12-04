//! Input validation. Every IPC/API/import path must go through these checks.

use crate::{CirquoraError, GroupConfig, ProxyConfig, Result};

const MAX_NAME: usize = 64;

/// Invisible and bidirectional-override/embedding/isolate characters: they make a name
/// invisible or visually reorder surrounding UI text (spoofing), and are not `is_control()`.
/// ZWNJ/ZWJ/LRM/RLM (U+200C..U+200F) stay allowed: legitimate in Persian/Indic text and emoji.
fn is_invisible_or_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

pub fn validate_name(name: &str) -> Result<()> {
    let t = name.trim();
    if t.is_empty()
        // Count the raw name: the stored value is not trimmed, so padding must not evade the cap.
        || name.chars().count() > MAX_NAME
        || name.chars().any(|c| c.is_control() || is_invisible_or_bidi(c))
    {
        return Err(CirquoraError::InvalidConfig(format!(
            "name must be 1-{MAX_NAME} printable characters"
        )));
    }
    Ok(())
}

const MAX_SECRET_REF: usize = 128;

/// Validate an id string (`[A-Za-z0-9_-]{1,64}`, not reserved). `what` names the entity in errors.
pub fn validate_id(what: &str, id: &str) -> Result<()> {
    crate::ids::check_id(id)
        .map_err(|e| CirquoraError::InvalidConfig(format!("invalid {what} id: {e}")))
}

pub fn validate_proxy(p: &ProxyConfig) -> Result<()> {
    validate_id("proxy", p.id.as_str())?;
    if let Some(g) = &p.group {
        validate_id("group", g.as_str())?;
    }
    validate_name(&p.name)?;
    if p.listen_port == 0 {
        return Err(CirquoraError::InvalidConfig(
            "listen port must be 1-65535".into(),
        ));
    }
    if p.listen_port < 1024 {
        return Err(CirquoraError::InvalidConfig(
            "privileged ports (<1024) are not allowed".into(),
        ));
    }
    let loopback = p.listen_ip.is_loopback();
    if !loopback {
        if !p.allow_external {
            return Err(CirquoraError::InvalidConfig(
                "non-loopback listen address requires explicit external access opt-in".into(),
            ));
        }
        if p.auth.is_none() {
            return Err(CirquoraError::InvalidConfig(
                "external access requires authentication".into(),
            ));
        }
        if p.listen_ip.is_unspecified() && p.auth.is_none() {
            return Err(CirquoraError::InvalidConfig(
                "wildcard bind requires authentication".into(),
            ));
        }
    }
    if let Some(r) = &p.rotation {
        r.validate()?;
    }
    if let Some(r) = &p.overrides.recovery {
        r.validate()?;
    }
    if let Some(a) = &p.auth {
        if a.username.is_empty()
            || a.username.len() > 255
            || a.secret_ref.is_empty()
            || a.secret_ref.len() > MAX_SECRET_REF
        {
            return Err(CirquoraError::InvalidConfig("invalid auth settings".into()));
        }
    }
    Ok(())
}

pub fn validate_group(g: &GroupConfig) -> Result<()> {
    validate_id("group", g.id.as_str())?;
    validate_name(&g.name)?;
    if let Some(r) = &g.defaults.rotation {
        r.validate()?;
    }
    if let Some(r) = &g.defaults.recovery {
        r.validate()?;
    }
    Ok(())
}

/// Reject duplicate listen endpoints (ip:port; wildcard conflicts with any ip on that port).
pub fn check_port_conflicts(proxies: &[ProxyConfig]) -> Result<()> {
    for (i, a) in proxies.iter().enumerate() {
        for b in &proxies[i + 1..] {
            if a.listen_port == b.listen_port
                && (a.listen_ip == b.listen_ip
                    || a.listen_ip.is_unspecified()
                    || b.listen_ip.is_unspecified())
            {
                return Err(CirquoraError::PortInUse(format!(
                    "{} and {} both use port {}",
                    a.name, b.name, a.listen_port
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ListenAuth, Protocol};
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn loopback_default_ok() {
        assert!(validate_proxy(&ProxyConfig::new("a", 9050, Protocol::Socks5)).is_ok());
    }
    #[test]
    fn external_needs_optin_and_auth() {
        let mut p = ProxyConfig::new("a", 9050, Protocol::Socks5);
        p.listen_ip = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        assert!(validate_proxy(&p).is_err());
        p.allow_external = true;
        assert!(validate_proxy(&p).is_err());
        p.auth = Some(ListenAuth {
            username: "u".into(),
            secret_ref: "k".into(),
        });
        assert!(validate_proxy(&p).is_ok());
    }
    #[test]
    fn rejects_invisible_and_bidi_names() {
        for n in ["\u{200b}", "a\u{202e}b", "\u{feff}x", "x\u{2066}"] {
            assert!(validate_name(n).is_err(), "{n:?}");
        }
        assert!(validate_name("Büro 名前").is_ok());
    }
    #[test]
    fn name_length_cap_counts_padding() {
        assert!(validate_name(&format!("{}x", " ".repeat(100))).is_err());
        assert!(validate_name(&"é".repeat(64)).is_ok());
        assert!(validate_name(&"é".repeat(65)).is_err());
    }
    #[test]
    fn rejects_bad_names_and_ports() {
        assert!(validate_proxy(&ProxyConfig::new("", 9050, Protocol::Socks5)).is_err());
        assert!(validate_proxy(&ProxyConfig::new("a\n", 9050, Protocol::Socks5)).is_err());
        assert!(validate_proxy(&ProxyConfig::new("a", 0, Protocol::Socks5)).is_err());
        assert!(validate_proxy(&ProxyConfig::new("a", 80, Protocol::Socks5)).is_err());
    }
    #[test]
    fn rejects_bad_ids_and_long_secret_ref() {
        let mut p = ProxyConfig::new("a", 9050, Protocol::Socks5);
        p.id = crate::ProxyId::from("a#g1");
        assert!(validate_proxy(&p).is_err());
        p.id = crate::ProxyId::from("geoip-update");
        assert!(validate_proxy(&p).is_err());
        p.id = crate::ProxyId::new();
        p.group = Some(crate::GroupId::from("g 1"));
        assert!(validate_proxy(&p).is_err());
        p.group = None;
        p.auth = Some(ListenAuth {
            username: "u".into(),
            secret_ref: "k".repeat(129),
        });
        assert!(validate_proxy(&p).is_err());
        let g = GroupConfig {
            id: crate::GroupId::from("../x"),
            name: "g".into(),
            defaults: Default::default(),
        };
        assert!(validate_group(&g).is_err());
    }
    #[test]
    fn detects_conflicts() {
        let a = ProxyConfig::new("a", 9050, Protocol::Socks5);
        let b = ProxyConfig::new("b", 9050, Protocol::HttpConnect);
        assert!(check_port_conflicts(&[a, b]).is_err());
    }
}
