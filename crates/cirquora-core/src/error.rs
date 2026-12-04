use thiserror::Error;

pub type Result<T, E = CirquoraError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum CirquoraError {
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("local port conflict: {0}")]
    PortInUse(String),
    #[error("engine error: {0}")]
    Engine(String),
    #[error("no exit relay available for geo policy: {0}")]
    NoExitForPolicy(String),
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("ipc error: {0}")]
    Ipc(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("io error: {0}")]
    Io(String),
}

impl From<std::io::Error> for CirquoraError {
    fn from(e: std::io::Error) -> Self {
        CirquoraError::Io(e.to_string())
    }
}

impl CirquoraError {
    /// Stable machine-readable code used by IPC / API / UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidConfig(_) => "invalid_config",
            Self::NotFound(_) => "not_found",
            Self::PortInUse(_) => "port_in_use",
            Self::Engine(_) => "engine",
            Self::NoExitForPolicy(_) => "no_exit_for_policy",
            Self::LimitExceeded(_) => "limit_exceeded",
            Self::Storage(_) => "storage",
            Self::Ipc(_) => "ipc",
            Self::Cancelled => "cancelled",
            Self::Timeout(_) => "timeout",
            Self::Io(_) => "io",
        }
    }
}
