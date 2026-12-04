//! Hardening around `tauri-plugin-single-instance`.
//!
//! The plugin hard-codes its rendezvous socket to `/tmp/<identifier>_si.sock` (no API to move it),
//! and a second launch that can connect to *any* listener there exits silently with code 0. In a
//! shared `/tmp` another local user could therefore (a) pre-create the socket so that every Cirquora
//! launch of the victim quietly exits, or (b) connect to the real one and make it pop its window.
//! Mitigations we can apply without forking the plugin:
//! - refuse to register the plugin when the path exists but is not a socket owned by the current
//!   user (the app then starts normally, without a single-instance guard, and logs a warning);
//! - after our instance has bound the socket, restrict it to owner-only (0600; connecting to a Unix
//!   socket needs write permission, so other users can no longer poke it).
//!
//! Residual: the window between our check and the plugin's bind is not atomic. On Windows the
//! plugin uses a per-session named mutex/window and nothing is needed here.

/// Must equal `identifier` in `tauri.conf.json` (checked by a test).
pub const IDENTIFIER: &str = "dev.cirquora.app";

#[cfg(unix)]
pub fn socket_path() -> std::path::PathBuf {
    std::path::PathBuf::from(format!(
        "/tmp/{}_si.sock",
        IDENTIFIER.replace(['.', '-'], "_")
    ))
}

/// True when it is safe to hand the rendezvous path to the plugin.
pub fn may_use_plugin() -> bool {
    #[cfg(unix)]
    {
        let p = socket_path();
        let ok = path_is_ours_or_absent(&p);
        if !ok {
            tracing::warn!(
                path = %p.display(),
                "single-instance socket path exists but is not a socket owned by this user; starting without the single-instance guard"
            );
        }
        ok
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(unix)]
pub(crate) fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[cfg(unix)]
fn path_is_ours_or_absent(p: &std::path::Path) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    match std::fs::symlink_metadata(p) {
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        Ok(m) => m.file_type().is_socket() && m.uid() == euid(),
    }
}

/// Restrict the plugin's socket to the owner once it exists. The plugin binds asynchronously, so
/// retry briefly on a background thread. A no-op when the socket is not ours.
pub fn harden_socket() {
    #[cfg(unix)]
    {
        std::thread::spawn(|| {
            use std::os::unix::fs::PermissionsExt;
            let p = socket_path();
            for _ in 0..50 {
                if path_is_ours_or_absent(&p)
                    && p.exists()
                    && std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).is_ok()
                {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifier_matches_tauri_conf() {
        let conf = include_str!("../tauri.conf.json");
        let v: serde_json::Value = serde_json::from_str(conf).unwrap();
        assert_eq!(v["identifier"], IDENTIFIER);
    }

    #[cfg(unix)]
    #[test]
    fn foreign_or_non_socket_path_is_refused() {
        let d = tempfile::tempdir().unwrap();
        assert!(path_is_ours_or_absent(&d.path().join("absent.sock")));
        let f = d.path().join("plain");
        std::fs::write(&f, b"x").unwrap();
        assert!(
            !path_is_ours_or_absent(&f),
            "regular file is not our socket"
        );
        let s = d.path().join("s.sock");
        let _l = std::os::unix::net::UnixListener::bind(&s).unwrap();
        assert!(path_is_ours_or_absent(&s), "own socket is accepted");
    }
}
