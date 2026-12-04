//! Privilege separation of whole-system mode (`docs/system-mode-architecture.md` section 13).
//!
//! Three identities, pairwise distinct, fixed at install time in two root-owned files:
//!
//! | role | account (Linux / macOS / Windows) | may do |
//! |---|---|---|
//! | **engine** (+ data plane) | `cirquora-tor` / `_cirquora` / virtual service account, pinned by exe path | Tor, lanes, tunstack, DNS; the ONLY process the kill switch exempts; talks to the **gateway** only |
//! | **controller** (gateway) | `cirquora-ctl` / `_cirquora_gw` / virtual service account | the only peer of `cirquora-netd` (`netd.json: allowed_uids`); forwards the engine's safe requests, executes the unsafe ones only under a user grant |
//! | **interactive user(s)** | the installing user(s) | ask the engine daemon (IPC) and grant "protection off" / "restore" to the gateway; are NOT netd peers |
//!
//! `service.json` ([`ServiceConfig`]) holds the three sets plus socket paths. [`ServiceConfig::validate`] is the
//! install-time invariant, checked again by every process at start-up: the sets are pairwise disjoint, none contains
//! uid 0, none is empty. [`ServiceConfig::cross_check_netd`] checks it against `netd.json` (`allowed_uids` = the
//! controller, `engine_uids` = the engine). The engine identity of a process is derived from the process itself
//! ([`own_identity`]), never from a directory owner ([`verify_engine_identity`] refuses everything else).

use cirquora_netd::config::{IdentityPin, NetdConfig};
use cirquora_netd::ProcessIdentity;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Why a service configuration or a process identity is refused. Always fail closed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ServiceError {
    #[error("service.json: {0}")]
    Config(String),
    #[error("engine identity: {0}")]
    Identity(String),
    #[error("{path}: {why}")]
    Untrusted { path: String, why: String },
    #[error("io: {0}")]
    Io(String),
}

type Result<T> = std::result::Result<T, ServiceError>;

fn cfg_err<T>(m: impl Into<String>) -> Result<T> {
    Err(ServiceError::Config(m.into()))
}

/// `service.json`, written by the installer, root-owned, never by a daemon.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceConfig {
    /// Unix: the engine account (also `netd.json: engine_uids`).
    pub engine_uids: Vec<u32>,
    /// Unix: the controller/gateway account (also `netd.json: allowed_uids`).
    pub controller_uids: Vec<u32>,
    /// Unix: the interactive user(s) allowed to use the engine daemon's IPC and to grant "protection off".
    pub user_uids: Vec<u32>,
    /// Windows: SIDs of the same three roles (pipe DACLs, `netd.json: allowed_sids`).
    pub engine_sids: Vec<String>,
    pub controller_sids: Vec<String>,
    pub user_sids: Vec<String>,
    /// Windows: the engine executable (pinned in `netd.json: engine_app_paths`), under `Program Files`.
    pub engine_app_paths: Vec<String>,
    /// Path of the helper's `netd.json` (the pin is read from it). Default: the platform path.
    pub netd_config: Option<String>,
    /// Engine daemon IPC socket (interactive users connect here).
    pub ipc_socket: Option<String>,
    /// Gateway socket speaking the netd protocol (the engine connects here instead of to the helper).
    pub gateway_socket: Option<String>,
    /// Gateway control socket (interactive users send grants here).
    pub control_socket: Option<String>,
    /// The real helper socket (the gateway connects here).
    pub netd_socket: Option<String>,
}

pub fn default_service_config_path() -> &'static str {
    if cfg!(windows) {
        r"C:\Program Files\Cirquora\service.json"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/Cirquora/service.json"
    } else {
        "/etc/cirquora/service.json"
    }
}

pub fn default_ipc_socket() -> &'static str {
    // macOS: /var/run is rebuilt at boot and a service account cannot create its own directory there, so the
    // three sockets live in persistent root-created directories of Application Support (the installer makes them).
    if cfg!(target_os = "macos") {
        "/Library/Application Support/Cirquora/engine/daemon.sock"
    } else {
        "/run/cirquora/daemon.sock"
    }
}
pub fn default_gateway_socket() -> &'static str {
    if cfg!(target_os = "macos") {
        "/Library/Application Support/Cirquora/gateway/gateway.sock"
    } else {
        "/run/cirquora-gateway/gateway.sock"
    }
}
pub fn default_control_socket() -> &'static str {
    if cfg!(target_os = "macos") {
        "/Library/Application Support/Cirquora/control/control.sock"
    } else {
        "/run/cirquora-control/control.sock"
    }
}

fn dup_sid(v: &[String]) -> bool {
    let mut s: Vec<String> = v.iter().map(|x| x.to_ascii_uppercase()).collect();
    s.sort();
    s.windows(2).any(|w| w[0] == w[1])
}
fn overlap_u(a: &[u32], b: &[u32]) -> Option<u32> {
    a.iter().copied().find(|x| b.contains(x))
}
fn overlap_s(a: &[String], b: &[String]) -> Option<String> {
    a.iter()
        .find(|x| b.iter().any(|y| y.eq_ignore_ascii_case(x)))
        .cloned()
}

impl ServiceConfig {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let c: Self =
            serde_json::from_slice(bytes).map_err(|e| ServiceError::Config(e.to_string()))?;
        c.validate()?;
        Ok(c)
    }

    pub fn ipc_socket(&self) -> String {
        self.ipc_socket
            .clone()
            .unwrap_or_else(|| default_ipc_socket().into())
    }
    pub fn gateway_socket(&self) -> String {
        self.gateway_socket
            .clone()
            .unwrap_or_else(|| default_gateway_socket().into())
    }
    pub fn control_socket(&self) -> String {
        self.control_socket
            .clone()
            .unwrap_or_else(|| default_control_socket().into())
    }
    pub fn netd_socket(&self) -> String {
        self.netd_socket
            .clone()
            .unwrap_or_else(|| cirquora_netd::config::default_socket().into())
    }
    pub fn netd_config_path(&self) -> PathBuf {
        PathBuf::from(
            self.netd_config
                .clone()
                .unwrap_or_else(|| cirquora_netd::config::default_config_path().into()),
        )
    }

    /// The install-time invariant. The three roles are separate identities:
    /// * each role is configured (the engine by uid or, on Windows, by exe path; controller and users by uid or SID),
    /// * nobody is uid 0 (root is not a role: it would exempt every root process, or be the user),
    /// * the sets are pairwise disjoint: the engine is never a netd peer (T10: a compromised engine must not be
    ///   able to talk to the helper), the controller never runs the data plane, and an interactive user is never
    ///   the engine (that is the flaw this design removes).
    pub fn validate(&self) -> Result<()> {
        if self.engine_uids.is_empty() && self.engine_app_paths.is_empty() {
            return cfg_err("no engine identity (engine_uids / engine_app_paths): the kill switch would have nobody to exempt");
        }
        if self.controller_uids.is_empty() && self.controller_sids.is_empty() {
            return cfg_err("no controller identity (controller_uids / controller_sids)");
        }
        if self.user_uids.is_empty() && self.user_sids.is_empty() {
            return cfg_err(
                "no interactive user (user_uids / user_sids): nobody could use the service",
            );
        }
        for (n, v) in [
            ("engine_uids", &self.engine_uids),
            ("controller_uids", &self.controller_uids),
            ("user_uids", &self.user_uids),
        ] {
            if v.contains(&0) {
                return cfg_err(format!("{n} contains uid 0 (root is not a role)"));
            }
        }
        for (n, v) in [
            ("engine_sids", &self.engine_sids),
            ("controller_sids", &self.controller_sids),
            ("user_sids", &self.user_sids),
        ] {
            if let Some(b) = v.iter().find(|s| !s.starts_with("S-1-")) {
                return cfg_err(format!("{n}: {b:?} is not a SID"));
            }
            if dup_sid(v) {
                return cfg_err(format!("{n}: duplicate SID"));
            }
        }
        for (a, b, na, nb) in [
            (
                &self.engine_uids,
                &self.controller_uids,
                "engine_uids",
                "controller_uids",
            ),
            (
                &self.engine_uids,
                &self.user_uids,
                "engine_uids",
                "user_uids",
            ),
            (
                &self.controller_uids,
                &self.user_uids,
                "controller_uids",
                "user_uids",
            ),
        ] {
            if let Some(u) = overlap_u(a, b) {
                return cfg_err(format!(
                    "uid {u} is in both {na} and {nb}: the roles must be distinct accounts"
                ));
            }
        }
        for (a, b, na, nb) in [
            (
                &self.engine_sids,
                &self.controller_sids,
                "engine_sids",
                "controller_sids",
            ),
            (
                &self.engine_sids,
                &self.user_sids,
                "engine_sids",
                "user_sids",
            ),
            (
                &self.controller_sids,
                &self.user_sids,
                "controller_sids",
                "user_sids",
            ),
        ] {
            if let Some(s) = overlap_s(a, b) {
                return cfg_err(format!(
                    "SID {s} is in both {na} and {nb}: the roles must be distinct accounts"
                ));
            }
        }
        for p in &self.engine_app_paths {
            if !(p.starts_with('/') || p.get(1..3) == Some(":\\")) || p.contains("..") {
                return cfg_err(format!(
                    "engine_app_paths entry {p:?} is not an absolute path"
                ));
            }
        }
        Ok(())
    }

    /// Consistency with the helper's `netd.json`: the helper's peers are exactly the controller, its pin is
    /// exactly the engine, the two never intersect (the helper enforces the same in `NetdConfig::validate`; checked here
    /// too because the gateway must not run against a helper that would let the engine in), and no interactive
    /// user is a helper peer.
    pub fn cross_check_netd(&self, netd: &NetdConfig) -> Result<()> {
        let same_u = |a: &[u32], b: &[u32]| a.len() == b.len() && a.iter().all(|x| b.contains(x));
        let same_s = |a: &[String], b: &[String]| {
            a.len() == b.len()
                && a.iter()
                    .all(|x| b.iter().any(|y| y.eq_ignore_ascii_case(x)))
        };
        if !same_u(&netd.allowed_uids, &self.controller_uids)
            || !same_s(&netd.allowed_sids, &self.controller_sids)
        {
            return cfg_err("netd.json allowed_uids/allowed_sids must be exactly the controller identity of service.json (the helper's only peer)");
        }
        if !same_u(&netd.engine_uids, &self.engine_uids)
            || !same_s(&netd.engine_app_paths, &self.engine_app_paths)
        {
            return cfg_err("netd.json engine_uids/engine_app_paths must be exactly the engine identity of service.json");
        }
        if let Some(u) = overlap_u(&netd.allowed_uids, &netd.engine_uids) {
            return cfg_err(format!(
                "netd.json: uid {u} is both a helper peer and the engine (the engine could call the helper)"
            ));
        }
        if let Some(u) = overlap_u(&netd.allowed_uids, &self.user_uids) {
            return cfg_err(format!(
                "netd.json: interactive user uid {u} is a helper peer (users go through the gateway, not the helper)"
            ));
        }
        if let Some(s) = overlap_s(&netd.allowed_sids, &self.user_sids) {
            return cfg_err(format!(
                "netd.json: interactive user SID {s} is a helper peer"
            ));
        }
        Ok(())
    }

    /// The pin as the helper holds it (from `netd.json`).
    pub fn pin_of(netd: &NetdConfig) -> IdentityPin {
        netd.identity_pin()
    }
}

// ------------------------------------------------------------------------------------------ trusted files

/// Unix: read a root-owned, non-writable config file and the chain of directories above it. `trusted_uid` is 0 in
/// production (tests pass their own uid). Refuses symlinks at the final component, group/other-writable files or
/// directories and foreign owners; on non-unix this returns the bytes after a plain read (the Windows installer
/// sets the ACL; checking a DACL is not done here).
pub fn read_trusted(path: &Path, trusted_uid: u32) -> Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let untrusted = |why: String| ServiceError::Untrusted {
            path: path.display().to_string(),
            why,
        };
        let real = std::fs::canonicalize(path)
            .map_err(|e| ServiceError::Io(format!("{}: {e}", path.display())))?;
        let mut cur = real.parent();
        while let Some(d) = cur {
            let m = std::fs::metadata(d).map_err(|e| ServiceError::Io(e.to_string()))?;
            // Group/other-writable ancestors are refused, except a STICKY one (like /tmp): there only the owner of
            // an entry (here: the trusted uid, checked on the file itself) can remove or rename it.
            if m.mode() & 0o022 != 0 && m.mode() & 0o1000 == 0 {
                return Err(untrusted(format!(
                    "directory {} is group/other-writable",
                    d.display()
                )));
            }
            if m.uid() != trusted_uid && m.uid() != 0 {
                return Err(untrusted(format!(
                    "directory {} is owned by uid {}",
                    d.display(),
                    m.uid()
                )));
            }
            cur = d.parent();
        }
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&real)
            .map_err(|e| ServiceError::Io(format!("{}: {e}", real.display())))?;
        let m = f.metadata().map_err(|e| ServiceError::Io(e.to_string()))?;
        if !m.is_file() {
            return Err(untrusted("not a regular file".into()));
        }
        if m.uid() != trusted_uid {
            return Err(untrusted(format!(
                "owned by uid {} (expected {trusted_uid})",
                m.uid()
            )));
        }
        if m.mode() & 0o022 != 0 {
            return Err(untrusted(format!(
                "writable by group/other (mode {:o})",
                m.mode() & 0o7777
            )));
        }
        use std::io::Read;
        let mut b = Vec::new();
        (&f).take(1 << 20)
            .read_to_end(&mut b)
            .map_err(|e| ServiceError::Io(e.to_string()))?;
        Ok(b)
    }
    #[cfg(not(unix))]
    {
        let _ = trusted_uid;
        std::fs::read(path).map_err(|e| ServiceError::Io(format!("{}: {e}", path.display())))
    }
}

impl ServiceConfig {
    /// Load and validate `service.json` from a root-owned location.
    pub fn load(path: &Path) -> Result<Self> {
        Self::load_as(path, 0)
    }
    pub fn load_as(path: &Path, trusted_uid: u32) -> Result<Self> {
        Self::parse(&read_trusted(path, trusted_uid)?)
    }
}

/// Where a process learns the helper's pinned engine identity. Production: the root-owned `netd.json`
/// ([`NetdConfigPin`]). TODO: an additive `pin` field in the helper's `hello`/`status` answer would make
/// this independent of the file; until it exists the file is the only source, and an unreadable or untrusted file
/// means "no pin" = fail closed.
pub trait PinSource: Send + Sync {
    fn pin(&self) -> Result<IdentityPin>;
}

pub struct NetdConfigPin {
    pub path: PathBuf,
    pub trusted_uid: u32,
}

impl NetdConfigPin {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            trusted_uid: 0,
        }
    }
    pub fn load_config(&self) -> Result<NetdConfig> {
        let b = read_trusted(&self.path, self.trusted_uid)?;
        serde_json::from_slice(&b).map_err(|e| ServiceError::Config(format!("netd.json: {e}")))
    }
}

impl PinSource for NetdConfigPin {
    fn pin(&self) -> Result<IdentityPin> {
        Ok(self.load_config()?.identity_pin())
    }
}

/// A fixed pin (tests, or a value already read).
pub struct StaticPin(pub IdentityPin);
impl PinSource for StaticPin {
    fn pin(&self) -> Result<IdentityPin> {
        Ok(self.0.clone())
    }
}

// ------------------------------------------------------------------------------------------ identity

/// The identity THIS process presents to the kill switch: what the OS says it is, never what a directory's owner
/// says. Unix: the effective uid only (the helper's pin check rejects a `gid`/`app_path` that was not pinned).
/// Windows: the executable path (WFP app id), absolute and canonical.
pub fn own_identity() -> std::io::Result<ProcessIdentity> {
    let mut id = ProcessIdentity::default();
    #[cfg(unix)]
    {
        id.uid = Some(rustix::process::geteuid().as_raw());
    }
    #[cfg(not(unix))]
    {
        let p = std::env::current_exe()?.canonicalize()?;
        id.app_path = p
            .to_str()
            .map(|s| s.trim_start_matches(r"\\?\").to_string());
    }
    Ok(id)
}

/// The engine daemon's start-up check. `own` is what the process reports in its plan. Refused (fail closed) unless
/// all hold: the pin exists; `own` is a unix uid that is not 0 / a Windows app path; it is one of the install's
/// engine identities; it is NOT a controller or an interactive user; and the helper's own pin check accepts it.
pub fn verify_engine_identity(
    own: &ProcessIdentity,
    svc: &ServiceConfig,
    pin: &IdentityPin,
) -> Result<()> {
    let bad = |m: String| Err(ServiceError::Identity(m));
    svc.validate()?;
    if pin.is_empty() {
        return bad("the helper pins no engine identity (netd.json engine_uids / engine_app_paths): refusing to run the data plane".into());
    }
    if own.uid.is_none() && own.app_path.is_none() {
        return bad("this process has no identity to report".into());
    }
    if let Some(u) = own.uid {
        if u == 0 {
            return bad("running as root: root is never an engine identity".into());
        }
        if !svc.engine_uids.contains(&u) {
            return bad(format!(
                "this process runs as uid {u}, which is not the engine account of service.json {:?}: start it through the installed service",
                svc.engine_uids
            ));
        }
        if svc.controller_uids.contains(&u) || svc.user_uids.contains(&u) {
            return bad(format!(
                "uid {u} is also a controller or an interactive user"
            ));
        }
    }
    if let Some(p) = &own.app_path {
        if !svc
            .engine_app_paths
            .iter()
            .any(|a| a.eq_ignore_ascii_case(p))
        {
            return bad(format!(
                "executable {p} is not one of the engine paths of service.json"
            ));
        }
    }
    pin.check(own)
        .map_err(|e| ServiceError::Identity(e.to_string()))?;
    Ok(())
}

/// The controller's start-up check (the gateway): runs as one of `controller_uids`, never as an engine or a user.
pub fn verify_controller_identity(own: &ProcessIdentity, svc: &ServiceConfig) -> Result<()> {
    svc.validate()?;
    match own.uid {
        Some(0) => Err(ServiceError::Identity(
            "the gateway must not run as root".into(),
        )),
        Some(u) if svc.controller_uids.contains(&u) => Ok(()),
        Some(u) => Err(ServiceError::Identity(format!(
            "this process runs as uid {u}, not the controller account {:?}",
            svc.controller_uids
        ))),
        None => Err(ServiceError::Identity(
            "no uid: the gateway transport is not implemented on this platform".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn cfg() -> ServiceConfig {
        ServiceConfig {
            engine_uids: vec![301],
            controller_uids: vec![302],
            user_uids: vec![1000],
            ..Default::default()
        }
    }
    fn netd() -> NetdConfig {
        NetdConfig {
            allowed_uids: vec![302],
            engine_uids: vec![301],
            ..Default::default()
        }
    }
    fn uid(u: u32) -> ProcessIdentity {
        ProcessIdentity {
            uid: Some(u),
            ..Default::default()
        }
    }

    #[test]
    fn valid_config_passes_and_roundtrips() {
        assert!(cfg().validate().is_ok());
        let j = serde_json::to_vec(&cfg()).unwrap();
        assert_eq!(ServiceConfig::parse(&j).unwrap(), cfg());
        assert!(
            ServiceConfig::parse(b"{\"engine_uids\":[1],\"bogus\":1}").is_err(),
            "unknown field"
        );
    }

    #[test]
    fn roles_must_be_distinct_nonempty_and_not_root() {
        let mut c = cfg();
        c.user_uids = vec![301];
        assert!(
            c.validate().unwrap_err().to_string().contains("distinct"),
            "user == engine (the flaw this design removes)"
        );
        let mut c = cfg();
        c.controller_uids = vec![301];
        assert!(c.validate().is_err(), "controller == engine");
        let mut c = cfg();
        c.user_uids = vec![302];
        assert!(c.validate().is_err(), "controller == user");
        for f in [
            |c: &mut ServiceConfig| c.engine_uids.clear(),
            |c: &mut ServiceConfig| c.controller_uids.clear(),
            |c: &mut ServiceConfig| c.user_uids.clear(),
            |c: &mut ServiceConfig| c.engine_uids = vec![0],
            |c: &mut ServiceConfig| c.user_uids = vec![0],
            |c: &mut ServiceConfig| c.controller_uids = vec![0],
        ] {
            let mut c = cfg();
            f(&mut c);
            assert!(c.validate().is_err());
        }
        let mut c = cfg();
        c.engine_sids = vec!["S-1-5-80-1".into()];
        c.controller_sids = vec!["s-1-5-80-1".into()];
        assert!(c.validate().is_err(), "SID overlap is case-insensitive");
    }

    #[test]
    fn netd_json_must_mirror_the_roles() {
        let c = cfg();
        assert!(c.cross_check_netd(&netd()).is_ok());
        // the engine is a helper peer: the engine could call the helper
        let mut n = netd();
        n.allowed_uids = vec![302, 301];
        assert!(c.cross_check_netd(&n).is_err());
        // the interactive user is a helper peer
        let mut n = netd();
        n.allowed_uids = vec![302, 1000];
        assert!(c.cross_check_netd(&n).is_err());
        // an empty pin
        let mut n = netd();
        n.engine_uids.clear();
        assert!(c.cross_check_netd(&n).is_err());
        // the pin names the user (the unsafe workaround)
        let mut n = netd();
        n.engine_uids = vec![1000];
        assert!(c.cross_check_netd(&n).is_err());
    }

    #[test]
    fn engine_identity_derivation_and_refusal() {
        let c = cfg();
        let pin = netd().identity_pin();
        // the engine account passes
        assert!(verify_engine_identity(&uid(301), &c, &pin).is_ok());
        // the interactive user is refused (the case this design prevents)
        let e = verify_engine_identity(&uid(1000), &c, &pin)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not the engine account"), "{e}");
        // the controller and root are refused
        assert!(verify_engine_identity(&uid(302), &c, &pin).is_err());
        assert!(verify_engine_identity(&uid(0), &c, &pin).is_err());
        // no pin at all: fail closed
        assert!(verify_engine_identity(&uid(301), &c, &IdentityPin::default()).is_err());
        // a pin that does not contain the engine: refused by the helper's own rule
        let other = IdentityPin {
            uids: vec![999],
            ..Default::default()
        };
        assert!(verify_engine_identity(&uid(301), &c, &other).is_err());
        // nothing to report
        assert!(verify_engine_identity(&ProcessIdentity::default(), &c, &pin).is_err());
        // an unpinned gid in the plan is refused by the pin check
        let id = ProcessIdentity {
            uid: Some(301),
            gid: Some(301),
            ..Default::default()
        };
        assert!(verify_engine_identity(&id, &c, &pin).is_err());
    }

    #[test]
    fn controller_identity() {
        let c = cfg();
        assert!(verify_controller_identity(&uid(302), &c).is_ok());
        assert!(verify_controller_identity(&uid(301), &c).is_err());
        assert!(verify_controller_identity(&uid(1000), &c).is_err());
        assert!(verify_controller_identity(&uid(0), &c).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn own_identity_is_the_effective_uid_not_a_directory_owner() {
        let id = own_identity().unwrap();
        assert_eq!(id.uid, Some(rustix::process::geteuid().as_raw()));
        assert!(id.gid.is_none() && id.app_path.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn trusted_file_loading_checks_owner_and_mode() {
        use std::os::unix::fs::PermissionsExt;
        let me = rustix::process::geteuid().as_raw();
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let p = d.path().join("service.json");
        std::fs::write(&p, serde_json::to_vec(&cfg()).unwrap()).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(ServiceConfig::load_as(&p, me).is_ok());
        // wrong trusted owner
        assert!(ServiceConfig::load_as(&p, me + 1).is_err());
        // group/other writable file
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o664)).unwrap();
        assert!(ServiceConfig::load_as(&p, me).is_err());
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        // group-writable parent
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o775)).unwrap();
        assert!(ServiceConfig::load_as(&p, me).is_err());
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        // invalid content is refused even if the file is trusted
        std::fs::write(
            &p,
            b"{\"engine_uids\":[1],\"controller_uids\":[1],\"user_uids\":[2]}",
        )
        .unwrap();
        assert!(
            ServiceConfig::load_as(&p, me).is_err(),
            "engine == controller"
        );
    }
}
