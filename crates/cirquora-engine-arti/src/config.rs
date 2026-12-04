use cirquora_core::{CirquoraError, Result};
use std::path::PathBuf;
use std::time::Duration;

use cirquora_engine::probe::ProbeConfig;

/// Configuration of the Arti backend.
#[derive(Clone, Debug)]
pub struct ArtiConfig {
    /// Persistent Arti state (guards, lock). One engine per state dir.
    pub state_dir: PathBuf,
    /// Directory cache (consensus, microdescriptors; sqlite).
    pub cache_dir: PathBuf,
    /// Whole-bootstrap deadline for `start`.
    pub bootstrap_timeout: Duration,
    /// Deadline for establishing one stream through Tor.
    pub connect_timeout: Duration,
    /// Deadline for a whole `probe_exit` (connect + request + response).
    pub probe_timeout: Duration,
    /// HTTPS probe sources (TLS-validated, hostname-pinned, cross-checked); see
    /// [`cirquora_engine::probe`].
    pub probe: ProbeConfig,
    /// Upper bound of remembered isolation keys. Must exceed the live endpoint count (default:
    /// above the 10 000 `max_endpoints` limit); LRU eviction beyond it gives the evicted key a new
    /// token. Deleted endpoints are forgotten explicitly (`TorEngine::forget_isolation`).
    pub max_isolation_tokens: usize,
}

impl ArtiConfig {
    pub fn new(state_dir: impl Into<PathBuf>, cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            state_dir: state_dir.into(),
            cache_dir: cache_dir.into(),
            bootstrap_timeout: Duration::from_secs(180),
            connect_timeout: Duration::from_secs(60),
            probe_timeout: Duration::from_secs(60),
            probe: ProbeConfig::default(),
            max_isolation_tokens: crate::isolation::DEFAULT_MAX_TOKENS,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.state_dir.as_os_str().is_empty() || self.cache_dir.as_os_str().is_empty() {
            return Err(CirquoraError::InvalidConfig(
                "state_dir and cache_dir must be set".into(),
            ));
        }
        if self.max_isolation_tokens == 0 {
            return Err(CirquoraError::InvalidConfig(
                "max_isolation_tokens must be > 0".into(),
            ));
        }
        if self.bootstrap_timeout.is_zero()
            || self.connect_timeout.is_zero()
            || self.probe_timeout.is_zero()
        {
            return Err(CirquoraError::InvalidConfig("timeouts must be > 0".into()));
        }
        self.probe.validate()?;
        Ok(())
    }

    /// Build the Arti client configuration (state/cache dirs; everything else Arti defaults,
    /// which keep local-address connections disabled = fail closed).
    pub fn to_arti(&self) -> Result<arti_client::TorClientConfig> {
        self.validate()?;
        arti_client::config::TorClientConfigBuilder::from_directories(
            &self.state_dir,
            &self.cache_dir,
        )
        .build()
        .map_err(|e| CirquoraError::InvalidConfig(e.to_string()))
    }
}
