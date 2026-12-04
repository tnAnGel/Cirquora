//! Typed errors of the orchestrator. Every variant has a stable machine-readable [`SystemError::code`]
//! that IPC / UI / CLI show verbatim (`helper_missing`, `netd_failed`, ...).

use cirquora_core::CirquoraError;
use cirquora_netd::{NetdError, Posture};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SystemError {
    /// The privileged helper (`cirquora-netd`) cannot be reached (not installed, not running, stalled,
    /// speaking garbage). Nothing was changed, or - if it died half-way - the kernel rules that exist
    /// stay in force. The UI offers "install helper" / "Restore network".
    #[error("helper_missing: {0}")]
    HelperMissing(String),
    /// The helper answered with an error (permission, unsupported platform, order violation, backend failure,
    /// verification mismatch). `posture` is the MEASURED kill-switch posture after the rollback, `None` when
    /// it could not be measured.
    #[error("netd_failed: {step}: {cause}")]
    Netd {
        step: String,
        cause: String,
        netd_code: String,
        posture: Option<Posture>,
    },
    #[error("engine: {0}")]
    Engine(String),
    #[error("lanes: {0}")]
    Lanes(String),
    #[error("tun: {0}")]
    Tun(String),
    #[error("stack: {0}")]
    Stack(String),
    #[error("invalid_config: {0}")]
    InvalidConfig(String),
    /// The command does not make sense in the current state (e.g. connect while connected).
    #[error("wrong_state: {0}")]
    WrongState(String),
    /// Switching the kill switch off needs an explicit confirmation.
    #[error("confirmation_required: {0}")]
    ConfirmationRequired(String),
    #[error("shutdown: the controller has been shut down")]
    Shutdown,
    /// The engine cannot promise that every relay address it will dial is announced to the firewall
    /// (C Tor, truncated sets, engine not started) and the caller did not accept that
    /// (`accept_incomplete_relay_list`). With protection on the tunnel is not permitted on this basis.
    #[error("relay_list_incomplete: {0}")]
    RelayListIncomplete(String),
    /// The kill switch's relay allow-list could not be updated (the engine's dial stays blocked, never acked).
    #[error("relay_allowlist_failed: {0}")]
    RelayAllowlist(String),
    /// A network feature of the daemon/engine would use the direct path while whole-system mode is on (I2),
    /// for example the GeoIP updater configured as `direct`.
    #[error("direct_egress_feature: {0}")]
    DirectEgress(String),
}

impl SystemError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::HelperMissing(_) => "helper_missing",
            Self::Netd { .. } => "netd_failed",
            Self::Engine(_) => "engine",
            Self::Lanes(_) => "lanes",
            Self::Tun(_) => "tun",
            Self::Stack(_) => "stack",
            Self::InvalidConfig(_) => "invalid_config",
            Self::WrongState(_) => "wrong_state",
            Self::ConfirmationRequired(_) => "confirmation_required",
            Self::Shutdown => "shutdown",
            Self::RelayListIncomplete(_) => "relay_list_incomplete",
            Self::RelayAllowlist(_) => "relay_allowlist_failed",
            Self::DirectEgress(_) => "direct_egress_feature",
        }
    }

    /// Classify a helper error. Transport-level failures (no connection, timeout, protocol garbage) mean the
    /// helper is missing or not answering: `helper_missing`.
    pub fn from_netd(step: &str, cause: &NetdError, posture: Option<Posture>) -> Self {
        match cause {
            NetdError::Io(_) | NetdError::Timeout(_) | NetdError::Protocol(_) => {
                Self::HelperMissing(format!(
                    "cirquora-netd is not reachable during {step}: {cause}"
                ))
            }
            other => Self::Netd {
                step: step.into(),
                cause: other.to_string(),
                netd_code: format!("{:?}", other.code()).to_lowercase(),
                posture,
            },
        }
    }

    pub fn from_flow(e: &cirquora_netd::FlowError) -> Self {
        Self::from_netd(e.step, &e.cause, e.posture)
    }

    /// The measured posture carried by the error, if any.
    pub fn posture(&self) -> Option<Posture> {
        match self {
            Self::Netd { posture, .. } => *posture,
            _ => None,
        }
    }
}

impl From<CirquoraError> for SystemError {
    fn from(e: CirquoraError) -> Self {
        match e {
            CirquoraError::InvalidConfig(m) => Self::InvalidConfig(m),
            other => Self::Engine(other.to_string()),
        }
    }
}
