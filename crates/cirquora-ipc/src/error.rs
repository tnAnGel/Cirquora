use crate::proto::WireError;

/// Transport-level error (connect/bind/IO), distinct from a protocol [`WireError`].
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("another daemon is already listening on {0}")]
    AlreadyRunning(String),
    #[error("insecure socket location: {0}")]
    Insecure(String),
    #[error("cannot connect to {0}: {1}")]
    NotRunning(String, String),
    #[error("{0}")]
    Other(String),
}

/// Error of a client request.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The server answered with an error.
    #[error("{0}")]
    Wire(WireError),
    #[error("request timed out")]
    Timeout,
    #[error("connection closed")]
    Disconnected,
    #[error("invalid response: {0}")]
    Decode(String),
    #[error("io error: {0}")]
    Io(String),
}

impl ClientError {
    /// Stable code: the wire code for server errors, otherwise `timeout`/`ipc`.
    pub fn code(&self) -> &str {
        match self {
            ClientError::Wire(w) => &w.code,
            ClientError::Timeout => "timeout",
            _ => "ipc",
        }
    }
}
