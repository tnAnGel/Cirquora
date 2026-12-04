//! Entity ids. Ids are opaque tokens that must match `[A-Za-z0-9_-]{1,64}` (see [`check_id`]):
//! no `#`, whitespace, control characters or path separators. Deserialization (IPC, HTTP API,
//! imported profiles, stored rows) enforces this; `From<&str>` is an unchecked convenience for
//! trusted/internal literals, `try_from`/`parse` are the checked constructors.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Maximum id length in bytes.
pub const MAX_ID_LEN: usize = 64;

/// Ids reserved for internal subsystems (isolation keys of system components).
pub const RESERVED_IDS: &[&str] = &["geoip-update"];

/// Check an id against the allowed charset/length (`^[A-Za-z0-9_-]{1,64}$`) and the reserved list.
pub fn check_id(s: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > MAX_ID_LEN {
        return Err(format!("id must be 1-{MAX_ID_LEN} characters"));
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("id may only contain letters, digits, '_' and '-'".into());
    }
    if RESERVED_IDS.contains(&s) {
        return Err(format!("id '{s}' is reserved"));
    }
    Ok(())
}

macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(pub String);
        impl $name {
            pub fn new() -> Self {
                Self(uuid::Uuid::new_v4().to_string())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
            /// Checked constructor.
            pub fn parse(s: impl Into<String>) -> Result<Self, String> {
                Self::try_from(s.into())
            }
            /// Whether this id passes [`check_id`].
            pub fn is_valid(&self) -> bool {
                check_id(&self.0).is_ok()
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl TryFrom<String> for $name {
            type Error = String;
            fn try_from(s: String) -> Result<Self, String> {
                check_id(&s).map_err(|e| format!("invalid {}: {e}", stringify!($name)))?;
                Ok(Self(s))
            }
        }
        impl From<$name> for String {
            fn from(v: $name) -> String {
                v.0
            }
        }
        /// Unchecked: for trusted internal literals and tests only.
        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self(s.to_string())
            }
        }
    };
}

id_type!(ProxyId);
id_type!(GroupId);
id_type!(ProfileId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_uuid_and_simple() {
        assert!(ProxyId::parse(uuid::Uuid::new_v4().to_string()).is_ok());
        assert!(GroupId::parse("a_b-C9").is_ok());
        assert!(ProfileId::parse("x".repeat(64)).is_ok());
    }

    #[test]
    fn rejects_bad_ids() {
        for bad in [
            "",
            "a#g1",
            "a b",
            "a\n",
            "a\0",
            "a/b",
            "a\\b",
            "..",
            "a.b",
            "é",
            "geoip-update",
        ] {
            assert!(ProxyId::parse(bad).is_err(), "{bad:?}");
        }
        assert!(GroupId::parse("x".repeat(65)).is_err());
    }

    #[test]
    fn deserialize_rejects_and_roundtrips() {
        assert!(serde_json::from_str::<ProxyId>("\"a#g1\"").is_err());
        assert!(serde_json::from_str::<GroupId>("\"a b\"").is_err());
        assert!(serde_json::from_str::<ProfileId>("\"\"").is_err());
        let id: ProxyId = serde_json::from_str("\"ok-1\"").unwrap();
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"ok-1\"");
    }

    /// seed(`a`, gen 1) == seed(`a#g1`, gen 0) with `base#g<N>` seeds. The second id can
    /// no longer exist.
    #[test]
    fn isolation_seed_collision_ids_cannot_exist() {
        assert!(ProxyId::parse("a").is_ok());
        assert!(ProxyId::parse("a#g1").is_err());
    }
}
