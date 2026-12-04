//! Install-time configuration of the helper (written by the installer, root-owned, never by the daemon).

use crate::peer::PeerPolicy;
use serde::{Deserialize, Serialize};

/// What the engine identity may reach on the physical interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineEgress {
    /// Anything (the engine is trusted; it only ever talks to Tor relays and bridges by design, V16 residual).
    #[default]
    Any,
    /// Only TCP to the plan's `relay_allowlist` (invariant I2 enforced by the firewall, not by the engine's
    /// good behaviour). Needs the daemon's relay-ack flow to keep the allow-list current.
    RelaysOnly,
}

/// How far the LAN exemption reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanScope {
    /// Every address inside the plan's `lan_ranges` (RFC1918, link-local, ULA, multicast). On a hotspot or
    /// carrier network a whole /8 can be routed upstream, so this can expose the real address beyond the segment.
    #[default]
    Ranges,
    /// Only the subnets the machine is directly connected to (connected routes) that lie inside `lan_ranges`,
    /// plus the link-scoped multicast/link-local-by-definition ranges. Measured at arm time and on reconcile.
    OnLink,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetdConfig {
    /// Unix socket path or Windows pipe name; platform default when absent.
    pub socket: Option<String>,
    /// The installing user(s). Unix: first entry owns the socket.
    pub allowed_uids: Vec<u32>,
    pub allowed_sids: Vec<String>,
    /// Directory for the persisted protection plan (root-owned).
    pub state_dir: Option<String>,
    pub audit_log: Option<String>,
    /// NOT default. When set and no controller has been seen for this long, the helper runs the emergency
    /// restore (network comes back). Default `None`: protection stays until explicitly disarmed.
    pub restore_on_idle_secs: Option<u64>,
    /// Engine egress identity pin (the only non-TUN process the kill switch exempts). When any of these is
    /// set, `arm_protection`/`prepare` plans whose `identity` names anything else are rejected, and a plan
    /// without identity is rejected too. Empty (default) = no pin (legacy behaviour). The installer fills
    /// them with the engine account (`cirquora-tor`, `_cirquora`, service SID path).
    pub engine_uids: Vec<u32>,
    pub engine_gids: Vec<u32>,
    /// Windows: absolute path(s) of the engine executable allowed in `identity.app_path`.
    pub engine_app_paths: Vec<String>,
    /// Period (seconds) of the helper's self-check/reconcile loop (re-arm a vanished kill switch, repair
    /// drifted routes/DNS after wake or a gateway change). `None`/0 = off (an explicit `reconcile` request
    /// still works).
    pub reconcile_secs: Option<u64>,
    /// The session runs with the kill switch (default `true`). When on, `validate()` REFUSES a config without a
    /// pinned engine identity and refuses a pin that overlaps the controller accounts (invariant).
    /// `false` is for tunnel-only experiments: `arm_protection` is then not accepted from controllers either.
    pub ip_protection: bool,
    /// Period (milliseconds) of the cheap kill-switch liveness check (one `nft list table`). `None` = 1000,
    /// `0` = off. A vanished table is re-armed (posture Blocking) and the incident is audited as `drift`.
    pub reconcile_fast_ms: Option<u64>,
    /// Turning protection OFF (`disarm`, `restore` over the socket) from a non-root controller needs a fresh
    /// one-time confirmation token issued to root (`cirquora-netd confirm`). Default `true`.
    pub require_off_confirmation: bool,
    /// See [`EngineEgress`].
    pub engine_egress: EngineEgress,
    /// See [`LanScope`].
    pub lan_scope: LanScope,
}

impl Default for NetdConfig {
    fn default() -> Self {
        Self {
            socket: None,
            allowed_uids: vec![],
            allowed_sids: vec![],
            state_dir: None,
            audit_log: None,
            restore_on_idle_secs: None,
            engine_uids: vec![],
            engine_gids: vec![],
            engine_app_paths: vec![],
            reconcile_secs: None,
            ip_protection: true,
            reconcile_fast_ms: None,
            require_off_confirmation: true,
            engine_egress: EngineEgress::Any,
            lan_scope: LanScope::Ranges,
        }
    }
}

/// Directories a Windows engine executable may live in: protected by the default DACL (only the installer,
/// SYSTEM, Administrators and TrustedInstaller can write there). A path elsewhere (a user profile, a
/// per-user install, `%TEMP%`, `C:\ProgramData` with its inherited "Users: create files") would let any user
/// process replace the executable that the firewall exempts.
pub const WINDOWS_PROTECTED_DIRS: &[&str] = &[
    r"c:\program files\",
    r"c:\program files (x86)\",
    r"c:\windows\",
];

/// `true` when `p` (a Windows path) lies under one of [`WINDOWS_PROTECTED_DIRS`] (case-insensitive,
/// `/` accepted as separator).
pub fn windows_path_is_protected(p: &str) -> bool {
    let n = p.replace('/', "\\").to_ascii_lowercase();
    WINDOWS_PROTECTED_DIRS.iter().any(|d| n.starts_with(d))
}

/// The pinned engine identity (see [`NetdConfig::engine_uids`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentityPin {
    pub uids: Vec<u32>,
    pub gids: Vec<u32>,
    pub app_paths: Vec<String>,
}

impl IdentityPin {
    pub fn is_empty(&self) -> bool {
        self.uids.is_empty() && self.gids.is_empty() && self.app_paths.is_empty()
    }
    /// `Ok` when the plan's identity is exactly what the install pinned (a subset of the pinned values, at
    /// least one of them present). No pin = everything passes.
    pub fn check(&self, id: &crate::proto::ProcessIdentity) -> crate::error::Result<()> {
        use crate::error::NetdError;
        if self.is_empty() {
            return Ok(());
        }
        let denied = |what: &str, v: String| {
            Err(NetdError::Invalid(format!(
                "identity.{what} {v} is not the engine identity pinned in netd.json"
            )))
        };
        if let Some(u) = id.uid {
            if !self.uids.contains(&u) {
                return denied("uid", u.to_string());
            }
        }
        if let Some(g) = id.gid {
            if !self.gids.contains(&g) {
                return denied("gid", g.to_string());
            }
        }
        if let Some(p) = &id.app_path {
            if !self.app_paths.iter().any(|a| a.eq_ignore_ascii_case(p)) {
                return denied("app_path", p.clone());
            }
        }
        if id.uid.is_none() && id.gid.is_none() && id.app_path.is_none() {
            return Err(NetdError::Invalid(
                "an engine identity is pinned in netd.json: the plan must name it (uid/gid/app_path)"
                    .into(),
            ));
        }
        Ok(())
    }
}

pub fn default_config_path() -> &'static str {
    if cfg!(windows) {
        r"C:\ProgramData\Cirquora\netd.json"
    } else {
        "/etc/cirquora/netd.json"
    }
}
pub fn default_socket() -> &'static str {
    if cfg!(windows) {
        r"\\.\pipe\cirquora-netd"
    } else if cfg!(target_os = "macos") {
        "/var/run/cirquora-netd/netd.sock"
    } else {
        "/run/cirquora-netd/netd.sock"
    }
}
/// Name of the second pipe that carries Windows TUN packets (same DACL as the control pipe).
pub fn default_data_pipe() -> &'static str {
    r"\\.\pipe\cirquora-netd-data"
}
pub fn default_state_dir() -> &'static str {
    if cfg!(windows) {
        r"C:\ProgramData\Cirquora\netd"
    } else if cfg!(target_os = "macos") {
        // Persistent across reboot (unlike /var/run, which is rebuilt at boot).
        "/Library/Application Support/Cirquora"
    } else {
        "/var/lib/cirquora-netd"
    }
}

impl NetdConfig {
    pub fn peer_policy(&self) -> PeerPolicy {
        PeerPolicy {
            allowed_uids: self.allowed_uids.clone(),
            allowed_sids: self.allowed_sids.clone(),
            // The installer / restore tool run as root/SYSTEM.
            allow_root: true,
        }
    }
    pub fn socket_path(&self) -> String {
        self.socket
            .clone()
            .unwrap_or_else(|| default_socket().into())
    }
    pub fn state_dir(&self) -> String {
        self.state_dir
            .clone()
            .unwrap_or_else(|| default_state_dir().into())
    }
    pub fn identity_pin(&self) -> IdentityPin {
        IdentityPin {
            uids: self.engine_uids.clone(),
            gids: self.engine_gids.clone(),
            app_paths: self.engine_app_paths.clone(),
        }
    }

    /// Startup validation of the install-time config (fail closed: a helper with a nonsensical pin does not
    /// serve). Checks the controller allow-list and the engine pin.
    pub fn validate(&self) -> crate::error::Result<()> {
        self.validate_inner(true)
    }

    /// `validate()` for entry points that never touch the real network (`--mock`, `--dry-run`): everything
    /// except the "a pin must exist" requirement still applies (overlap, protected paths, ...).
    pub fn validate_relaxed(&self) -> crate::error::Result<()> {
        self.validate_inner(false)
    }

    fn validate_inner(&self, require_pin: bool) -> crate::error::Result<()> {
        use crate::error::NetdError;
        use crate::validate::validate_abs_path;
        let bad = |m: String| Err(NetdError::Invalid(format!("netd.json: {m}")));
        if self.allowed_uids.is_empty() && self.allowed_sids.is_empty() {
            // root/SYSTEM-only helper: valid (installer, restore tool), but nothing unprivileged can use it.
            tracing::warn!("netd.json has no allowed_uids/allowed_sids: only root/SYSTEM can talk to the helper");
        }
        for sid in &self.allowed_sids {
            if !sid.starts_with("S-1-") {
                return bad(format!("allowed_sids entry {sid:?} is not a SID"));
            }
        }
        if self.engine_uids.contains(&0) || self.engine_gids.contains(&0) {
            return bad(
                "engine uid/gid 0 would exempt every root process from the kill switch".into(),
            );
        }
        for p in &self.engine_app_paths {
            validate_abs_path(p, "engine_app_paths")?;
        }
        // The controller accounts and the engine account must be disjoint: an allowed uid that is also pinned as
        // the engine would make `meta skuid <engine> accept` exempt the controller's own (user's) processes.
        if let Some(u) = self
            .allowed_uids
            .iter()
            .find(|u| self.engine_uids.contains(u))
        {
            return bad(format!(
                "uid {u} is both an allowed controller and the pinned engine identity: the engine account must \
                 be distinct from the user that controls the helper (every process of the engine uid is exempt \
                 from the kill switch)"
            ));
        }
        if self.ip_protection && require_pin {
            if cfg!(windows) {
                if self.engine_app_paths.is_empty() {
                    return bad(
                        "ip_protection is on but engine_app_paths is empty: a Windows install must pin the engine \
                         executable (under Program Files)"
                            .into(),
                    );
                }
            } else if self.engine_uids.is_empty() && self.engine_gids.is_empty() {
                return bad(
                    "ip_protection is on but no engine identity is pinned (engine_uids / engine_gids): refusing to \
                     start. Create a dedicated engine account and pin it (the installer does)."
                        .into(),
                );
            }
        }
        if self.ip_protection || !self.engine_app_paths.is_empty() {
            if let Some(p) = self
                .engine_app_paths
                .iter()
                .find(|p| p.contains('\\') || p.as_bytes().get(1) == Some(&b':'))
                .filter(|p| !windows_path_is_protected(p))
            {
                return bad(format!(
                    "engine_app_paths entry {p:?} is not under a protected directory ({}): a user-writable \
                     executable would let any user process take over the engine exemption",
                    "C:\\Program Files, C:\\Program Files (x86), C:\\Windows"
                ));
            }
        }
        if let Some(d) = &self.state_dir {
            validate_abs_path(d, "state_dir")?;
        }
        Ok(())
    }

    /// Checks that need the host's account database (Unix): none of the controller accounts may be a member of
    /// a pinned engine group (a controller whose primary or supplementary group is the engine gid would have
    /// all its traffic matched by `meta skgid <engine> accept`). `passwd` / `group` are the file contents
    /// (`/etc/passwd`, `/etc/group`); unknown uids are ignored (nothing to check).
    pub fn validate_accounts(&self, passwd: &str, group: &str) -> crate::error::Result<()> {
        if self.engine_gids.is_empty() {
            return Ok(());
        }
        for uid in &self.allowed_uids {
            let mut gids: Vec<u32> = vec![];
            let mut name: Option<&str> = None;
            for l in passwd.lines() {
                let f: Vec<&str> = l.split(':').collect();
                if f.len() >= 4 && f[2].parse::<u32>().ok() == Some(*uid) {
                    name = Some(f[0]);
                    if let Ok(g) = f[3].parse::<u32>() {
                        gids.push(g);
                    }
                }
            }
            if let Some(n) = name {
                for l in group.lines() {
                    let f: Vec<&str> = l.split(':').collect();
                    if f.len() >= 4 && f[3].split(',').any(|m| m == n) {
                        if let Ok(g) = f[2].parse::<u32>() {
                            gids.push(g);
                        }
                    }
                }
            }
            if let Some(g) = gids.iter().find(|g| self.engine_gids.contains(g)) {
                return Err(crate::error::NetdError::Invalid(format!(
                    "netd.json: controller uid {uid} belongs to group {g}, which is pinned as the engine group: \
                     all of that user's traffic would be exempt from the kill switch"
                )));
            }
        }
        Ok(())
    }

    pub fn load(path: &std::path::Path) -> crate::error::Result<Self> {
        let b = std::fs::read(path)?;
        serde_json::from_slice(&b).map_err(|e| {
            crate::error::NetdError::Invalid(format!("config {}: {e}", path.display()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned() -> NetdConfig {
        NetdConfig {
            allowed_uids: vec![1000],
            engine_uids: vec![4711],
            ..Default::default()
        }
    }

    #[test]
    fn default_config_is_not_servable_with_protection_on() {
        // ip_protection defaults to true: no pin = refuse to start
        let e = NetdConfig::default().validate().unwrap_err().to_string();
        assert!(e.contains("no engine identity is pinned"), "{e}");
        pinned().validate().unwrap();
        // the relaxed entry (mock/dry-run) does not demand a pin
        NetdConfig::default().validate_relaxed().unwrap();
    }

    #[test]
    fn controller_and_engine_accounts_must_be_disjoint() {
        let mut c = pinned();
        c.engine_uids = vec![1000];
        let e = c.validate().unwrap_err().to_string();
        assert!(
            e.contains("both an allowed controller and the pinned engine"),
            "{e}"
        );
        // also for the relaxed entry: overlap is never acceptable
        assert!(c.validate_relaxed().is_err());
        // ... and with protection off
        c.ip_protection = false;
        assert!(c.validate().is_err());
    }

    #[test]
    fn engine_group_must_not_contain_a_controller() {
        let mut c = pinned();
        c.engine_uids.clear();
        c.engine_gids = vec![971];
        c.validate().unwrap();
        let passwd = "root:x:0:0::/root:/bin/sh\nmax:x:1000:1000::/home/max:/bin/sh\ncirq:x:4711:971::/:/bin/false\n";
        let group = "max:x:1000:\ncirq:x:971:\nextra:x:972:max\n";
        c.validate_accounts(passwd, group).unwrap();
        // controller's PRIMARY group is the engine group
        let passwd2 = passwd.replace("max:x:1000:1000", "max:x:1000:971");
        assert!(c.validate_accounts(&passwd2, group).is_err());
        // controller is a SUPPLEMENTARY member
        let group2 = "max:x:1000:\ncirq:x:971:max\n";
        assert!(c.validate_accounts(passwd, group2).is_err());
    }

    #[test]
    fn root_cannot_be_the_engine() {
        let mut c = pinned();
        c.engine_uids = vec![0];
        assert!(c.validate().is_err());
    }

    #[test]
    fn windows_engine_paths_must_be_protected() {
        assert!(windows_path_is_protected(
            r"C:\Program Files\Cirquora\engine.exe"
        ));
        assert!(windows_path_is_protected(
            r"c:/program files (x86)/Cirquora/engine.exe"
        ));
        assert!(windows_path_is_protected(
            r"C:\Windows\System32\svchost.exe"
        ));
        assert!(!windows_path_is_protected(
            r"C:\Users\max\AppData\Local\Cirquora\engine.exe"
        ));
        assert!(!windows_path_is_protected(
            r"C:\ProgramData\Cirquora\engine.exe"
        ));
        assert!(!windows_path_is_protected(
            r"C:\Program Files Evil\engine.exe"
        ));
        let mut c = NetdConfig {
            engine_app_paths: vec![r"C:\Users\max\AppData\Local\Cirquora\engine.exe".into()],
            ..Default::default()
        };
        let e = c.validate_relaxed().unwrap_err().to_string();
        assert!(e.contains("protected directory"), "{e}");
        c.engine_app_paths = vec![r"C:\Program Files\Cirquora\engine.exe".into()];
        c.validate_relaxed().unwrap();
    }

    #[test]
    fn unknown_fields_are_refused_and_new_knobs_parse() {
        let c: NetdConfig = serde_json::from_str(
            r#"{"allowed_uids":[1000],"engine_uids":[4711],"engine_egress":"relays_only","lan_scope":"on_link","reconcile_fast_ms":250,"require_off_confirmation":false}"#,
        )
        .unwrap();
        assert_eq!(c.engine_egress, EngineEgress::RelaysOnly);
        assert_eq!(c.lan_scope, LanScope::OnLink);
        assert!(!c.require_off_confirmation);
        assert!(serde_json::from_str::<NetdConfig>(r#"{"bogus":1}"#).is_err());
        // an empty file is a config with the safe defaults
        let d: NetdConfig = serde_json::from_str("{}").unwrap();
        assert!(d.ip_protection && d.require_off_confirmation);
    }
}
