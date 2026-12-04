//! Local port helpers. Suggestions are verified by really binding the port.

use cirquora_core::{CirquoraError, Result};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};

pub(crate) const SUGGEST_BASE: u16 = 10_800;
const MAX_TRIES: u32 = 6_000;

pub async fn port_free(ip: IpAddr, port: u16) -> bool {
    tokio::net::TcpListener::bind((ip, port)).await.is_ok()
}

/// Precise pre-flight: `Ok` if the port can be bound; `PortInUse` if something listens;
/// otherwise an `Io` error that says why (on Windows a port inside an OS-reserved range, e.g.
/// Hyper-V/WSL/Docker, fails with "access denied" although nothing uses it).
pub async fn check_port(ip: IpAddr, port: u16) -> Result<()> {
    match tokio::net::TcpListener::bind((ip, port)).await {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            Err(CirquoraError::PortInUse(format!("{ip}:{port}")))
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(CirquoraError::Io(format!(
                "cannot bind {ip}:{port}: permission denied. The port may be reserved by the OS \
                 (on Windows see `netsh int ipv4 show excludedportrange protocol=tcp`; Hyper-V, \
                 WSL and Docker reserve ranges) - choose another port"
            )))
        }
        Err(e) => Err(CirquoraError::Io(format!("cannot bind {ip}:{port}: {e}"))),
    }
}

/// First free loopback port at/after `preferred` (or the default base), skipping ports that
/// are already configured for another endpoint. Wraps around inside 1024..=65535.
pub async fn suggest(preferred: Option<u16>, used: &HashSet<u16>) -> Result<u16> {
    let start = preferred.filter(|p| *p >= 1024).unwrap_or(SUGGEST_BASE);
    let mut p = start;
    for _ in 0..MAX_TRIES {
        if !used.contains(&p) && port_free(IpAddr::V4(Ipv4Addr::LOCALHOST), p).await {
            return Ok(p);
        }
        p = if p == u16::MAX { 1024 } else { p + 1 };
    }
    Err(CirquoraError::LimitExceeded(
        "no free local port found".into(),
    ))
}
