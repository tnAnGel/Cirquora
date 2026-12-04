use cirquora_core::{CirquoraError, Result};
use cirquora_engine::probe::ProbeConfig;
use std::path::PathBuf;
use std::time::Duration;

/// Configuration of the C Tor backend.
#[derive(Clone, Debug)]
pub struct CTorConfig {
    /// Tor `DataDirectory` (state, cached consensus, control cookie, generated torrc).
    /// Must be absolute. One engine per directory (Tor locks it).
    pub data_dir: PathBuf,
    /// Explicit path of the `tor` binary. Highest priority; if set and invalid, start fails
    /// (no silent fall-through to another binary). Otherwise `CIRQUORA_TOR_BIN`, then `PATH`.
    pub tor_bin: Option<PathBuf>,
    /// Optional GeoIP files (`GeoIPFile` / `GeoIPv6File`) when the tor install has none.
    pub geoip_file: Option<PathBuf>,
    pub geoip6_file: Option<PathBuf>,
    /// Deadline for the control port to appear after spawn.
    pub startup_timeout: Duration,
    /// Whole `start` deadline (spawn + auth + bootstrap).
    pub bootstrap_timeout: Duration,
    /// Deadline for one stream (SOCKS handshake incl. circuit build and attach).
    pub connect_timeout: Duration,
    pub probe_timeout: Duration,
    /// HTTPS probe sources (TLS-validated, hostname-pinned, cross-checked); see
    /// [`cirquora_engine::probe`].
    pub probe: ProbeConfig,
    /// Deadline for one control command.
    pub command_timeout: Duration,
    /// Deadline for a controller-built circuit to reach BUILT.
    pub circuit_build_timeout: Duration,
    /// Circuits older than this are not given to *new* streams (like `MaxCircuitDirtiness`).
    pub circuit_max_age: Duration,
    /// Time Tor gets after `SIGNAL SHUTDOWN` before the process is killed.
    pub shutdown_grace: Duration,
    /// Bound on remembered (endpoint, generation, policy) identities.
    pub max_identities: usize,
    /// Bound on concurrently handled new streams.
    pub max_pending_streams: usize,
    /// How long a country list from the consensus is reused.
    pub countries_cache_ttl: Duration,
    /// Safety-net interval for re-reading the consensus-derived relay set (the normal trigger is
    /// the `NEWCONSENSUS` / `GUARD` control events).
    pub relay_refresh: Duration,
}

impl CTorConfig {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            tor_bin: None,
            geoip_file: None,
            geoip6_file: None,
            startup_timeout: Duration::from_secs(30),
            bootstrap_timeout: Duration::from_secs(180),
            connect_timeout: Duration::from_secs(90),
            probe_timeout: Duration::from_secs(90),
            probe: ProbeConfig::default(),
            command_timeout: Duration::from_secs(30),
            circuit_build_timeout: Duration::from_secs(60),
            circuit_max_age: Duration::from_secs(600),
            shutdown_grace: Duration::from_secs(5),
            max_identities: 16 * 1024,
            max_pending_streams: 256,
            countries_cache_ttl: Duration::from_secs(300),
            relay_refresh: Duration::from_secs(900),
        }
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(CirquoraError::InvalidConfig(format!("ctor engine: {m}")));
        if !self.data_dir.is_absolute() {
            return bad("data_dir must be an absolute path");
        }
        let paths = [
            Some(&self.data_dir),
            self.tor_bin.as_ref(),
            self.geoip_file.as_ref(),
            self.geoip6_file.as_ref(),
        ];
        for p in paths.into_iter().flatten() {
            let Some(s) = p.to_str() else {
                return bad("paths must be valid UTF-8");
            };
            if s.is_empty() || s.chars().any(char::is_control) {
                return bad("paths must not be empty or contain control characters");
            }
        }
        for (n, d) in [
            ("startup_timeout", self.startup_timeout),
            ("bootstrap_timeout", self.bootstrap_timeout),
            ("connect_timeout", self.connect_timeout),
            ("probe_timeout", self.probe_timeout),
            ("command_timeout", self.command_timeout),
            ("circuit_build_timeout", self.circuit_build_timeout),
            ("circuit_max_age", self.circuit_max_age),
            ("relay_refresh", self.relay_refresh),
        ] {
            if d.is_zero() {
                return bad(&format!("{n} must be > 0"));
            }
        }
        if self.max_identities == 0 || self.max_pending_streams == 0 {
            return bad("max_identities and max_pending_streams must be > 0");
        }
        self.probe.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_valid() {
        CTorConfig::new("/tmp/x").validate().unwrap();
    }

    #[test]
    fn rejects_bad_values() {
        assert!(CTorConfig::new("relative/dir").validate().is_err());
        assert!(CTorConfig::new("/tmp/a\nb").validate().is_err());
        let mut c = CTorConfig::new("/tmp/x");
        c.tor_bin = Some("/usr/bin/tor\0".into());
        assert!(c.validate().is_err());
        let mut c = CTorConfig::new("/tmp/x");
        c.connect_timeout = Duration::ZERO;
        assert!(c.validate().is_err());
        let mut c = CTorConfig::new("/tmp/x");
        c.probe.primary_url = "http://x/".into();
        assert_eq!(c.validate().unwrap_err().code(), "invalid_config");
        let mut c = CTorConfig::new("/tmp/x");
        c.max_identities = 0;
        assert!(c.validate().is_err());
    }
}
