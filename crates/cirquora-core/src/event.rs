use crate::{EngineState, HealthState, ProxyId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// Bounded, secret-free activity record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub ts_ms: i64,
    pub level: LogLevel,
    /// e.g. "engine", "proxy", "health", "storage".
    pub component: String,
    pub proxy: Option<ProxyId>,
    pub message: String,
}

/// Events published by the core to subscribers (GUI/IPC/CLI). The manager coalesces
/// high-rate changes; consumers must tolerate lagged/dropped intermediate states.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreEvent {
    Engine(EngineState),
    ProxyState { id: ProxyId, state: HealthState },
    Activity(ActivityEvent),
    ConfigChanged,
}
