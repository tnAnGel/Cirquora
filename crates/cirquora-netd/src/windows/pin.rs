//! Pinned digests of the Wintun driver DLL (`wintun.dll`), checked BEFORE the library is loaded.
//!
//! The helper runs as SYSTEM, so loading a DLL is loading code into the most privileged process of the
//! feature. The DLL is loaded only when (1) its SHA-256 equals the pin compiled in here for the target
//! architecture, (2) `WinVerifyTrust` accepts its Authenticode signature, (3) it is opened with a share mode that
//! denies writes and deletes for the whole time between hashing and loading. An empty pin means "refuse": the
//! maintainer fills the table from the official release (see `docs/system-mode-windows.md`, "Wintun").

/// The Wintun release the pins belong to (<https://www.wintun.net/>). Documentation only.
pub const WINTUN_VERSION: &str = "0.14.1";

/// `(target arch, lower-case hex SHA-256 of that arch's wintun.dll)`. EMPTY until a maintainer pins the release
/// DLLs: the backend then reports `can_tun = false` and refuses to create the adapter. Never fill this table
/// from a file you did not obtain and check yourself.
pub const WINTUN_PINS: &[(&str, &str)] = &[
    // ("x86_64", "<64 hex chars>"),
    // ("aarch64", "<64 hex chars>"),
];

pub fn target_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "unsupported"
    }
}

pub fn pin_for(arch: &str) -> Option<&'static str> {
    WINTUN_PINS
        .iter()
        .find(|(a, _)| *a == arch)
        .map(|(_, h)| *h)
        .filter(|h| is_sha256_hex(h))
}

pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compare an observed digest to the pin table (constant-time not needed: the pin is public).
pub fn check_digest(pins: &[(&str, &str)], arch: &str, digest_hex: &str) -> Result<(), String> {
    let pin = pins
        .iter()
        .find(|(a, _)| *a == arch)
        .map(|(_, h)| *h)
        .filter(|h| is_sha256_hex(h))
        .ok_or_else(|| {
            format!("no SHA-256 pin for wintun.dll ({arch}) is compiled in: refusing to load it")
        })?;
    if pin == digest_hex {
        Ok(())
    } else {
        Err(format!(
            "wintun.dll hash {digest_hex} does not match the pinned {pin}: refusing to load it"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn shipped_table_refuses_until_pinned() {
        assert!(check_digest(WINTUN_PINS, "x86_64", GOOD).is_err() || pin_for("x86_64").is_some());
        // every shipped entry is well-formed (guards a typo when it is filled in)
        for (a, h) in WINTUN_PINS {
            assert!(is_sha256_hex(h), "bad pin for {a}");
        }
    }

    #[test]
    fn digest_check() {
        let pins = [("x86_64", GOOD), ("aarch64", "short")];
        assert!(check_digest(&pins, "x86_64", GOOD).is_ok());
        assert!(check_digest(&pins, "x86_64", &GOOD.replace('0', "1")).is_err());
        assert!(
            check_digest(&pins, "aarch64", "short").is_err(),
            "malformed pin never matches"
        );
        assert!(check_digest(&pins, "riscv", GOOD).is_err());
        assert!(check_digest(&[], "x86_64", GOOD).is_err());
        assert!(!is_sha256_hex(&GOOD.to_uppercase()), "pins are lower-case");
        assert_eq!(hex(&[0, 255, 16]), "00ff10");
    }
}
