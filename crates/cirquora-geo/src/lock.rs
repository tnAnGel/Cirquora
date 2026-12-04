//! Cross-process "one updater per data directory" lock: an exclusively created `update.lock`
//! holding the owner's PID. Portable (no platform locking API) and self-healing: a lock whose file
//! is older than `stale_after` (a crashed owner) is taken over.

use crate::error::{GeoError, Result};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) const LOCK_NAME: &str = "update.lock";

pub(crate) struct UpdateLock {
    path: PathBuf,
}

impl UpdateLock {
    pub(crate) fn try_acquire(dir: &Path, stale_after: Duration) -> Result<UpdateLock> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(LOCK_NAME);
        for _ in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    let _ = writeln!(f, "{}", std::process::id());
                    return Ok(UpdateLock { path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let age = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok());
                    match age {
                        // Unknown age (clock skew, metadata error) counts as fresh: when in doubt,
                        // do not run two updaters.
                        Some(a) if a > stale_after => {
                            let _ = std::fs::remove_file(&path);
                        }
                        _ => return Err(GeoError::Locked),
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(GeoError::Locked)
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
