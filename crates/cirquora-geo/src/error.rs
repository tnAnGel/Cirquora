use thiserror::Error;

/// Errors of the GeoIP database layer. Messages are safe to show to the user (no secrets).
#[derive(Debug, Error)]
pub enum GeoError {
    #[error("not a valid GeoIP database: {0}")]
    Invalid(String),
    #[error("download failed: {0}")]
    Network(String),
    #[error("the server answered HTTP {0}")]
    Http(u16),
    #[error("the server asked to retry in {} s (HTTP {status})", retry_after.as_secs())]
    Throttled {
        status: u16,
        retry_after: std::time::Duration,
    },
    #[error("another Cirquora instance is updating the GeoIP database")]
    Locked,
    #[error("the downloaded database is older than the installed one")]
    Stale,
    #[error("download exceeds the size limit of {0} bytes")]
    TooLarge(u64),
    #[error("download timed out")]
    Timeout,
    #[error("Tor is not ready yet")]
    NotReady,
    #[error("file error: {0}")]
    Io(String),
}

impl From<std::io::Error> for GeoError {
    fn from(e: std::io::Error) -> Self {
        GeoError::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, GeoError>;
