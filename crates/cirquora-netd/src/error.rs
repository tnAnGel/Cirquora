//! Error type shared by backends, engine, server and client. Serialisable as [`WireError`].

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unsupported,
    Invalid,
    Order,
    Backend,
    Permission,
    Timeout,
    Io,
    Protocol,
    Version,
    RateLimited,
    Unauthorized,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NetdError {
    /// The platform (or this build) cannot do the operation. Never a silent no-op.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A field failed validation (the request never reaches a backend).
    #[error("invalid request: {0}")]
    Invalid(String),
    /// The operation would break the order invariant (or needs state that is absent).
    #[error("order violation: {0}")]
    Order(String),
    /// A backend step failed (command exit status, parse failure, verification mismatch).
    #[error("backend error in {op}: {message}")]
    Backend { op: String, message: String },
    #[error("permission denied: {0}")]
    Permission(String),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("protocol version mismatch: {0}")]
    Version(String),
    #[error("rate limited")]
    RateLimited,
    #[error("unauthorized peer: {0}")]
    Unauthorized(String),
}

impl NetdError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Unsupported(_) => ErrorCode::Unsupported,
            Self::Invalid(_) => ErrorCode::Invalid,
            Self::Order(_) => ErrorCode::Order,
            Self::Backend { .. } => ErrorCode::Backend,
            Self::Permission(_) => ErrorCode::Permission,
            Self::Timeout(_) => ErrorCode::Timeout,
            Self::Io(_) => ErrorCode::Io,
            Self::Protocol(_) => ErrorCode::Protocol,
            Self::Version(_) => ErrorCode::Version,
            Self::RateLimited => ErrorCode::RateLimited,
            Self::Unauthorized(_) => ErrorCode::Unauthorized,
        }
    }

    pub fn backend(op: &str, message: impl Into<String>) -> Self {
        Self::Backend {
            op: op.to_string(),
            message: message.into(),
        }
    }

    pub fn invalid(m: impl Into<String>) -> Self {
        Self::Invalid(m.into())
    }

    pub fn to_wire(&self) -> WireError {
        WireError {
            code: self.code(),
            message: self.to_string(),
        }
    }
}

impl From<std::io::Error> for NetdError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            Self::Permission(e.to_string())
        } else {
            Self::Io(e.to_string())
        }
    }
}

pub type Result<T> = std::result::Result<T, NetdError>;

/// Error as it travels on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireError {
    pub code: ErrorCode,
    pub message: String,
}

impl From<WireError> for NetdError {
    fn from(w: WireError) -> Self {
        let m = w.message;
        match w.code {
            ErrorCode::Unsupported => Self::Unsupported(m),
            ErrorCode::Invalid => Self::Invalid(m),
            ErrorCode::Order => Self::Order(m),
            ErrorCode::Backend => Self::Backend {
                op: "remote".into(),
                message: m,
            },
            ErrorCode::Permission => Self::Permission(m),
            ErrorCode::Timeout => Self::Timeout(m),
            ErrorCode::Io => Self::Io(m),
            ErrorCode::Protocol => Self::Protocol(m),
            ErrorCode::Version => Self::Version(m),
            ErrorCode::RateLimited => Self::RateLimited,
            ErrorCode::Unauthorized => Self::Unauthorized(m),
        }
    }
}
