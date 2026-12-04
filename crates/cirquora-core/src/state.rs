use serde::{Deserialize, Serialize};

/// Health state machine states (see `cirquora-health` for transitions).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    Stopped,
    Starting,
    Bootstrapping,
    Ready,
    Healthy,
    Degraded,
    Recovering,
    Failed,
    Stopping,
}

impl HealthState {
    /// Endpoint is accepting and forwarding traffic.
    pub fn is_serving(self) -> bool {
        matches!(self, Self::Ready | Self::Healthy | Self::Degraded)
    }
    /// Counts as a problem in the overview.
    pub fn is_problem(self) -> bool {
        matches!(self, Self::Degraded | Self::Recovering | Self::Failed)
    }
}

/// Tor client (engine) lifecycle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EngineState {
    Stopped,
    Bootstrapping { percent: u8, note: String },
    Ready,
    Failed { reason: String },
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    Mock,
    Arti,
    CTor,
}
