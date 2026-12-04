//! Root-owned state of the macOS backend (`<state_dir>`): what is needed to undo `prepare` exactly and to
//! re-render the anchor. All files are written atomically (tmp + rename), mode 0600, and the directory
//! must not be group/world writable. `restore` works without any of them (it then removes what it can find
//! by name); with them it is exact.
//!
//! Files: `tun.name` (marker), `net.json` (tunnel part), `pf.json` (enable token, main ruleset source),
//! `macos-plan.json` (the protection plan the anchor was rendered from).

use crate::error::{NetdError, Result};
use crate::proto::ProtectionPlan;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteRec {
    /// `inet` or `inet6`.
    pub family: String,
    /// `net` or `host`.
    pub kind: String,
    /// Destination as passed to `route` (`0.0.0.0/1`, `203.0.113.7`).
    pub dest: String,
    /// Gateway address, or `None` for an interface route.
    pub gateway: Option<String>,
    pub iface: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsRec {
    pub service: String,
    /// Servers before our change; empty = "Empty" (automatic / DHCP).
    pub servers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetState {
    pub tun: String,
    pub local4: String,
    pub peer4: String,
    pub prefix4: u8,
    pub local6: Option<String>,
    pub prefix6: Option<u8>,
    pub mtu: u16,
    pub default_via_tun: bool,
    pub ipv6_route: bool,
    pub dns_server: Option<String>,
    pub orig_gw4: Option<String>,
    pub orig_if4: Option<String>,
    pub orig_gw6: Option<String>,
    pub orig_if6: Option<String>,
    pub routes: Vec<RouteRec>,
    /// `None`: DNS was never overridden. `Some`: services with their ORIGINAL servers.
    pub dns: Option<Vec<DnsRec>>,
    /// Relay entries that currently have an exception route (ips).
    pub relay_routes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PfState {
    pub token: Option<u64>,
    /// Source of the main ruleset we re-load on disarm/restore.
    pub pf_conf: String,
    /// Was pf enabled before we touched it (informational; the enable token is what is released).
    pub was_enabled: Option<bool>,
}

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
    fn file(&self, n: &str) -> PathBuf {
        self.dir.join(n)
    }

    fn check_dir(&self) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(m) = std::fs::metadata(&self.dir) {
                if m.permissions().mode() & 0o022 != 0 {
                    return Err(NetdError::Permission(format!(
                        "state directory {} is group/world writable",
                        self.dir.display()
                    )));
                }
            }
        }
        Ok(())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700));
        }
        self.check_dir()?;
        let tmp = self.file(&format!("{name}.tmp"));
        std::fs::write(&tmp, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, self.file(name))?;
        Ok(())
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.check_dir()?;
        match std::fs::read(self.file(name)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn remove(&self, name: &str) -> Result<bool> {
        match std::fs::remove_file(self.file(name)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn put_json<T: Serialize>(&self, name: &str, v: &T) -> Result<()> {
        self.write(
            name,
            &serde_json::to_vec_pretty(v).map_err(|e| NetdError::Io(e.to_string()))?,
        )
    }

    fn get_json<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Result<Option<T>> {
        match self.read(name)? {
            None => Ok(None),
            Some(b) => serde_json::from_slice(&b)
                .map(Some)
                .map_err(|e| NetdError::Io(format!("corrupt state file {name}: {e}"))),
        }
    }

    pub fn net(&self) -> Result<Option<NetState>> {
        self.get_json("net.json")
    }
    pub fn put_net(&self, s: &NetState) -> Result<()> {
        self.put_json("net.json", s)?;
        self.write("tun.name", format!("{}\n", s.tun).as_bytes())
    }
    pub fn clear_net(&self) -> Result<bool> {
        let a = self.remove("net.json")?;
        let b = self.remove("tun.name")?;
        Ok(a || b)
    }
    /// Marker with the TUN name (survives a lost `net.json`).
    pub fn tun_marker(&self) -> Result<Option<String>> {
        Ok(self
            .read("tun.name")?
            .and_then(|b| String::from_utf8(b).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| crate::validate::validate_ifname(s).is_ok()))
    }
    pub fn pf(&self) -> Result<Option<PfState>> {
        self.get_json("pf.json")
    }
    pub fn put_pf(&self, s: &PfState) -> Result<()> {
        self.put_json("pf.json", s)
    }
    pub fn clear_pf(&self) -> Result<bool> {
        self.remove("pf.json")
    }
    pub fn plan(&self) -> Result<Option<ProtectionPlan>> {
        self.get_json("macos-plan.json")
    }
    pub fn put_plan(&self, p: &ProtectionPlan) -> Result<()> {
        self.put_json("macos-plan.json", p)
    }
    pub fn clear_plan(&self) -> Result<bool> {
        self.remove("macos-plan.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_clear() {
        let d = tempfile::tempdir().unwrap();
        let s = StateDir::new(d.path().join("st"));
        assert!(s.net().unwrap().is_none());
        let n = NetState {
            tun: "utun9".into(),
            dns: Some(vec![DnsRec {
                service: "Wi-Fi".into(),
                servers: vec![],
            }]),
            ..Default::default()
        };
        s.put_net(&n).unwrap();
        assert_eq!(s.net().unwrap().unwrap(), n);
        assert_eq!(s.tun_marker().unwrap().as_deref(), Some("utun9"));
        assert!(s.clear_net().unwrap());
        assert!(!s.clear_net().unwrap());
        s.put_pf(&PfState {
            token: Some(7),
            pf_conf: "/etc/pf.conf".into(),
            was_enabled: Some(false),
        })
        .unwrap();
        assert_eq!(s.pf().unwrap().unwrap().token, Some(7));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_world_writable_dir_and_corrupt_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("st");
        std::fs::create_dir(&p).unwrap();
        let s = StateDir::new(&p);
        s.put_pf(&PfState::default()).unwrap();
        std::fs::write(p.join("net.json"), b"{not json").unwrap();
        assert!(matches!(s.net(), Err(NetdError::Io(_))));
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(s.pf(), Err(NetdError::Permission(_))));
    }
}
