//! Pure health state machine. No I/O, no clocks: `transition` is a total function over
//! `(HealthState, Input)` returning `None` for illegal pairs.

use cirquora_core::HealthState;
use std::time::Duration;

/// Events fed into the state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// Start (or manual restart from `Failed`).
    StartRequested,
    /// Engine reports bootstrap progress.
    EngineBootstrapping,
    /// Engine is ready to serve.
    EngineReady,
    /// Recoverable engine failure (start error, crash).
    EngineFailed,
    /// Unrecoverable failure (e.g. recovery disabled, invalid config).
    EngineFatal,
    /// Active probe succeeded.
    ProbeOk {
        latency: Duration,
    },
    /// Active probe failed or timed out (single failure).
    ProbeFailed,
    /// Passive monitor error rate crossed the degrade threshold.
    PassiveError,
    /// Passive monitor error rate recovered.
    PassiveRecovered,
    /// Circuit breaker opened (consecutive probe failures reached the threshold).
    BreakerTripped,
    /// Backoff delay elapsed; restart the engine.
    RecoveryTimerFired,
    /// Recovery attempts exhausted: stay `Failed` until a manual restart.
    RecoveryExhausted,
    /// Auto-recover: the long-tail timer of a `Failed` endpoint fired while the user still wants
    /// it running. Unlike `StartRequested` it keeps the breaker as it is (a still-broken endpoint
    /// falls straight back to `Failed` and the slow cadence continues). Only the supervisor, which
    /// knows the user's desired state, issues it.
    AutoRecover,
    StopRequested,
    /// Engine confirmed stopped.
    Stopped,
}

/// Side effects the driver must perform after a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    StartEngine,
    StopEngine,
    ScheduleProbe,
    ScheduleRecovery,
    CancelTimers,
    ResetBreaker,
    RecordLatency(Duration),
}

/// Every state, for exhaustive iteration.
pub const ALL_STATES: [HealthState; 9] = [
    HealthState::Stopped,
    HealthState::Starting,
    HealthState::Bootstrapping,
    HealthState::Ready,
    HealthState::Healthy,
    HealthState::Degraded,
    HealthState::Recovering,
    HealthState::Failed,
    HealthState::Stopping,
];

/// One representative of every input kind.
pub fn all_inputs() -> [Input; 15] {
    [
        Input::StartRequested,
        Input::EngineBootstrapping,
        Input::EngineReady,
        Input::EngineFailed,
        Input::EngineFatal,
        Input::ProbeOk {
            latency: Duration::from_millis(5),
        },
        Input::ProbeFailed,
        Input::PassiveError,
        Input::PassiveRecovered,
        Input::BreakerTripped,
        Input::RecoveryTimerFired,
        Input::RecoveryExhausted,
        Input::AutoRecover,
        Input::StopRequested,
        Input::Stopped,
    ]
}

/// Compute the next state and effects, or `None` if the transition is illegal.
pub fn transition(state: HealthState, input: Input) -> Option<(HealthState, Vec<Effect>)> {
    use Effect::*;
    use HealthState as S;
    use Input as I;
    let r = match (state, input) {
        (S::Stopped, I::StartRequested) | (S::Failed, I::StartRequested) => {
            (S::Starting, vec![ResetBreaker, StartEngine])
        }

        (S::Starting, I::EngineBootstrapping) => (S::Bootstrapping, vec![]),
        (S::Starting | S::Bootstrapping, I::EngineReady) => (S::Ready, vec![ScheduleProbe]),

        (S::Ready, I::ProbeOk { latency }) => {
            (S::Healthy, vec![RecordLatency(latency), ScheduleProbe])
        }
        (S::Healthy, I::ProbeOk { latency }) => {
            (S::Healthy, vec![RecordLatency(latency), ScheduleProbe])
        }
        (S::Degraded, I::ProbeOk { latency }) => {
            (S::Healthy, vec![RecordLatency(latency), ScheduleProbe])
        }
        (S::Degraded, I::PassiveRecovered) => (S::Healthy, vec![ScheduleProbe]),

        (S::Ready | S::Healthy | S::Degraded, I::ProbeFailed) => (S::Degraded, vec![ScheduleProbe]),
        (S::Ready | S::Healthy, I::PassiveError) => (S::Degraded, vec![ScheduleProbe]),

        (S::Ready | S::Healthy | S::Degraded, I::BreakerTripped) => {
            (S::Recovering, vec![StopEngine, ScheduleRecovery])
        }
        (S::Starting | S::Bootstrapping | S::Ready | S::Healthy | S::Degraded, I::EngineFailed) => {
            (S::Recovering, vec![StopEngine, ScheduleRecovery])
        }
        (
            S::Starting | S::Bootstrapping | S::Ready | S::Healthy | S::Degraded | S::Recovering,
            I::EngineFatal,
        ) => (S::Failed, vec![StopEngine, CancelTimers]),

        (S::Recovering, I::RecoveryTimerFired) => (S::Starting, vec![StartEngine]),
        (S::Recovering, I::RecoveryExhausted) => (S::Failed, vec![CancelTimers]),
        (S::Failed, I::AutoRecover) => (S::Starting, vec![StartEngine]),

        (
            S::Starting
            | S::Bootstrapping
            | S::Ready
            | S::Healthy
            | S::Degraded
            | S::Recovering
            | S::Failed,
            I::StopRequested,
        ) => (S::Stopping, vec![CancelTimers, StopEngine]),
        (S::Stopping, I::Stopped) => (S::Stopped, vec![CancelTimers]),

        _ => return None,
    };
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use HealthState as S;

    fn ok() -> Input {
        Input::ProbeOk {
            latency: Duration::from_millis(5),
        }
    }

    /// The complete legal set: (state, input, new state). Everything else must be rejected.
    fn legal() -> Vec<(HealthState, Input, HealthState)> {
        use Input as I;
        vec![
            (S::Stopped, I::StartRequested, S::Starting),
            (S::Failed, I::StartRequested, S::Starting),
            (S::Starting, I::EngineBootstrapping, S::Bootstrapping),
            (S::Starting, I::EngineReady, S::Ready),
            (S::Bootstrapping, I::EngineReady, S::Ready),
            (S::Ready, ok(), S::Healthy),
            (S::Healthy, ok(), S::Healthy),
            (S::Degraded, ok(), S::Healthy),
            (S::Degraded, I::PassiveRecovered, S::Healthy),
            (S::Ready, I::ProbeFailed, S::Degraded),
            (S::Healthy, I::ProbeFailed, S::Degraded),
            (S::Degraded, I::ProbeFailed, S::Degraded),
            (S::Ready, I::PassiveError, S::Degraded),
            (S::Healthy, I::PassiveError, S::Degraded),
            (S::Ready, I::BreakerTripped, S::Recovering),
            (S::Healthy, I::BreakerTripped, S::Recovering),
            (S::Degraded, I::BreakerTripped, S::Recovering),
            (S::Starting, I::EngineFailed, S::Recovering),
            (S::Bootstrapping, I::EngineFailed, S::Recovering),
            (S::Ready, I::EngineFailed, S::Recovering),
            (S::Healthy, I::EngineFailed, S::Recovering),
            (S::Degraded, I::EngineFailed, S::Recovering),
            (S::Starting, I::EngineFatal, S::Failed),
            (S::Bootstrapping, I::EngineFatal, S::Failed),
            (S::Ready, I::EngineFatal, S::Failed),
            (S::Healthy, I::EngineFatal, S::Failed),
            (S::Degraded, I::EngineFatal, S::Failed),
            (S::Recovering, I::EngineFatal, S::Failed),
            (S::Recovering, I::RecoveryTimerFired, S::Starting),
            (S::Recovering, I::RecoveryExhausted, S::Failed),
            (S::Failed, I::AutoRecover, S::Starting),
            (S::Starting, I::StopRequested, S::Stopping),
            (S::Bootstrapping, I::StopRequested, S::Stopping),
            (S::Ready, I::StopRequested, S::Stopping),
            (S::Healthy, I::StopRequested, S::Stopping),
            (S::Degraded, I::StopRequested, S::Stopping),
            (S::Recovering, I::StopRequested, S::Stopping),
            (S::Failed, I::StopRequested, S::Stopping),
            (S::Stopping, I::Stopped, S::Stopped),
        ]
    }

    #[test]
    fn every_state_input_pair_matches_table() {
        let table = legal();
        let mut checked = 0;
        for s in ALL_STATES {
            for i in all_inputs() {
                checked += 1;
                let expected = table
                    .iter()
                    .find(|(ts, ti, _)| *ts == s && *ti == i)
                    .map(|t| t.2);
                let got = transition(s, i).map(|r| r.0);
                assert_eq!(got, expected, "state={s:?} input={i:?}");
            }
        }
        assert_eq!(checked, 9 * 15);
    }

    #[test]
    fn legal_table_has_no_duplicates() {
        let t = legal();
        for (n, a) in t.iter().enumerate() {
            for b in &t[n + 1..] {
                assert!(!(a.0 == b.0 && a.1 == b.1));
            }
        }
    }

    #[test]
    fn start_resets_breaker_and_starts_engine() {
        let (s, e) = transition(S::Failed, Input::StartRequested).unwrap();
        assert_eq!(s, S::Starting);
        assert!(e.contains(&Effect::ResetBreaker) && e.contains(&Effect::StartEngine));
    }

    #[test]
    fn failed_is_sticky_without_manual_restart() {
        for i in all_inputs() {
            if let Some((s, _)) = transition(S::Failed, i) {
                assert!(matches!(
                    i,
                    Input::StartRequested | Input::StopRequested | Input::AutoRecover
                ));
                assert!(matches!(s, S::Starting | S::Stopping));
            }
        }
    }

    #[test]
    fn auto_recover_only_leaves_failed_and_keeps_breaker() {
        let (s, e) = transition(S::Failed, Input::AutoRecover).unwrap();
        assert_eq!(s, S::Starting);
        assert_eq!(e, vec![Effect::StartEngine], "no ResetBreaker");
        for st in ALL_STATES {
            if st != S::Failed {
                assert!(transition(st, Input::AutoRecover).is_none(), "{st:?}");
            }
        }
    }

    #[test]
    fn recovery_entry_stops_engine_and_schedules() {
        let (s, e) = transition(S::Healthy, Input::BreakerTripped).unwrap();
        assert_eq!(s, S::Recovering);
        assert_eq!(e, vec![Effect::StopEngine, Effect::ScheduleRecovery]);
    }

    #[test]
    fn probe_ok_reports_latency() {
        let (_, e) = transition(S::Ready, ok()).unwrap();
        assert!(e.contains(&Effect::RecordLatency(Duration::from_millis(5))));
    }

    #[test]
    fn stopping_only_accepts_stopped() {
        for i in all_inputs() {
            assert_eq!(transition(S::Stopping, i).is_some(), i == Input::Stopped);
        }
    }

    #[test]
    fn happy_path_walk() {
        let mut st = S::Stopped;
        for i in [
            Input::StartRequested,
            Input::EngineBootstrapping,
            Input::EngineReady,
            ok(),
            Input::PassiveError,
            Input::PassiveRecovered,
            Input::StopRequested,
            Input::Stopped,
        ] {
            st = transition(st, i)
                .unwrap_or_else(|| panic!("{st:?} {i:?}"))
                .0;
        }
        assert_eq!(st, S::Stopped);
    }
}
