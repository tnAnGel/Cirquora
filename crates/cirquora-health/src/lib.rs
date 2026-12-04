//! Cirquora health: explicit state machine, backoff, circuit breaker, passive monitor and
//! the per-endpoint async supervisor. Logic modules are pure and deterministic.

#![forbid(unsafe_code)]

pub mod backoff;
pub mod breaker;
pub mod interval;
pub mod machine;
pub mod passive;
pub mod supervisor;

pub use backoff::{long_tail_delay, Backoff, FixedJitter, Jitter, RandJitter};
pub use breaker::{BreakerConfig, BreakerState, CircuitBreaker, Exhausted};
pub use interval::{AdaptiveInterval, IntervalConfig};
pub use machine::{all_inputs, transition, Effect, Input, ALL_STATES};
pub use passive::{PassiveConfig, PassiveMonitor, PassiveVerdict};
pub use supervisor::{
    Controller, HealthSnapshot, HealthSupervisor, ProbeError, ProbeResult, Prober, StateChange,
    SupervisorConfig, SupervisorHandle,
};
