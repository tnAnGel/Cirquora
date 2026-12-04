//! Platform data directory and path-traversal-safe handling of user-supplied paths.

use cirquora_core::{CirquoraError, Result};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// Environment override for the data directory.
pub const DATA_DIR_ENV: &str = "CIRQUORA_DATA_DIR";

#[cfg(any(target_os = "macos", target_os = "windows"))]
const APP_DIR: &str = "Cirquora";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const APP_DIR: &str = "cirquora";

pub(crate) fn data_dir_from(env: Option<&OsStr>, base: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(v));
    }
    base.map(|b| b.join(APP_DIR))
        .ok_or_else(|| CirquoraError::Io("cannot determine platform data directory".into()))
}

/// macOS `~/Library/Application Support/Cirquora`, Windows `%APPDATA%\Cirquora`,
/// Linux `$XDG_DATA_HOME/cirquora` (`~/.local/share/cirquora`). `CIRQUORA_DATA_DIR` overrides.
/// Does not create the directory; see [`ensure_data_dir`].
pub fn default_data_dir() -> Result<PathBuf> {
    data_dir_from(std::env::var_os(DATA_DIR_ENV).as_deref(), dirs::data_dir())
}

/// `<data dir>/cirquora.db`.
pub fn default_db_path() -> Result<PathBuf> {
    Ok(default_data_dir()?.join("cirquora.db"))
}

/// Create the data directory (owner-only permissions on Unix) and return it.
/// Fails closed if the directory is not ours (see [`prepare_data_dir`]).
pub fn ensure_data_dir() -> Result<PathBuf> {
    let d = default_data_dir()?;
    prepare_data_dir(&d)?;
    Ok(d)
}

/// Create `dir` if missing and verify it is a private directory of the current user.
///
/// Unix policy: the directory (or the symlink leading to it) must be owned by the
/// current uid; an existing directory with group/other bits is tightened to `0700` (we own it, so
/// this is ours to fix) and the result is re-checked; a symlink is accepted only if the link
/// itself is ours (a link planted by another user in a shared parent such as `/tmp` is refused);
/// a directory owned by somebody else is refused instead of silently used. Never follows an
/// attacker-controlled link, and a failing `chmod` is an error, not ignored.
/// Windows: no-op here (the daemon applies a protected ACL to directories it creates).
pub fn prepare_data_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        unix_private_dir(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)?;
        Ok(())
    }
}

#[cfg(unix)]
fn unix_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let insecure = |why: String| {
        CirquoraError::Io(format!(
            "data directory {} is not safe to use: {why}. Choose a directory that you own \
             (CIRQUORA_DATA_DIR / --data-dir) or fix its ownership",
            dir.display()
        ))
    };
    match std::fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            match std::fs::DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => {}
                // Lost a race with another creator: verified below like any existing directory.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(e) => return Err(e.into()),
    }
    let own = own_uid_in(dir)?;
    let link = std::fs::symlink_metadata(dir)?;
    if link.file_type().is_symlink() && link.uid() != own {
        return Err(insecure(format!(
            "it is a symlink owned by uid {}, not by you (uid {own})",
            link.uid()
        )));
    }
    let md = std::fs::metadata(dir)?;
    if !md.is_dir() {
        return Err(insecure("it is not a directory".into()));
    }
    if md.uid() != own {
        return Err(insecure(format!(
            "it is owned by uid {}, not by you (uid {own})",
            md.uid()
        )));
    }
    if md.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| {
            insecure(format!(
                "mode {:o} and chmod 0700 failed: {e}",
                md.mode() & 0o7777
            ))
        })?;
        let after = std::fs::metadata(dir)?;
        if after.mode() & 0o077 != 0 {
            return Err(insecure(format!(
                "mode is {:o} and could not be tightened",
                after.mode() & 0o7777
            )));
        }
    }
    Ok(())
}

/// The effective uid, learned from the owner of a file we create inside `dir` (no libc/unsafe).
#[cfg(unix)]
fn own_uid_in(dir: &Path) -> Result<u32> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    for i in 0..8u32 {
        let probe = dir.join(format!(
            ".cirquora-uid-probe-{}-{i}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&probe)
        {
            Ok(f) => {
                let uid = f.metadata().map(|m| m.uid());
                drop(f);
                let _ = std::fs::remove_file(&probe);
                return Ok(uid?);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(CirquoraError::Io(format!(
                    "data directory {} is not writable by you: {e}",
                    dir.display()
                )))
            }
        }
    }
    Err(CirquoraError::Io("cannot determine the current uid".into()))
}

/// Resolve a user-supplied *relative* path under `base`, refusing absolute paths, `..`,
/// drive/UNC prefixes, NUL bytes and symlinks that escape `base`. `base` must exist.
pub fn resolve_user_path(base: &Path, user: &str) -> Result<PathBuf> {
    let bad = |m: &str| CirquoraError::InvalidConfig(format!("unsafe path: {m}"));
    if user.is_empty() || user.len() > 255 || user.contains('\0') {
        return Err(bad("empty, too long or contains NUL"));
    }
    // Reject Windows-style separators/drive prefixes on every OS for portability.
    if user.contains('\\') || user.as_bytes().get(1) == Some(&b':') {
        return Err(bad("backslashes and drive prefixes are not allowed"));
    }
    let rel = Path::new(user);
    let mut clean = PathBuf::new();
    for c in rel.components() {
        match c {
            Component::Normal(p) => clean.push(p),
            Component::CurDir => {}
            _ => return Err(bad("absolute paths and '..' are not allowed")),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(bad("empty path"));
    }
    let base_canon = base
        .canonicalize()
        .map_err(|e| CirquoraError::Io(format!("base directory: {e}")))?;
    let joined = base_canon.join(&clean);
    // Canonicalize the deepest existing ancestor to catch symlink escapes.
    let mut probe = joined.as_path();
    loop {
        if probe.exists() {
            let canon = probe.canonicalize()?;
            if !canon.starts_with(&base_canon) {
                return Err(bad("path escapes the base directory"));
            }
            break;
        }
        match probe.parent() {
            Some(p) => probe = p,
            None => return Err(bad("no existing ancestor")),
        }
    }
    Ok(joined)
}

#[cfg(all(test, unix))]
mod data_dir_tests {
    use super::*;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().mode() & 0o7777
    }

    #[test]
    fn creates_private_dir_and_nested_parents() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("a/b/data");
        prepare_data_dir(&d).unwrap();
        assert_eq!(mode(&d), 0o700);
        prepare_data_dir(&d).unwrap(); // idempotent
    }

    #[test]
    fn tightens_an_existing_open_directory_we_own() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("data");
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o777)).unwrap();
        prepare_data_dir(&d).unwrap();
        assert_eq!(mode(&d), 0o700);
        // no stray probe file left behind
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    }

    #[test]
    fn refuses_a_file_and_accepts_own_symlink_to_own_dir() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("file");
        std::fs::write(&f, b"x").unwrap();
        assert!(prepare_data_dir(&f).is_err());
        let real = t.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = t.path().join("link");
        symlink(&real, &link).unwrap();
        prepare_data_dir(&link).unwrap();
        assert_eq!(mode(&real), 0o700);
        let dangling = t.path().join("dangling");
        symlink(t.path().join("nowhere"), &dangling).unwrap();
        assert!(prepare_data_dir(&dangling).is_err());
    }

    #[test]
    fn refuses_a_directory_owned_by_somebody_else() {
        let t = tempfile::tempdir().unwrap();
        let own = own_uid_in(t.path()).unwrap();
        if own == 0 {
            return; // root owns everything it can reach; nothing foreign to test with
        }
        // `/usr` is root-owned and not writable by a normal user.
        let e = prepare_data_dir(Path::new("/usr")).unwrap_err().to_string();
        assert!(e.contains("not"), "{e}");
    }
}
