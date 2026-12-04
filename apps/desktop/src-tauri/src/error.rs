//! The rejection value of every Tauri command: `{ code, message }` (see `apps/desktop/ui/README.md`).

use cirquora_core::CirquoraError;
use cirquora_ipc::{ClientError, WireError};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
}

impl AppError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_config", message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl From<WireError> for AppError {
    fn from(e: WireError) -> Self {
        Self::new(e.code, e.message)
    }
}

impl From<CirquoraError> for AppError {
    fn from(e: CirquoraError) -> Self {
        Self::new(e.code(), e.to_string())
    }
}

impl From<ClientError> for AppError {
    fn from(e: ClientError) -> Self {
        Self::new(e.code().to_owned(), e.to_string())
    }
}

impl std::error::Error for AppError {}
