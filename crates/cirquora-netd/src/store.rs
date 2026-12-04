//! Persisted protection plan: what the helper re-arms after a reboot, before any daemon runs.
//! Contains only the plan (addresses of Tor relays, interface/LAN settings): no keys or tokens.
//!
//! # Integrity and versioning (threat model V25)
//! * `protection.json` is a [`Persisted`] record: `format` (schema version), `epoch` (monotonic counter,
//!   incremented by every save) and `helper_build` (the binary that wrote it). Files of the first release
//!   (a bare plan) still load, as format 1 / epoch 0.
//! * `<dir>/epoch` holds the highest epoch ever written and is never reset (not even by `clear`). A
//!   `protection.json` with a LOWER epoch is a rolled-back or replayed copy and is refused.
//! * `<dir>/helper.version` holds the highest helper build that ever used this state. An OLDER binary refuses
//!   to read or write the state ([`NetdError::Version`]); a deliberate downgrade needs
//!   `cirquora-netd --accept-downgrade` (root, explicit).
//! * A state written by a NEWER schema than this binary understands is refused, never reinterpreted.

use crate::error::{NetdError, Result};
use crate::proto::ProtectionPlan;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

/// Schema version of `protection.json` written by this build.
pub const STATE_FORMAT: u32 = 2;

/// Monotonic build number of this helper: `major * 1_000_000 + minor * 1_000 + patch`.
pub fn helper_build() -> u64 {
    let v = env!("CARGO_PKG_VERSION");
    let core = v.split(['-', '+']).next().unwrap_or(v);
    let mut it = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    let (a, b, c) = (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    );
    a * 1_000_000 + b * 1_000 + c
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Persisted {
    pub format: u32,
    pub epoch: u64,
    pub helper_build: u64,
    pub plan: ProtectionPlan,
}

pub trait StateStore: Send + Sync {
    fn load(&self) -> Result<Option<ProtectionPlan>>;
    fn save(&self, plan: &ProtectionPlan) -> Result<()>;
    fn clear(&self) -> Result<()>;

    /// The persisted plan with its version/epoch metadata (additive; default: no metadata).
    fn load_persisted(&self) -> Result<Option<Persisted>> {
        Ok(self.load()?.map(|plan| Persisted {
            format: STATE_FORMAT,
            epoch: 0,
            helper_build: 0,
            plan,
        }))
    }
    /// Refuse to run when this binary is older than the state it would use (additive; default: ok).
    fn check_helper_version(&self) -> Result<()> {
        Ok(())
    }
}

#[derive(Default)]
pub struct MemStore(pub Mutex<Option<ProtectionPlan>>);

impl StateStore for MemStore {
    fn load(&self) -> Result<Option<ProtectionPlan>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, plan: &ProtectionPlan) -> Result<()> {
        *self.0.lock().unwrap() = Some(plan.clone());
        Ok(())
    }
    fn clear(&self) -> Result<()> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

/// `<dir>/protection.json`, written atomically (tmp + rename), mode 0600 on Unix. The directory must be
/// root-owned and not writable by others (the installer creates it); this is checked on Unix.
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
    fn file(&self) -> PathBuf {
        self.dir.join("protection.json")
    }
    fn epoch_file(&self) -> PathBuf {
        self.dir.join("epoch")
    }
    fn version_file(&self) -> PathBuf {
        self.dir.join("helper.version")
    }
    pub fn path(&self) -> PathBuf {
        self.file()
    }
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    fn read_u64(path: &std::path::Path) -> Result<u64> {
        match std::fs::read_to_string(path) {
            Ok(s) => s
                .trim()
                .parse()
                .map_err(|_| NetdError::Io(format!("corrupt state file {}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    fn write_private(&self, path: &std::path::Path, bytes: &[u8]) -> Result<()> {
        use std::io::Write;
        let tmp = path.with_extension("tmp");
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            // 0600 from the first byte: the helper may run with umask 0.
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// The state directory must be ours and closed to others (Unix). Created 0700 when missing.
    fn ensure_dir(&self) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            // Created 0700 from the start (the helper may run with umask 0).
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(&self.dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let m = std::fs::symlink_metadata(&self.dir)?;
            if !m.is_dir() {
                return Err(NetdError::Io(format!(
                    "state dir {} is not a directory",
                    self.dir.display()
                )));
            }
            let me = rustix::process::geteuid().as_raw();
            if m.uid() != me {
                return Err(NetdError::Permission(format!(
                    "state dir {} is owned by uid {}, not by the helper (uid {me})",
                    self.dir.display(),
                    m.uid()
                )));
            }
            if m.mode() & 0o022 != 0 {
                std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }

    /// Record `helper_build()` as the minimum build allowed to use this state (never lowers it).
    pub fn record_helper_version(&self) -> Result<()> {
        self.ensure_dir()?;
        let cur = Self::read_u64(&self.version_file())?;
        let me = helper_build();
        if me > cur {
            self.write_private(&self.version_file(), me.to_string().as_bytes())?;
        }
        Ok(())
    }

    /// Deliberate downgrade (`--accept-downgrade`): forget the recorded minimum build, and the epoch ratchet
    /// is kept. Only for an explicit operator action.
    pub fn accept_downgrade(&self) -> Result<()> {
        self.ensure_dir()?;
        self.write_private(&self.version_file(), helper_build().to_string().as_bytes())
    }

    fn read_persisted(&self) -> Result<Option<Persisted>> {
        let b = match std::fs::read(self.file()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let v: serde_json::Value = serde_json::from_slice(&b)
            .map_err(|e| NetdError::Io(format!("corrupt state file: {e}")))?;
        let p = if v.get("format").is_some() {
            let fmt = v.get("format").and_then(|f| f.as_u64()).unwrap_or(0);
            if fmt > STATE_FORMAT as u64 {
                return Err(NetdError::Version(format!(
                    "persisted state has format {fmt}, this helper understands up to {STATE_FORMAT}: \
                     refusing to run an older helper over newer state (downgrade)"
                )));
            }
            serde_json::from_value::<Persisted>(v)
                .map_err(|e| NetdError::Io(format!("corrupt state file: {e}")))?
        } else {
            // First release: a bare ProtectionPlan.
            let plan: ProtectionPlan = serde_json::from_value(v)
                .map_err(|e| NetdError::Io(format!("corrupt state file: {e}")))?;
            Persisted {
                format: 1,
                epoch: 0,
                helper_build: 0,
                plan,
            }
        };
        p.plan.validate()?;
        let floor = Self::read_u64(&self.epoch_file())?;
        if p.epoch < floor {
            return Err(NetdError::Order(format!(
                "persisted plan has epoch {} but epoch {floor} was already used: \
                 rolled-back or replayed state is refused",
                p.epoch
            )));
        }
        Ok(Some(p))
    }
}

impl StateStore for FileStore {
    fn check_helper_version(&self) -> Result<()> {
        let min = Self::read_u64(&self.version_file())?;
        if helper_build() < min {
            return Err(NetdError::Version(format!(
                "this helper (build {}) is older than the state it would use (build {min}): downgrade refused \
                 (run with --accept-downgrade if this is intended)",
                helper_build()
            )));
        }
        Ok(())
    }

    fn load_persisted(&self) -> Result<Option<Persisted>> {
        self.check_helper_version()?;
        self.read_persisted()
    }

    fn load(&self) -> Result<Option<ProtectionPlan>> {
        Ok(self.load_persisted()?.map(|p| p.plan))
    }

    fn save(&self, plan: &ProtectionPlan) -> Result<()> {
        self.check_helper_version()?;
        self.ensure_dir()?;
        // A future-format file must not be overwritten by an older helper (it would silently drop fields).
        let existing = match self.read_persisted() {
            Ok(e) => e.map(|p| p.epoch).unwrap_or(0),
            Err(NetdError::Version(m)) => return Err(NetdError::Version(m)),
            // Corrupt or rolled-back: the new plan replaces it, but the epoch ratchet still applies.
            Err(_) => 0,
        };
        let floor = Self::read_u64(&self.epoch_file())?;
        let epoch = existing.max(floor) + 1;
        let rec = Persisted {
            format: STATE_FORMAT,
            epoch,
            helper_build: helper_build(),
            plan: plan.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&rec).map_err(|e| NetdError::Io(e.to_string()))?;
        // Plan first, ratchet second: a crash in between leaves plan.epoch > ratchet (accepted), never the
        // reverse (which would look like a rollback).
        self.write_private(&self.file(), &bytes)?;
        self.write_private(&self.epoch_file(), epoch.to_string().as_bytes())?;
        self.record_helper_version()?;
        Ok(())
    }

    fn clear(&self) -> Result<()> {
        match std::fs::remove_file(self.file()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::validate::sample_plan;

    fn plan() -> ProtectionPlan {
        sample_plan().protection_plan(false)
    }

    #[test]
    fn save_load_roundtrip_with_monotonic_epoch() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path());
        assert!(s.load_persisted().unwrap().is_none());
        s.save(&plan()).unwrap();
        s.save(&plan()).unwrap();
        let p = s.load_persisted().unwrap().unwrap();
        assert_eq!((p.format, p.epoch), (STATE_FORMAT, 2));
        assert_eq!(p.helper_build, helper_build());
        // clear keeps the ratchet
        s.clear().unwrap();
        s.save(&plan()).unwrap();
        assert_eq!(s.load_persisted().unwrap().unwrap().epoch, 3);
    }

    #[test]
    fn rolled_back_state_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path());
        s.save(&plan()).unwrap();
        let old = std::fs::read(s.path()).unwrap();
        s.save(&plan()).unwrap();
        s.save(&plan()).unwrap();
        std::fs::write(s.path(), old).unwrap(); // replay of an older copy
        let e = s.load_persisted().unwrap_err();
        assert!(matches!(e, NetdError::Order(_)), "{e:?}");
    }

    #[test]
    fn newer_format_and_older_binary_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path());
        s.save(&plan()).unwrap();
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(s.path()).unwrap()).unwrap();
        v["format"] = (STATE_FORMAT + 1).into();
        std::fs::write(s.path(), serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(s.load(), Err(NetdError::Version(_))));
        assert!(
            matches!(s.save(&plan()), Err(NetdError::Version(_))),
            "never overwrite newer state"
        );

        // older binary than the recorded minimum
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path());
        s.save(&plan()).unwrap();
        std::fs::write(
            d.path().join("helper.version"),
            (helper_build() + 1).to_string(),
        )
        .unwrap();
        assert!(matches!(
            s.check_helper_version(),
            Err(NetdError::Version(_))
        ));
        assert!(matches!(s.load(), Err(NetdError::Version(_))));
        s.accept_downgrade().unwrap();
        assert!(s.check_helper_version().is_ok());
    }

    #[test]
    fn legacy_bare_plan_loads_as_format_1() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path());
        std::fs::write(s.path(), serde_json::to_vec(&plan()).unwrap()).unwrap();
        let p = s.load_persisted().unwrap().unwrap();
        assert_eq!((p.format, p.epoch), (1, 0));
        s.save(&plan()).unwrap(); // upgrades in place
        assert_eq!(s.load_persisted().unwrap().unwrap().format, STATE_FORMAT);
    }

    #[test]
    fn corrupt_state_is_an_error_not_none() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path());
        std::fs::write(s.path(), b"{ not json").unwrap();
        assert!(s.load().is_err());
        std::fs::write(s.path(), b"{\"tun_name\":\"x y\"}").unwrap();
        assert!(s.load().is_err());
    }

    #[test]
    fn world_writable_state_dir_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
        FileStore::new(d.path()).save(&plan()).unwrap();
        let m = std::fs::metadata(d.path()).unwrap().permissions().mode();
        assert_eq!(m & 0o022, 0);
    }
}
