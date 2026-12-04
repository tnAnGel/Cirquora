//! CLI errors and their documented exit codes (docs/cli.md).

use cirquora_ipc::{ClientError, IpcError};

#[derive(Debug)]
pub enum CliError {
    /// Invalid arguments (exit 2).
    Usage(String),
    /// Daemon not running / unreachable (exit 3).
    NotRunning(String),
    /// Error reported by the daemon, by `CirquoraError::code()`.
    Daemon { code: String, message: String },
    /// Some items of a batch failed (exit 10); details were already printed.
    Partial,
    /// Anything else (exit 1).
    Other(String),
}

impl CliError {
    pub fn exit_code(&self) -> i32 {
        match self {
            CliError::Usage(_) => 2,
            CliError::NotRunning(_) => 3,
            CliError::Daemon { code, .. } => code_to_exit(code),
            CliError::Partial => 10,
            CliError::Other(_) => 1,
        }
    }
    pub fn code(&self) -> &str {
        match self {
            CliError::Usage(_) => "usage",
            CliError::NotRunning(_) => "daemon_not_running",
            CliError::Daemon { code, .. } => code,
            CliError::Partial => "partial",
            CliError::Other(_) => "error",
        }
    }
    pub fn message(&self) -> String {
        match self {
            CliError::Usage(m) | CliError::NotRunning(m) | CliError::Other(m) => m.clone(),
            CliError::Daemon { message, .. } => message.clone(),
            CliError::Partial => "some operations failed".into(),
        }
    }
}

pub fn code_to_exit(code: &str) -> i32 {
    match code {
        "not_found" => 4,
        "invalid_config" | "bad_request" => 5,
        "port_in_use" => 6,
        "limit_exceeded" => 7,
        "no_exit_for_policy" => 8,
        "timeout" => 9,
        "helper_missing" => 11,
        "protection_unavailable" => 12,
        "wrong_state" => 13,
        "unsupported" => 14,
        // whole-system mode needs the background service (the daemon that answered is not the engine service)
        "requires_service" => 15,
        _ => 1,
    }
}

impl From<ClientError> for CliError {
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Wire(w) => CliError::Daemon {
                code: w.code,
                message: w.message,
            },
            ClientError::Timeout => CliError::Daemon {
                code: "timeout".into(),
                message: "request timed out".into(),
            },
            ClientError::Disconnected => {
                CliError::NotRunning("connection to the daemon was lost".into())
            }
            other => CliError::Other(other.to_string()),
        }
    }
}

impl From<IpcError> for CliError {
    fn from(e: IpcError) -> Self {
        match e {
            IpcError::NotRunning(path, why) => CliError::NotRunning(format!(
                "cannot connect to the Cirquora daemon at {path} ({why}). Is `cirquora-daemon` running?"
            )),
            other => CliError::Other(other.to_string()),
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        CliError::Other(e.to_string())
    }
}
