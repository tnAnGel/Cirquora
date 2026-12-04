//! The small amount of state the Windows backend keeps on disk (`<state_dir>`, SYSTEM/Administrators only):
//! what `prepare` changed, so `teardown`/`restore` can undo it exactly. The kill switch itself needs no file
//! (its identity is the provider GUID and its metadata lives in the WFP provider).
//!
//! Crash safety: the session file is written BEFORE each class of change (DNS originals first), through a
//! temp file + rename, so a crash mid-`prepare` always leaves a file that describes at least what was done.

use super::native::Family;
use super::plan::{SESSION_FILE, TUN_MARKER_FILE};
use crate::error::{NetdError, Result};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// Original DNS configuration of one adapter family, exactly as `GetInterfaceDnsSettings` returned it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsSaved {
    pub guid: String,
    pub alias: String,
    pub v6: bool,
    /// The stored `NameServer` string; empty = it was automatic (DHCP) and must be set back to automatic.
    pub name_server: String,
}

impl DnsSaved {
    pub fn family(&self) -> Family {
        if self.v6 {
            Family::V6
        } else {
            Family::V4
        }
    }
}

/// An exception route we created (relay / LAN via the original gateway).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcRoute {
    pub dest: String,
    pub next_hop: String,
    pub if_luid: u64,
    pub if_index: u32,
    pub metric: u32,
    /// `relay` or `lan` (relay exceptions follow `update_relay_allowlist`).
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub v: u32,
    pub tun_name: String,
    pub tun_created: bool,
    pub addresses: Vec<String>,
    pub ipv6_route: bool,
    pub dns_server: Option<IpAddr>,
    pub default_routes: bool,
    pub exceptions: Vec<ExcRoute>,
    pub dns_saved: Vec<DnsSaved>,
}

#[derive(Clone, Debug)]
pub struct StateDir {
    dir: PathBuf,
}

impl StateDir {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
    pub fn path(&self) -> &Path {
        &self.dir
    }
    fn session_path(&self) -> PathBuf {
        self.dir.join(SESSION_FILE)
    }
    fn marker_path(&self) -> PathBuf {
        self.dir.join(TUN_MARKER_FILE)
    }

    /// `Ok(None)` when absent. A corrupt file is an error (never silently ignored: it describes changes we
    /// must undo).
    pub fn load(&self) -> Result<Option<Session>> {
        match std::fs::read(self.session_path()) {
            Ok(b) => serde_json::from_slice(&b)
                .map(Some)
                .map_err(|e| NetdError::backend("state", format!("corrupt {SESSION_FILE}: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, s: &Session) -> Result<()> {
        let json = serde_json::to_vec_pretty(s)
            .map_err(|e| NetdError::backend("state", format!("serialize: {e}")))?;
        write_atomic(&self.session_path(), &json)?;
        write_atomic(&self.marker_path(), s.tun_name.as_bytes())
    }

    pub fn clear(&self) -> Result<bool> {
        let mut any = false;
        for p in [self.session_path(), self.marker_path()] {
            match std::fs::remove_file(&p) {
                Ok(()) => any = true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(any)
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saved file as a previous version of the helper wrote it (fixture): unknown future fields are ignored,
    /// missing ones default.
    const FIXTURE: &str = r#"{
      "v": 1, "tun_name": "cirquora0", "tun_created": true,
      "addresses": ["10.250.0.1/24"], "dns_server": "10.250.0.2", "default_routes": true,
      "exceptions": [{"dest":"203.0.113.7/32","next_hop":"192.0.2.1","if_luid":1689399632855040,"if_index":12,"metric":1,"kind":"relay"}],
      "dns_saved": [
        {"guid":"{11111111-2222-3333-4444-555555555555}","alias":"Ethernet","v6":false,"name_server":""},
        {"guid":"{11111111-2222-3333-4444-555555555555}","alias":"Ethernet","v6":true,"name_server":"2001:db8::53"}
      ],
      "future_field": 1
    }"#;

    #[test]
    fn parses_fixture_and_roundtrips() {
        let s: Session = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(s.tun_name, "cirquora0");
        assert_eq!(s.exceptions[0].if_luid, 1689399632855040);
        assert_eq!(s.dns_saved[0].name_server, "");
        assert!(s.dns_saved[1].v6 && s.dns_saved[1].family() == Family::V6);
        assert!(!s.ipv6_route);
        let again: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(s, again);
    }

    #[test]
    fn save_load_clear_and_marker() {
        let d = tempfile::tempdir().unwrap();
        let st = StateDir::new(d.path());
        assert_eq!(st.load().unwrap(), None);
        let s: Session = serde_json::from_str(FIXTURE).unwrap();
        st.save(&s).unwrap();
        assert_eq!(st.load().unwrap(), Some(s));
        assert_eq!(
            std::fs::read_to_string(d.path().join("tun.name")).unwrap(),
            "cirquora0"
        );
        assert!(st.clear().unwrap());
        assert_eq!(st.load().unwrap(), None);
        assert!(!st.clear().unwrap());
    }

    #[test]
    fn corrupt_file_is_an_error_not_empty() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(SESSION_FILE), b"{not json").unwrap();
        assert!(StateDir::new(d.path()).load().is_err());
    }
}
