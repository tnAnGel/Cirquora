//! File-descriptor budget (`RLIMIT_NOFILE`).
//!
//! Every endpoint holds a listening socket and every connection holds sockets, so the default
//! soft limit (256 on macOS, 1024 on most Linux) is far too low for the advertised 1000 endpoints.
//! At startup the soft limit is raised to the hard limit (capped at [`MAX_RAISE`]) using the safe
//! `rlimit` crate (no `unsafe` in this repo), and the configured `max_endpoints` is checked
//! against the result so the failure is one clear message instead of `EMFILE` at the 250th bind.
//! Windows has no per-process descriptor limit for sockets; everything here is a no-op there.

use cirquora_core::{CirquoraError, Result};

/// Upper bound of the raise (some systems report an "unlimited" hard limit).
pub const MAX_RAISE: u64 = 65_535;
/// Descriptors reserved for everything that is not an endpoint listener: database, Tor state,
/// IPC, logs, the engine's own sockets.
pub const FD_OVERHEAD: u64 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NofileLimit {
    pub soft: u64,
    pub hard: u64,
}

impl NofileLimit {
    pub const UNLIMITED: NofileLimit = NofileLimit {
        soft: u64::MAX,
        hard: u64::MAX,
    };
}

/// Descriptors needed to hold `max_endpoints` listeners plus the fixed overhead.
pub fn required_fds(max_endpoints: u32) -> u64 {
    u64::from(max_endpoints) + FD_OVERHEAD
}

/// Raise the soft limit towards the hard limit; returns the limits in effect afterwards.
/// Never fails: on error the current limits are returned and a warning is logged.
#[cfg(unix)]
pub fn raise_nofile_limit() -> NofileLimit {
    use rlimit::Resource;
    let read = || {
        Resource::NOFILE
            .get()
            .map(|(soft, hard)| NofileLimit { soft, hard })
    };
    let before = match read() {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(error = %e, "cannot read RLIMIT_NOFILE");
            return NofileLimit::UNLIMITED;
        }
    };
    if before.soft >= MAX_RAISE {
        return before;
    }
    // `increase_nofile_limit` also copes with the macOS OPEN_MAX quirk.
    match rlimit::increase_nofile_limit(MAX_RAISE) {
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "cannot raise RLIMIT_NOFILE"),
    }
    let after = read().unwrap_or(before);
    tracing::info!(
        before = before.soft,
        soft = after.soft,
        hard = after.hard,
        "file descriptor limit"
    );
    after
}

#[cfg(not(unix))]
pub fn raise_nofile_limit() -> NofileLimit {
    NofileLimit::UNLIMITED
}

/// Error when `max_endpoints` cannot fit into the descriptor limit.
pub fn ensure_capacity(limit: NofileLimit, max_endpoints: u32) -> Result<()> {
    let need = required_fds(max_endpoints);
    if limit.soft >= need {
        return Ok(());
    }
    let hint = if limit.hard > limit.soft {
        "raise it with `ulimit -n` (or LimitNOFILE= for a systemd unit)"
    } else {
        "the hard limit is the cap: raise it in /etc/security/limits.conf, launchd or the systemd unit"
    };
    Err(CirquoraError::LimitExceeded(format!(
        "limits.max_endpoints = {max_endpoints} needs about {need} file descriptors but the OS \
         allows only {} (hard {}); lower limits.max_endpoints or {hint}",
        limit.soft, limit.hard
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_check() {
        let l = NofileLimit {
            soft: 1024,
            hard: 4096,
        };
        assert!(ensure_capacity(l, 500).is_ok());
        let e = ensure_capacity(l, 1000).unwrap_err().to_string();
        assert!(e.contains("max_endpoints") && e.contains("ulimit"), "{e}");
        let capped = NofileLimit {
            soft: 256,
            hard: 256,
        };
        assert!(ensure_capacity(capped, 1000)
            .unwrap_err()
            .to_string()
            .contains("hard limit"));
        assert!(ensure_capacity(NofileLimit::UNLIMITED, 100_000).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn raise_is_monotonic() {
        let a = raise_nofile_limit();
        let b = raise_nofile_limit();
        assert!(b.soft >= a.soft.min(MAX_RAISE) || b.soft == a.soft);
    }
}
