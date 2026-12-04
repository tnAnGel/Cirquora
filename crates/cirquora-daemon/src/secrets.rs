//! Secret resolvers: OS keychain, environment, and chains of them.
//!
//! Naming convention shared with the desktop shell (`apps/desktop/src-tauri/src/secrets.rs`,
//! which writes the entries): service [`KEYCHAIN_SERVICE`], account = the proxy's `secret_ref`.

use crate::manager::{EnvSecrets, SecretResolver};
use std::sync::Arc;

/// Keychain service name under which listener secrets are stored.
pub const KEYCHAIN_SERVICE: &str = "dev.cirquora.app";

/// Tries each resolver in order; the first non-empty answer wins.
pub struct ChainSecrets(pub Vec<Arc<dyn SecretResolver>>);

impl SecretResolver for ChainSecrets {
    fn resolve(&self, secret_ref: &str) -> Option<String> {
        self.0.iter().find_map(|r| r.resolve(secret_ref))
    }
}

/// Reads secrets from the OS keychain (service [`KEYCHAIN_SERVICE`], account = `secret_ref`).
/// Any keychain error (locked, missing entry, no backend) reads as "no secret".
#[cfg(feature = "keychain")]
pub struct KeychainSecrets;

#[cfg(feature = "keychain")]
impl SecretResolver for KeychainSecrets {
    fn resolve(&self, secret_ref: &str) -> Option<String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, secret_ref)
            .and_then(|e| e.get_password())
            .ok()
            .filter(|s| !s.is_empty())
    }
}

/// The daemon's resolver: keychain first (when built with `keychain`), then environment.
pub fn default_secrets() -> Arc<dyn SecretResolver> {
    Arc::new(ChainSecrets(vec![
        #[cfg(feature = "keychain")]
        Arc::new(KeychainSecrets),
        Arc::new(EnvSecrets),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Map(HashMap<&'static str, &'static str>);
    impl SecretResolver for Map {
        fn resolve(&self, r: &str) -> Option<String> {
            self.0.get(r).map(|s| s.to_string())
        }
    }

    #[test]
    fn chain_prefers_first_and_falls_back() {
        let a = Map([("x", "from-a")].into());
        let b = Map([("x", "from-b"), ("y", "from-b")].into());
        let c = ChainSecrets(vec![Arc::new(a), Arc::new(b)]);
        assert_eq!(c.resolve("x").as_deref(), Some("from-a"));
        assert_eq!(c.resolve("y").as_deref(), Some("from-b"));
        assert_eq!(c.resolve("z"), None);
    }

    #[test]
    fn service_name_matches_desktop_shell() {
        assert_eq!(KEYCHAIN_SERVICE, "dev.cirquora.app");
    }

    #[test]
    fn default_chain_falls_back_to_env() {
        std::env::set_var("CIRQUORA_SECRET_CHAIN_TEST_REF", "envpw");
        assert_eq!(
            default_secrets().resolve("chain-test-ref").as_deref(),
            Some("envpw")
        );
    }

    /// Real keychain round trip; only on a developer machine (`--ignored`).
    #[cfg(feature = "keychain")]
    #[test]
    #[ignore = "touches the real OS keychain"]
    fn keychain_roundtrip_uses_shared_service() {
        let r = format!("cirquora-test-{}", std::process::id());
        let e = keyring::Entry::new(KEYCHAIN_SERVICE, &r).unwrap();
        e.set_password("pw").unwrap();
        assert_eq!(KeychainSecrets.resolve(&r).as_deref(), Some("pw"));
        let _ = e.delete_credential();
        assert_eq!(KeychainSecrets.resolve(&r), None);
    }
}
