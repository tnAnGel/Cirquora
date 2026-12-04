//! Strict validation of every field that reaches a backend. Backends run tools with argument
//! arrays (never a shell), but some (nft/pf) are fed a *script* on stdin, so every value that is
//! interpolated into a script is restricted to a tiny safe alphabet here.

use crate::cidr::{permitted_lan_supersets, Cidr};
use crate::error::{NetdError, Result};
use crate::proto::*;
use cirquora_core::Ipv6Policy;
use std::net::IpAddr;

fn bad<T>(m: impl Into<String>) -> Result<T> {
    Err(NetdError::Invalid(m.into()))
}

/// Interface names: `[A-Za-z][A-Za-z0-9_.-]{0,14}` (Linux IFNAMSIZ-1 = 15; macOS `utunN`; Windows
/// adapter names Cirquora creates itself).
pub fn validate_ifname(n: &str) -> Result<()> {
    let b = n.as_bytes();
    if b.is_empty() || b.len() > 15 {
        return bad("interface name must be 1-15 characters");
    }
    if !b[0].is_ascii_alphabetic() {
        return bad("interface name must start with a letter");
    }
    if !b
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
    {
        return bad("interface name has characters outside [A-Za-z0-9_.-]");
    }
    Ok(())
}

/// Interface-name rule of a specific backend, on top of [`validate_ifname`]. macOS names its utun devices
/// itself, so the plan must name an existing/creatable `utun<N>`; the bare name `utun` is an interface GROUP in
/// pf and would permit every utun device on the machine (other VPNs included), so it is refused.
pub fn validate_tun_name_for(backend: &str, n: &str) -> Result<()> {
    validate_ifname(n)?;
    if backend == "linux" && !n.starts_with(crate::linux::netcfg::TUN_PREFIX) {
        return bad(format!(
            "linux: tun_name must start with `{}` (the helper only ever creates and deletes interfaces of that family), got {n:?}",
            crate::linux::netcfg::TUN_PREFIX
        ));
    }
    if backend == "macos" {
        if n == "utun" {
            return bad(
                "macos: tun_name `utun` without a unit is a pf interface group (it would permit every utun \
                 device, other VPNs included); name the unit: utun<N>",
            );
        }
        let ok = n.strip_prefix("utun").is_some_and(|u| {
            !u.is_empty() && u.len() <= 5 && u.bytes().all(|b| b.is_ascii_digit())
        });
        if !ok {
            return bad(format!(
                "macos: tun_name must be utun<N> (e.g. utun9), got {n:?}"
            ));
        }
    }
    Ok(())
}

/// Absolute path without NUL/control characters, `..` components and quotes; at most 512 bytes.
pub fn validate_abs_path(p: &str, what: &str) -> Result<()> {
    if p.is_empty() || p.len() > 512 {
        return bad(format!("{what}: length must be 1-512"));
    }
    if p.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '"' | '\'' | '`' | '$' | ';' | '|' | '&' | '<' | '>' | '*' | '?'
            )
    }) {
        return bad(format!("{what}: forbidden character"));
    }
    let unix_abs = p.starts_with('/');
    let b = p.as_bytes();
    let win_abs = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    if !unix_abs && !win_abs {
        return bad(format!("{what}: must be an absolute path"));
    }
    if p.split(['/', '\\']).any(|c| c == "..") {
        return bad(format!("{what}: '..' is not allowed"));
    }
    Ok(())
}

pub fn validate_app_id(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 128
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    {
        return bad("app_id must be 1-128 characters of [A-Za-z0-9._-]");
    }
    Ok(())
}

pub fn validate_relay(r: &RelayAddr) -> Result<()> {
    if r.port == 0 {
        return bad("relay port must not be 0");
    }
    let ok = match r.ip {
        IpAddr::V4(a) => {
            !(a.is_unspecified() || a.is_loopback() || a.is_multicast() || a.is_broadcast())
        }
        IpAddr::V6(a) => !(a.is_unspecified() || a.is_loopback() || a.is_multicast()),
    };
    if !ok {
        return bad(format!("relay address {} is not a unicast address", r.ip));
    }
    Ok(())
}

pub fn validate_relays(rs: &[RelayAddr]) -> Result<()> {
    if rs.len() > MAX_RELAYS {
        return bad(format!("at most {MAX_RELAYS} relays"));
    }
    rs.iter().try_for_each(validate_relay)
}

pub fn validate_lan(exempt: bool, ranges: &[Cidr]) -> Result<()> {
    if ranges.len() > MAX_LAN_RANGES {
        return bad(format!("at most {MAX_LAN_RANGES} lan ranges"));
    }
    if !exempt {
        if !ranges.is_empty() {
            return bad("lan_ranges must be empty when lan_exempt is false");
        }
        return Ok(());
    }
    if ranges.is_empty() {
        return bad("lan_exempt requires lan_ranges (use default_lan_ranges())");
    }
    let allowed = permitted_lan_supersets();
    for r in ranges {
        if !allowed.iter().any(|a| r.is_subnet_of(a)) {
            return bad(format!(
                "lan range {r} is not inside the private/link-local/multicast ranges"
            ));
        }
    }
    Ok(())
}

pub fn validate_identity(i: &ProcessIdentity) -> Result<()> {
    if let Some(p) = &i.pid_file {
        validate_abs_path(p, "pid_file")?;
    }
    if let Some(p) = &i.app_path {
        validate_abs_path(p, "app_path")?;
    }
    if let Some(a) = &i.app_id {
        validate_app_id(a)?;
    }
    Ok(())
}

impl ProtectionPlan {
    pub fn validate(&self) -> Result<()> {
        validate_ifname(&self.tun_name)?;
        validate_lan(self.lan_exempt, &self.lan_ranges)?;
        validate_relays(&self.relay_allowlist)?;
        validate_identity(&self.identity)
    }
}

impl NetPlan {
    pub fn validate(&self) -> Result<()> {
        validate_ifname(&self.tun_name)?;
        if !self.tun_addr_v4.is_v4() {
            return bad("tun_addr_v4 must be an IPv4 CIDR");
        }
        if !(8..=30).contains(&self.tun_addr_v4.prefix()) {
            return bad("tun_addr_v4 prefix must be 8-30");
        }
        if let IpAddr::V4(a) = self.tun_addr_v4.addr() {
            if a.is_unspecified() || a.is_loopback() || a.is_multicast() || a.is_broadcast() {
                return bad("tun_addr_v4 is not a usable unicast address");
            }
        }
        match (&self.tun_addr_v6, self.ipv6) {
            (Some(c), _) => {
                if c.is_v4() || !(48..=126).contains(&c.prefix()) {
                    return bad("tun_addr_v6 must be an IPv6 CIDR with prefix 48-126");
                }
                if let IpAddr::V6(a) = c.addr() {
                    if a.is_unspecified() || a.is_loopback() || a.is_multicast() {
                        return bad("tun_addr_v6 is not a usable unicast address");
                    }
                }
            }
            (None, Ipv6Policy::Route) => return bad("ipv6 route requires tun_addr_v6"),
            (None, Ipv6Policy::Block) => {}
        }
        if !(1280..=9000).contains(&self.mtu) {
            return bad("mtu must be 1280-9000");
        }
        match (self.dns_redirect, self.dns_server) {
            (true, None) => return bad("dns_redirect requires dns_server"),
            (true, Some(ip)) => {
                let inside = self.tun_addr_v4.network().contains(ip)
                    || self
                        .tun_addr_v6
                        .map(|c| c.network().contains(ip))
                        .unwrap_or(false);
                if !inside {
                    return bad("dns_server must be inside the TUN subnet");
                }
            }
            (false, Some(_)) => return bad("dns_server set but dns_redirect is false"),
            (false, None) => {}
        }
        validate_lan(self.lan_exempt, &self.lan_ranges)?;
        validate_relays(&self.relay_allowlist)?;
        validate_identity(&self.identity)
    }
}

impl Request {
    /// Validate every field of the request (cheap; runs before the rate-limited backend path).
    pub fn validate(&self) -> Result<()> {
        match self {
            Request::Prepare { plan } => plan.validate(),
            Request::ArmProtection { plan } => plan.validate(),
            Request::UpdateRelayAllowlist { relays } => validate_relays(relays),
            _ => Ok(()),
        }
    }
}

/// A valid plan for tests and examples, with the TUN name the given platform accepts (`utun9` on macOS).
#[doc(hidden)]
pub fn sample_plan_for(platform: crate::backend::Platform) -> NetPlan {
    let mut p = sample_plan();
    if platform == crate::backend::Platform::MacOs {
        p.tun_name = "utun9".into();
    }
    p
}

/// A valid plan for tests and examples (Linux/Windows TUN name; see [`sample_plan_for`] for macOS).
#[doc(hidden)]
pub fn sample_plan() -> NetPlan {
    NetPlan {
        tun_name: "cirquora0".into(),
        tun_addr_v4: "10.250.0.1/24".parse().unwrap(),
        tun_addr_v6: None,
        mtu: 1500,
        default_route_via_tun: true,
        dns_redirect: true,
        dns_server: Some("10.250.0.2".parse().unwrap()),
        ipv6: Ipv6Policy::Block,
        lan_exempt: true,
        lan_ranges: crate::cidr::default_lan_ranges(),
        relay_allowlist: vec![RelayAddr::new("203.0.113.7".parse().unwrap(), 9001)],
        identity: ProcessIdentity {
            uid: Some(1000),
            ..Default::default()
        },
        ip_protection: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_is_valid() {
        sample_plan().validate().unwrap();
        sample_plan().protection_plan(false).validate().unwrap();
    }

    #[test]
    fn macos_tun_names_must_name_the_unit() {
        for ok in ["utun0", "utun9", "utun12345"] {
            assert!(validate_tun_name_for("macos", ok).is_ok(), "{ok}");
        }
        for bad in ["utun", "utun9x", "utun123456", "cirquora0", "tun0", "utunx"] {
            assert!(validate_tun_name_for("macos", bad).is_err(), "{bad}");
        }
        assert!(validate_tun_name_for("linux", "cirquora0").is_ok());
        assert!(validate_tun_name_for("windows", "cirquora0").is_ok());
        let p = sample_plan_for(crate::backend::Platform::MacOs);
        validate_tun_name_for("macos", &p.tun_name).unwrap();
    }

    #[test]
    fn ifname_rules_reject_injection() {
        for n in [
            "",
            "9tun",
            "a b",
            "a;b",
            "a\nb",
            "tun$(x)",
            "abcdefghijklmnop",
            "a\"b",
            "é",
        ] {
            assert!(validate_ifname(n).is_err(), "{n:?}");
        }
        for n in ["utun9", "cirquora0", "wg-tor.1", "a_b"] {
            assert!(validate_ifname(n).is_ok(), "{n:?}");
        }
    }

    #[test]
    fn lan_range_cannot_exempt_the_internet() {
        for r in [
            "0.0.0.0/0",
            "8.8.8.0/24",
            "10.0.0.0/7",
            "::/0",
            "2001:db8::/32",
        ] {
            let mut p = sample_plan();
            p.lan_ranges = vec![r.parse().unwrap()];
            assert!(p.validate().is_err(), "{r}");
        }
        let mut p = sample_plan();
        p.lan_exempt = false;
        assert!(p.validate().is_err(), "ranges with exemption off");
        p.lan_ranges.clear();
        assert!(p.validate().is_ok());
        let mut p = sample_plan();
        p.lan_ranges.clear();
        assert!(p.validate().is_err(), "exempt without ranges");
    }

    #[test]
    fn plan_field_limits() {
        let mut p = sample_plan();
        p.mtu = 500;
        assert!(p.validate().is_err());
        let mut p = sample_plan();
        p.tun_addr_v4 = "127.0.0.1/8".parse().unwrap();
        assert!(p.validate().is_err());
        let mut p = sample_plan();
        p.dns_server = Some("8.8.8.8".parse().unwrap());
        assert!(p.validate().is_err(), "dns server outside tun subnet");
        let mut p = sample_plan();
        p.ipv6 = Ipv6Policy::Route;
        assert!(p.validate().is_err(), "route v6 without tun v6 addr");
        let mut p = sample_plan();
        p.relay_allowlist = vec![RelayAddr::new("0.0.0.0".parse().unwrap(), 1)];
        assert!(p.validate().is_err());
        p.relay_allowlist = vec![RelayAddr::new("1.2.3.4".parse().unwrap(), 0)];
        assert!(p.validate().is_err());
        p.relay_allowlist = vec![RelayAddr::new("1.2.3.4".parse().unwrap(), 1); MAX_RELAYS + 1];
        assert!(p.validate().is_err());
    }

    #[test]
    fn identity_paths() {
        for ok in [
            "/run/cirquora/d.pid",
            r"C:\Program Files\Cirquora\cirquora-daemon.exe",
        ] {
            assert!(validate_abs_path(ok, "p").is_ok(), "{ok}");
        }
        for bad in [
            "rel/path",
            "/a/../b",
            "/a;rm -rf /",
            "/a\0b",
            "/a'b",
            "",
            "/a$(x)",
        ] {
            assert!(validate_abs_path(bad, "p").is_err(), "{bad:?}");
        }
    }
}
