//! IP Helper: adapters, unicast addresses, routes, per-interface DNS settings.
//!
//! SAFETY MODEL: tables returned by `GetIfTable2`/`GetIpForwardTable2`/`GetUnicastIpAddressTable` are wrapped in
//! [`MibTable`] (freed with `FreeMibTable` in `Drop`) and converted to owned Rust values before the guard is
//! dropped; rows are read through bounds-checked slices (`NumEntries` is the length). DNS settings returned by
//! `GetInterfaceDnsSettings` are freed with `FreeInterfaceDnsSettings`. Rows we send are initialised with the
//! `Initialize*` functions first and live on the stack for the call.

use super::util::*;
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use crate::windows::native::{AdapterInfo, Family, RouteInfo, RouteOp};
use crate::windows::plan::{tun_name_allowed, TUN_IF_METRIC};
use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::NO_ERROR;
use windows_sys::Win32::NetworkManagement::IpHelper as ip;
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_INET};

struct MibTable(*mut c_void);

impl Drop for MibTable {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: table allocated by the IP Helper API, freed exactly once.
            unsafe { ip::FreeMibTable(self.0) };
        }
    }
}

fn luid(v: u64) -> NET_LUID_LH {
    NET_LUID_LH { Value: v }
}

fn luid_val(l: &NET_LUID_LH) -> u64 {
    // SAFETY: reading the integer view of the union is always valid.
    unsafe { l.Value }
}

fn sockaddr(a: IpAddr) -> SOCKADDR_INET {
    // SAFETY: plain data, zero valid.
    let mut s: SOCKADDR_INET = unsafe { std::mem::zeroed() };
    match a {
        IpAddr::V4(v) => {
            s.Ipv4.sin_family = AF_INET;
            s.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(v.octets());
        }
        IpAddr::V6(v) => {
            s.Ipv6.sin6_family = AF_INET6;
            s.Ipv6.sin6_addr.u.Byte = v.octets();
        }
    }
    s
}

fn from_sockaddr(s: &SOCKADDR_INET) -> Option<IpAddr> {
    // SAFETY: si_family discriminates the union; reading the family is always valid.
    unsafe {
        match s.si_family {
            f if f == AF_INET => Some(IpAddr::V4(Ipv4Addr::from(
                s.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes(),
            ))),
            f if f == AF_INET6 => Some(IpAddr::V6(Ipv6Addr::from(s.Ipv6.sin6_addr.u.Byte))),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------------------

fn unicast_addresses() -> Result<HashMap<u64, Vec<Cidr>>> {
    let mut t: *mut ip::MIB_UNICASTIPADDRESS_TABLE = null_mut();
    // SAFETY: out pointer valid.
    check("GetUnicastIpAddressTable", unsafe {
        ip::GetUnicastIpAddressTable(AF_UNSPEC, &mut t)
    })?;
    let _g = MibTable(t as *mut c_void);
    let mut m: HashMap<u64, Vec<Cidr>> = HashMap::new();
    // SAFETY: NumEntries rows follow the header (flexible array member).
    let rows = unsafe { std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) };
    for r in rows {
        if let Some(a) = from_sockaddr(&r.Address) {
            if let Ok(c) = Cidr::new(a, r.OnLinkPrefixLength) {
                m.entry(luid_val(&r.InterfaceLuid)).or_default().push(c);
            }
        }
    }
    Ok(m)
}

fn dns_settings(guid: &windows_sys::core::GUID, v6: bool) -> String {
    // SAFETY: plain data, zero valid; Version/Flags set as the API requires.
    let mut s: ip::DNS_INTERFACE_SETTINGS = unsafe { std::mem::zeroed() };
    s.Version = ip::DNS_INTERFACE_SETTINGS_VERSION1;
    s.Flags = (ip::DNS_SETTING_NAMESERVER | if v6 { ip::DNS_SETTING_IPV6 } else { 0 }) as u64;
    // SAFETY: guid by value, settings is a valid out struct; freed below on success.
    let rc = unsafe { ip::GetInterfaceDnsSettings(*guid, &mut s) };
    if rc != NO_ERROR {
        return String::new();
    }
    // SAFETY: NameServer is null or a NUL-terminated string owned by `s` until FreeInterfaceDnsSettings.
    let ns = unsafe { from_pwstr(s.NameServer) };
    // SAFETY: `s` was filled by GetInterfaceDnsSettings.
    unsafe { ip::FreeInterfaceDnsSettings(&mut s) };
    ns
}

fn v4_if_metric(l: u64) -> u32 {
    // SAFETY: plain data, initialised by the API.
    let mut r: ip::MIB_IPINTERFACE_ROW = unsafe { std::mem::zeroed() };
    unsafe { ip::InitializeIpInterfaceEntry(&mut r) };
    r.Family = AF_INET;
    r.InterfaceLuid = luid(l);
    // SAFETY: valid row.
    if unsafe { ip::GetIpInterfaceEntry(&mut r) } == NO_ERROR {
        r.Metric
    } else {
        u32::MAX / 2
    }
}

pub fn adapters() -> Result<Vec<AdapterInfo>> {
    let addrs = unicast_addresses()?;
    let mut t: *mut ip::MIB_IF_TABLE2 = null_mut();
    // SAFETY: out pointer valid.
    check("GetIfTable2", unsafe { ip::GetIfTable2(&mut t) })?;
    let _g = MibTable(t as *mut c_void);
    // SAFETY: NumEntries rows follow the header.
    let rows = unsafe { std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) };
    let mut out = vec![];
    for r in rows {
        if r.Type == ip::IF_TYPE_SOFTWARE_LOOPBACK || r.Type == ip::IF_TYPE_TUNNEL {
            continue;
        }
        let l = luid_val(&r.InterfaceLuid);
        let guid = r.InterfaceGuid;
        out.push(AdapterInfo {
            name: from_wide(&r.Alias),
            guid: guid_text(&guid),
            luid: l,
            index: r.InterfaceIndex,
            up: r.OperStatus == IfOperStatusUp,
            addrs: addrs.get(&l).cloned().unwrap_or_default(),
            dns_v4: dns_settings(&guid, false),
            dns_v6: dns_settings(&guid, true),
            if_metric_v4: v4_if_metric(l),
            mtu: r.Mtu,
        });
    }
    Ok(out)
}

pub fn routes() -> Result<Vec<RouteInfo>> {
    let mut t: *mut ip::MIB_IPFORWARD_TABLE2 = null_mut();
    // SAFETY: out pointer valid.
    check("GetIpForwardTable2", unsafe {
        ip::GetIpForwardTable2(AF_UNSPEC, &mut t)
    })?;
    let _g = MibTable(t as *mut c_void);
    // SAFETY: NumEntries rows follow the header.
    let rows = unsafe { std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) };
    let mut out = vec![];
    for r in rows {
        let Some(d) = from_sockaddr(&r.DestinationPrefix.Prefix) else {
            continue;
        };
        let Ok(dest) = Cidr::new(d, r.DestinationPrefix.PrefixLength) else {
            continue;
        };
        out.push(RouteInfo {
            dest,
            next_hop: from_sockaddr(&r.NextHop).filter(|n| !n.is_unspecified()),
            if_luid: luid_val(&r.InterfaceLuid),
            if_index: r.InterfaceIndex,
            metric: r.Metric,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------------------------

fn route_row(r: &RouteOp) -> ip::MIB_IPFORWARD_ROW2 {
    // SAFETY: plain data, initialised by the API before use.
    let mut row: ip::MIB_IPFORWARD_ROW2 = unsafe { std::mem::zeroed() };
    unsafe { ip::InitializeIpForwardEntry(&mut row) };
    row.InterfaceLuid = luid(r.if_luid);
    row.InterfaceIndex = r.if_index;
    row.DestinationPrefix.Prefix = sockaddr(r.dest.addr());
    row.DestinationPrefix.PrefixLength = r.dest.prefix();
    // On-link: next hop is the unspecified address of the destination's family.
    row.NextHop = sockaddr(r.next_hop.unwrap_or(if r.dest.is_v4() {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
    }));
    row.Metric = r.metric;
    row.Protocol = windows_sys::Win32::Networking::WinSock::MIB_IPPROTO_NETMGMT;
    row
}

pub fn route_add(r: &RouteOp) -> Result<bool> {
    let row = route_row(r);
    // SAFETY: fully initialised row, alive for the call.
    match unsafe { ip::CreateIpForwardEntry2(&row) } {
        NO_ERROR => Ok(true),
        c if is_already_exists(c) => Ok(false),
        c => Err(win_err(&format!("CreateIpForwardEntry2 {}", r.dest), c)),
    }
}

pub fn route_del(r: &RouteOp) -> Result<bool> {
    let row = route_row(r);
    // SAFETY: as above.
    match unsafe { ip::DeleteIpForwardEntry2(&row) } {
        NO_ERROR => Ok(true),
        c if is_not_found(c) => Ok(false),
        c => Err(win_err(&format!("DeleteIpForwardEntry2 {}", r.dest), c)),
    }
}

/// Interface-level settings of the TUN: fixed metric, no DAD delay, MTU. `true` when something differed.
fn set_interface(l: u64, v6: bool, mtu: u32) -> Result<bool> {
    // SAFETY: plain data initialised by the API.
    let mut r: ip::MIB_IPINTERFACE_ROW = unsafe { std::mem::zeroed() };
    unsafe { ip::InitializeIpInterfaceEntry(&mut r) };
    r.Family = if v6 { AF_INET6 } else { AF_INET };
    r.InterfaceLuid = luid(l);
    // SAFETY: valid row.
    let rc = unsafe { ip::GetIpInterfaceEntry(&mut r) };
    if is_not_found(rc) {
        return Ok(false); // that IP family is not bound to the adapter (e.g. IPv6 disabled)
    }
    check("GetIpInterfaceEntry", rc)?;
    let want_mtu = if mtu > 0 { mtu } else { r.NlMtu };
    if r.UseAutomaticMetric == 0
        && r.Metric == TUN_IF_METRIC
        && r.DadTransmits == 0
        && r.NlMtu == want_mtu
    {
        return Ok(false);
    }
    r.UseAutomaticMetric = 0;
    r.Metric = TUN_IF_METRIC;
    r.DadTransmits = 0;
    r.NlMtu = want_mtu;
    if !v6 {
        r.SitePrefixLength = 0; // documented IPv4 quirk of SetIpInterfaceEntry
    }
    // SAFETY: row came from GetIpInterfaceEntry.
    check("SetIpInterfaceEntry", unsafe {
        ip::SetIpInterfaceEntry(&mut r)
    })?;
    Ok(true)
}

pub fn tun_configure(l: u64, addrs: &[Cidr], mtu: u16) -> Result<bool> {
    let mut changed = false;
    changed |= set_interface(l, false, mtu as u32)?;
    changed |= set_interface(l, true, mtu as u32)?;
    let have = unicast_addresses()?.remove(&l).unwrap_or_default();
    for a in addrs {
        if have
            .iter()
            .any(|h| h.addr() == a.addr() && h.prefix() == a.prefix())
        {
            continue;
        }
        // SAFETY: plain data initialised by the API.
        let mut row: ip::MIB_UNICASTIPADDRESS_ROW = unsafe { std::mem::zeroed() };
        unsafe { ip::InitializeUnicastIpAddressEntry(&mut row) };
        row.Address = sockaddr(a.addr());
        row.InterfaceLuid = luid(l);
        row.OnLinkPrefixLength = a.prefix();
        // SAFETY: initialised row alive for the call.
        match unsafe { ip::CreateUnicastIpAddressEntry(&row) } {
            NO_ERROR => changed = true,
            c if is_already_exists(c) => {}
            c => return Err(win_err(&format!("CreateUnicastIpAddressEntry {a}"), c)),
        }
    }
    Ok(changed)
}

pub fn dns_set(guid_text_s: &str, family: Family, name_server: &str) -> Result<()> {
    let guid = parse_guid_text(guid_text_s)
        .ok_or_else(|| NetdError::invalid(format!("bad interface guid {guid_text_s:?}")))?;
    let mut ns = wide(name_server);
    // SAFETY: plain data, zero valid; Version/Flags/NameServer set.
    let mut s: ip::DNS_INTERFACE_SETTINGS = unsafe { std::mem::zeroed() };
    s.Version = ip::DNS_INTERFACE_SETTINGS_VERSION1;
    s.Flags = (ip::DNS_SETTING_NAMESERVER
        | if family == Family::V6 {
            ip::DNS_SETTING_IPV6
        } else {
            0
        }) as u64;
    s.NameServer = ns.as_mut_ptr();
    // SAFETY: guid by value, settings alive for the call; an empty NameServer means "automatic (DHCP)".
    check("SetInterfaceDnsSettings", unsafe {
        ip::SetInterfaceDnsSettings(guid, &s)
    })
}

/// Only our own adapters may be addressed by name.
pub fn check_name(n: &str) -> Result<()> {
    if tun_name_allowed(n) {
        Ok(())
    } else {
        Err(NetdError::invalid(format!(
            "adapter name {n:?} is not a Cirquora adapter"
        )))
    }
}
