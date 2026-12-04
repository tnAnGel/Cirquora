//! Who may talk to the helper. The decision is a pure function (unit-tested); the OS supplies the identity.

use crate::error::NetdError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerIdentity {
    /// `SO_PEERCRED` / `LOCAL_PEERCRED` of the connected Unix socket.
    Unix {
        uid: u32,
        gid: u32,
        pid: Option<i32>,
    },
    /// Client SID. Windows enforces it with the pipe DACL; this is the second line of defence.
    Windows { sid: String },
}

impl PeerIdentity {
    /// root / SYSTEM: the identities that are already fully privileged on the machine.
    pub fn is_root(&self) -> bool {
        match self {
            Self::Unix { uid, .. } => *uid == 0,
            Self::Windows { sid } => sid == SYSTEM_SID,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Unix { uid, pid, .. } => format!(
                "uid={uid} pid={}",
                pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into())
            ),
            Self::Windows { sid } => format!("sid={sid}"),
        }
    }
}

/// Recorded at install time (`NetdConfig`): the installing user. Default: nobody.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerPolicy {
    pub allowed_uids: Vec<u32>,
    pub allowed_sids: Vec<String>,
    /// Also admit root / SYSTEM (needed for the installer, `cirquora-restore` and tests as root).
    pub allow_root: bool,
}

pub const SYSTEM_SID: &str = "S-1-5-18";

impl PeerPolicy {
    pub fn check(&self, p: &PeerIdentity) -> Result<(), NetdError> {
        let ok = match p {
            PeerIdentity::Unix { uid, .. } => {
                self.allowed_uids.contains(uid) || (self.allow_root && *uid == 0)
            }
            PeerIdentity::Windows { sid } => {
                self.allowed_sids
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(sid))
                    || (self.allow_root && sid == SYSTEM_SID)
            }
        };
        if ok {
            Ok(())
        } else {
            Err(NetdError::Unauthorized(p.describe()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(uid: u32) -> PeerIdentity {
        PeerIdentity::Unix {
            uid,
            gid: 20,
            pid: Some(1),
        }
    }

    #[test]
    fn unix_policy() {
        let p = PeerPolicy {
            allowed_uids: vec![501],
            allowed_sids: vec![],
            allow_root: false,
        };
        assert!(p.check(&u(501)).is_ok());
        assert!(p.check(&u(0)).is_err(), "root only when allowed");
        assert!(p.check(&u(502)).is_err());
        assert!(p.check(&u(65534)).is_err());
        let p = PeerPolicy {
            allow_root: true,
            ..p
        };
        assert!(p.check(&u(0)).is_ok());
        assert!(
            PeerPolicy::default().check(&u(501)).is_err(),
            "empty policy admits nobody"
        );
    }

    #[test]
    fn windows_policy() {
        let sid = "S-1-5-21-1-2-3-1001";
        let p = PeerPolicy {
            allowed_uids: vec![],
            allowed_sids: vec![sid.into()],
            allow_root: false,
        };
        let w = |s: &str| PeerIdentity::Windows { sid: s.into() };
        assert!(p.check(&w(sid)).is_ok());
        assert!(p.check(&w(&sid.to_lowercase())).is_ok());
        assert!(p.check(&w("S-1-5-21-1-2-3-1002")).is_err());
        assert!(p.check(&w(SYSTEM_SID)).is_err());
        assert!(
            p.check(&u(501)).is_err(),
            "unix identity never matches sid policy"
        );
    }
}
