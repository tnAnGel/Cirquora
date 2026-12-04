//! Small shared helpers of the FFI layer: wide strings, GUIDs, error mapping. No raw pointer escapes.

use crate::error::NetdError;
use windows_sys::core::GUID;

/// NUL-terminated UTF-16 copy (valid for the duration of one API call while the Vec is alive).
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 up to the first NUL.
pub fn from_wide(s: &[u16]) -> String {
    let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

/// Read a NUL-terminated UTF-16 string owned by the OS.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string that stays valid for the call.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0usize;
    // Bounded scan: names we create are short, a runaway pointer must not scan forever.
    while n < 4096 && *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn guid_from_u128(v: u128) -> GUID {
    GUID::from_u128(v)
}

pub fn guid_to_u128(g: &GUID) -> u128 {
    ((g.data1 as u128) << 96)
        | ((g.data2 as u128) << 80)
        | ((g.data3 as u128) << 64)
        | u64::from_be_bytes(g.data4) as u128
}

/// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}` (the text the interface GUID of an adapter is compared by).
pub fn guid_text(g: &GUID) -> String {
    super::super::plan::guid_string(guid_to_u128(g))
}

pub fn parse_guid_text(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() != 32 {
        return None;
    }
    u128::from_str_radix(&h, 16).ok().map(GUID::from_u128)
}

/// FWP/IP Helper "not found" family.
pub fn is_not_found(code: u32) -> bool {
    matches!(
        code,
        0x8032_0003 // FWP_E_FILTER_NOT_FOUND
            | 0x8032_0005 // FWP_E_PROVIDER_NOT_FOUND
            | 0x8032_0007 // FWP_E_SUBLAYER_NOT_FOUND
            | 0x8032_0008 // FWP_E_NOT_FOUND
            | 1168 // ERROR_NOT_FOUND
            | 2 // ERROR_FILE_NOT_FOUND
    )
}

pub fn is_already_exists(code: u32) -> bool {
    matches!(code, 0x8032_0009 | 183 | 5010)
}

/// Map a Win32/FWP status to the contract's error type. Access denied is `Permission`, everything else is
/// `Backend` carrying the operation name and the hexadecimal status.
pub fn win_err(op: &str, code: u32) -> NetdError {
    if code == 5 || code == 0x8007_0005 {
        return NetdError::Permission(format!(
            "{op}: access denied (the helper must run elevated as SYSTEM/Administrator)"
        ));
    }
    NetdError::backend(op, format!("status {code:#010x}"))
}

pub fn check(op: &str, code: u32) -> crate::error::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(win_err(op, code))
    }
}
