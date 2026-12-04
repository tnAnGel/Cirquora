//! Listener secrets in the OS keychain.
//!
//! The UI sends a password once (`set_proxy_secret`); configs, exports, logs and IPC only ever
//! carry the `secret_ref`. [`KeychainResolver`] hands the secret to the embedded manager.

use crate::error::AppError;
use cirquora_daemon::SecretResolver;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Shared with the daemon's keychain resolver (`cirquora_daemon::KeychainSecrets`).
pub use cirquora_daemon::KEYCHAIN_SERVICE;
const MAX_REF: usize = 128;
const MAX_SECRET: usize = 1024;

pub trait SecretStore: Send + Sync + 'static {
    fn set(&self, secret_ref: &str, secret: &str) -> Result<(), AppError>;
    fn get(&self, secret_ref: &str) -> Option<String>;
}

pub fn validate_secret_ref(r: &str) -> Result<(), AppError> {
    if r.is_empty() || r.chars().count() > MAX_REF || r.chars().any(|c| c.is_control()) {
        return Err(AppError::invalid(format!(
            "secret reference must be 1-{MAX_REF} printable characters"
        )));
    }
    Ok(())
}

pub fn validate_secret(s: &str) -> Result<(), AppError> {
    if s.is_empty() || s.len() > MAX_SECRET || s.contains('\0') {
        return Err(AppError::invalid(format!(
            "secret must be 1-{MAX_SECRET} bytes without NUL"
        )));
    }
    Ok(())
}

/// OS keychain (macOS Keychain, Windows Credential Manager, Secret Service on Linux).
pub struct Keychain;

impl Keychain {
    fn entry(secret_ref: &str) -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new(KEYCHAIN_SERVICE, secret_ref)
    }
}

/// Human-readable keychain failure. On Linux the usual cause is "no Secret Service provider is
/// running/unlocked" (headless sessions, minimal window managers), which the raw error does not say.
fn keychain_message(e: &keyring::Error) -> String {
    let base = format!("cannot store secret: {e}");
    if cfg!(target_os = "linux")
        && matches!(
            e,
            keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_)
        )
    {
        format!(
            "{base}. No Secret Service provider (GNOME Keyring, KWallet or KeePassXC) is running \
             or unlocked. Install and unlock one, or provide the password through the environment \
             variable CIRQUORA_SECRET_<REF> (reference upper-cased, every non-alphanumeric \
             character replaced by `_`) before starting Cirquora or cirquora-daemon."
        )
    } else {
        base
    }
}

impl SecretStore for Keychain {
    fn set(&self, secret_ref: &str, secret: &str) -> Result<(), AppError> {
        Self::entry(secret_ref)
            .and_then(|e| e.set_password(secret))
            .map_err(|e| AppError::new("keychain", keychain_message(&e)))
    }

    /// Keychain first; the documented environment fallback (`CIRQUORA_SECRET_<REF>`, the same
    /// one the daemon uses) second, so a machine without a Secret Service still works.
    fn get(&self, secret_ref: &str) -> Option<String> {
        Self::entry(secret_ref)
            .and_then(|e| e.get_password())
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| cirquora_daemon::EnvSecrets.resolve(secret_ref))
    }
}

/// In-memory store (tests, and the fallback when no keychain is usable).
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn set(&self, secret_ref: &str, secret: &str) -> Result<(), AppError> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(secret_ref.to_owned(), secret.to_owned());
        Ok(())
    }
    fn get(&self, secret_ref: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(secret_ref)
            .cloned()
    }
}

/// Plugs a [`SecretStore`] into the manager's listener-auth path.
pub struct KeychainResolver(pub Arc<dyn SecretStore>);

impl SecretResolver for KeychainResolver {
    fn resolve(&self, secret_ref: &str) -> Option<String> {
        self.0.get(secret_ref)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation() {
        assert!(validate_secret_ref("proxy-1").is_ok());
        assert!(validate_secret_ref("").is_err());
        assert!(validate_secret_ref("a\nb").is_err());
        assert!(validate_secret_ref(&"x".repeat(129)).is_err());
        assert!(validate_secret("pw").is_ok());
        assert!(validate_secret("").is_err());
        assert!(validate_secret("a\0b").is_err());
        assert!(validate_secret(&"x".repeat(1025)).is_err());
    }

    #[test]
    fn resolver_reads_store() {
        let s = Arc::new(MemoryStore::default());
        s.set("r", "pw").unwrap();
        let r = KeychainResolver(s);
        assert_eq!(r.resolve("r").as_deref(), Some("pw"));
        assert_eq!(r.resolve("missing"), None);
    }
}
