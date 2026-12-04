//! Locating and vetting the `tor` binary.

use cirquora_core::{CirquoraError, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const ENV_TOR_BIN: &str = "CIRQUORA_TOR_BIN";
/// Oldest Tor we accept (needs `SOCKS_USERNAME` in STREAM events, `TAKEOWNERSHIP`, SAFECOOKIE).
pub const MIN_VERSION: (u32, u32, u32) = (0, 4, 7);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TorVersion(pub u32, pub u32, pub u32, pub u32);

/// Parse `Tor version 0.4.8.12.` (plus optional ` (git-abcdef)` / `-dev` suffixes).
pub fn parse_tor_version(output: &str) -> Option<TorVersion> {
    let line = output
        .lines()
        .find(|l| l.trim_start().starts_with("Tor version"))?;
    let v = line.trim_start().strip_prefix("Tor version")?.trim();
    let v = v.split_whitespace().next()?;
    let mut parts = [0u32; 4];
    let mut n = 0;
    for p in v.trim_end_matches('.').split('.') {
        if n == 4 {
            break;
        }
        let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            break;
        }
        parts[n] = digits.parse().ok()?;
        n += 1;
        if digits.len() != p.len() {
            break; // `12-dev`
        }
    }
    if n < 3 {
        return None;
    }
    Some(TorVersion(parts[0], parts[1], parts[2], parts[3]))
}

pub fn version_ok(v: &TorVersion) -> bool {
    (v.0, v.1, v.2) >= MIN_VERSION
}

/// Candidate resolution order: explicit config, `CIRQUORA_TOR_BIN`, then `PATH`.
/// Pure over its inputs so it can be unit-tested.
pub fn discover(
    explicit: Option<&Path>,
    env_value: Option<OsString>,
    path_var: Option<OsString>,
) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return validate_binary(p);
    }
    if let Some(v) = env_value.filter(|v| !v.is_empty()) {
        return validate_binary(Path::new(&v));
    }
    if let Some(pv) = path_var {
        for dir in std::env::split_paths(&pv) {
            // Relative PATH entries (including "") mean "current directory": never trust them.
            if !dir.is_absolute() {
                continue;
            }
            let cand = dir.join(if cfg!(windows) { "tor.exe" } else { "tor" });
            if cand.is_file() {
                if let Ok(p) = validate_binary(&cand) {
                    return Ok(p);
                }
            }
        }
    }
    Err(CirquoraError::Engine(format!(
        "tor binary not found: set CTorConfig::tor_bin, {ENV_TOR_BIN}, or install tor into PATH"
    )))
}

pub fn discover_from_env(explicit: Option<&Path>) -> Result<PathBuf> {
    discover(
        explicit,
        std::env::var_os(ENV_TOR_BIN),
        std::env::var_os("PATH"),
    )
}

/// Must be an absolute (after canonicalisation) regular, executable, not world-writable file.
pub fn validate_binary(p: &Path) -> Result<PathBuf> {
    let bad = |m: String| CirquoraError::Engine(format!("tor binary {}: {m}", p.display()));
    if p.as_os_str().is_empty() || p.to_string_lossy().chars().any(char::is_control) {
        return Err(bad("invalid path".into()));
    }
    let canon = std::fs::canonicalize(p).map_err(|e| bad(e.to_string()))?;
    let md = std::fs::metadata(&canon).map_err(|e| bad(e.to_string()))?;
    if !md.is_file() {
        return Err(bad("not a regular file".into()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = md.permissions().mode();
        if mode & 0o111 == 0 {
            return Err(bad("not executable".into()));
        }
        if mode & 0o002 != 0 {
            return Err(bad("world-writable; refusing to execute".into()));
        }
    }
    Ok(canon)
}

/// Run `tor --version` (no shell, empty environment, bounded time) and check the minimum.
pub async fn check_version(bin: &Path) -> Result<TorVersion> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--version")
        .env_clear()
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(10), cmd.output())
        .await
        .map_err(|_| CirquoraError::Timeout("tor --version".into()))??;
    let text = String::from_utf8_lossy(&out.stdout);
    let v = parse_tor_version(&text)
        .ok_or_else(|| CirquoraError::Engine("cannot parse `tor --version` output".into()))?;
    if !version_ok(&v) {
        return Err(CirquoraError::Engine(format!(
            "tor {}.{}.{}.{} is too old (need >= {}.{}.{})",
            v.0, v.1, v.2, v.3, MIN_VERSION.0, MIN_VERSION.1, MIN_VERSION.2
        )));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_tor_version("Tor version 0.4.8.12.\nTor is running on Darwin"),
            Some(TorVersion(0, 4, 8, 12))
        );
        assert_eq!(
            parse_tor_version("Tor version 0.4.9.1-alpha-dev (git-abc)."),
            Some(TorVersion(0, 4, 9, 1))
        );
        assert_eq!(
            parse_tor_version("Tor version 0.4.7.16 (git-1)"),
            Some(TorVersion(0, 4, 7, 16))
        );
        assert_eq!(parse_tor_version("nonsense"), None);
        assert_eq!(parse_tor_version("Tor version x.y"), None);
        assert!(version_ok(&TorVersion(0, 4, 8, 0)));
        assert!(version_ok(&TorVersion(0, 4, 7, 0)));
        assert!(!version_ok(&TorVersion(0, 4, 6, 99)));
        assert!(version_ok(&TorVersion(1, 0, 0, 0)));
    }

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, mode: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn priority_config_env_path() {
        let d1 = tempfile::tempdir().unwrap();
        let d2 = tempfile::tempdir().unwrap();
        let d3 = tempfile::tempdir().unwrap();
        let a = script(d1.path(), "tor", 0o755);
        let b = script(d2.path(), "tor", 0o755);
        let c = script(d3.path(), "tor", 0o755);
        let pv = std::env::join_paths([d3.path()]).unwrap();
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap();
        assert_eq!(
            discover(Some(&a), Some(b.clone().into()), Some(pv.clone())).unwrap(),
            canon(&a)
        );
        assert_eq!(
            discover(None, Some(b.clone().into()), Some(pv.clone())).unwrap(),
            canon(&b)
        );
        assert_eq!(discover(None, None, Some(pv.clone())).unwrap(), canon(&c));
        // empty env value is ignored
        assert_eq!(
            discover(None, Some("".into()), Some(pv)).unwrap(),
            canon(&c)
        );
    }

    #[cfg(unix)]
    #[test]
    fn invalid_explicit_does_not_fall_through() {
        let d = tempfile::tempdir().unwrap();
        let good = script(d.path(), "tor", 0o755);
        let pv = std::env::join_paths([d.path()]).unwrap();
        let e = discover(Some(Path::new("/nonexistent/tor")), None, Some(pv)).unwrap_err();
        assert!(e.to_string().contains("/nonexistent/tor"));
        let _ = good;
    }

    #[cfg(unix)]
    #[test]
    fn rejects_unsafe_binaries() {
        let d = tempfile::tempdir().unwrap();
        assert!(validate_binary(&script(d.path(), "noexec", 0o644)).is_err());
        assert!(validate_binary(&script(d.path(), "ww", 0o757)).is_err());
        assert!(validate_binary(d.path()).is_err()); // directory
        assert!(validate_binary(Path::new("")).is_err());
        assert!(validate_binary(&script(d.path(), "ok", 0o755)).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn relative_path_entries_ignored_and_not_found_is_error() {
        let d = tempfile::tempdir().unwrap();
        script(d.path(), "tor", 0o755);
        let pv = std::env::join_paths([Path::new("."), Path::new("")]).unwrap();
        let e = discover(None, None, Some(pv)).unwrap_err();
        assert!(e.to_string().contains("not found"));
        assert!(discover(None, None, None).is_err());
    }
}
