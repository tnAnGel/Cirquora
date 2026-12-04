//! Minimal CIDR type (string on the wire) and the LAN-exemption policy.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// `addr/prefix`. Host bits may be set (interface addresses such as `10.250.0.1/24`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cidr {
    addr: IpAddr,
    prefix: u8,
}

impl Cidr {
    pub fn new(addr: IpAddr, prefix: u8) -> Result<Self, String> {
        let max = if addr.is_ipv4() { 32 } else { 128 };
        if prefix > max {
            return Err(format!("prefix /{prefix} too long for {addr}"));
        }
        Ok(Self { addr, prefix })
    }
    pub fn addr(&self) -> IpAddr {
        self.addr
    }
    pub fn prefix(&self) -> u8 {
        self.prefix
    }
    pub fn is_v4(&self) -> bool {
        self.addr.is_ipv4()
    }
    fn bits(&self) -> (u128, u32) {
        match self.addr {
            IpAddr::V4(a) => (u32::from(a) as u128, 32),
            IpAddr::V6(a) => (u128::from(a), 128),
        }
    }
    fn masked(&self) -> u128 {
        let (v, w) = self.bits();
        if self.prefix == 0 {
            0
        } else {
            let shift = w - self.prefix as u32;
            (v >> shift) << shift
        }
    }
    pub fn contains(&self, ip: IpAddr) -> bool {
        if ip.is_ipv4() != self.addr.is_ipv4() {
            return false;
        }
        Cidr {
            addr: ip,
            prefix: if ip.is_ipv4() { 32 } else { 128 },
        }
        .is_subnet_of(self)
    }
    /// True when every address of `self` is inside `other` (same family required).
    pub fn is_subnet_of(&self, other: &Cidr) -> bool {
        if self.is_v4() != other.is_v4() || self.prefix < other.prefix {
            return false;
        }
        let (_, w) = self.bits();
        let shift = w - other.prefix as u32;
        if other.prefix == 0 {
            return true;
        }
        (self.masked() >> shift) == (other.masked() >> shift)
    }
    /// Network address with host bits cleared, as a string `a.b.c.d/p`.
    pub fn network(&self) -> Cidr {
        let m = self.masked();
        let addr = match self.addr {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::from(m as u32)),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::from(m)),
        };
        Cidr {
            addr,
            prefix: self.prefix,
        }
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

impl FromStr for Cidr {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let (a, p) = s
            .split_once('/')
            .ok_or_else(|| format!("not a CIDR: {s:?}"))?;
        if a.len() > 45 || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) || p.is_empty() {
            return Err(format!("not a CIDR: {s:?}"));
        }
        let addr: IpAddr = a.parse().map_err(|_| format!("bad address in {s:?}"))?;
        let prefix: u8 = p.parse().map_err(|_| format!("bad prefix in {s:?}"))?;
        Cidr::new(addr, prefix)
    }
}

impl Serialize for Cidr {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Cidr {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Ranges that may ever be exempted from the block. A compromised daemon must not be able to
/// exempt the public internet by sending `0.0.0.0/0` as a "LAN range".
pub fn permitted_lan_supersets() -> Vec<Cidr> {
    [
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "224.0.0.0/4",
        "255.255.255.255/32",
        "fc00::/7",
        "fe80::/10",
        "ff00::/8",
    ]
    .iter()
    .map(|s| s.parse().expect("static cidr"))
    .collect()
}

/// Default LAN exemption list (RFC1918, link-local, multicast scopes used by mDNS/SSDP, ULA).
pub fn default_lan_ranges() -> Vec<Cidr> {
    permitted_lan_supersets()
        .into_iter()
        .filter(|c| c.to_string() != "255.255.255.255/32")
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_display_roundtrip_and_subnet() {
        let c: Cidr = "10.250.0.1/24".parse().unwrap();
        assert_eq!(c.to_string(), "10.250.0.1/24");
        assert_eq!(c.network().to_string(), "10.250.0.0/24");
        let ten: Cidr = "10.0.0.0/8".parse().unwrap();
        assert!(c.is_subnet_of(&ten));
        assert!(!ten.is_subnet_of(&c));
        assert!(c.contains("10.250.0.77".parse().unwrap()));
        assert!(!c.contains("10.250.1.1".parse().unwrap()));
        assert!(!"0.0.0.0/0".parse::<Cidr>().unwrap().is_subnet_of(&ten));
        assert!("1.2.3.4/33".parse::<Cidr>().is_err());
        assert!("::1/129".parse::<Cidr>().is_err());
        assert!("1.2.3.4".parse::<Cidr>().is_err());
        assert!("1.2.3.4/x".parse::<Cidr>().is_err());
        assert!("fe80::/10"
            .parse::<Cidr>()
            .unwrap()
            .is_subnet_of(&"fe80::/10".parse().unwrap()));
    }
}
