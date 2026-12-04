//! The pure part of the state machine: which `(SystemState, ProtectionState)` follows from the measured and
//! observed inputs, and which transitions are legal (`docs/system-mode-threat-model.md` section 5.1).
//!
//! Everything here is a plain function of its inputs so that it can be property-tested without any I/O.

use cirquora_core::{ProtectionState, SystemState};
use cirquora_netd::Posture;
use std::mem::discriminant;

/// Lifecycle phase of the controller (what commands are doing), distinct from the derived [`SystemState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No session (state `Disconnected`).
    Idle,
    /// `connect` is installing rules/TUN.
    Preparing,
    /// Session running (supervisor active).
    Active,
    /// `disconnect` / `restore` in progress.
    Disconnecting,
    /// Connect/disconnect failed or the helper was lost; the reason is in the inputs.
    Failed,
}

/// Everything the derivation needs. All fields are observed or measured, none is "what we asked for".
#[derive(Clone, Debug)]
pub struct Inputs {
    pub phase: Phase,
    pub fail_reason: Option<String>,
    pub lanes_alive: u8,
    pub lanes_total: u8,
    /// The user's intent: kill switch on.
    pub protection_on: bool,
    /// Last MEASURED posture of the kill switch (`None`: never measured in this session).
    pub posture: Option<Posture>,
    /// The helper did not answer `measure_fail_threshold` times in a row.
    pub helper_unreachable: bool,
    /// Tunnel permitted: the helper stopped blocking (protection on) / our gate is open.
    pub tunnel_open: bool,
    /// The TUN/routes/DNS exist (false while paused with protection off).
    pub plane_up: bool,
    /// The tunnel has been permitted at least once in this session.
    pub ever_open: bool,
    /// Inside the `retry()` window.
    pub retrying: bool,
    /// The lane pool could not be started (engine bootstrap failure); being retried.
    pub pool_failed: bool,
    /// Wall-clock milliseconds of the moment the network became blocked (for `Blocking{since}`).
    pub blocked_since_ms: i64,
    /// A failed restore/disconnect left the rules in an unknown state (reported as `Unavailable`).
    pub unknown_rules: bool,
    /// The kill switch's relay allow-list could not be brought up to date (the engine's new dials stay blocked
    /// by the firewall) or the engine's list is incomplete and was accepted by the caller: traffic flows, but
    /// the session is not fully healthy.
    pub relay_degraded: bool,
}

/// Map the inputs to the state and the protection state.
pub fn derive(i: &Inputs) -> (SystemState, ProtectionState) {
    let protection = derive_protection(i);
    let state = match i.phase {
        Phase::Idle => SystemState::Disconnected,
        Phase::Preparing => SystemState::Preparing,
        Phase::Disconnecting => SystemState::Disconnecting,
        Phase::Failed => SystemState::Failed {
            reason: i
                .fail_reason
                .clone()
                .unwrap_or_else(|| "failed".to_string()),
        },
        Phase::Active => derive_active(i),
    };
    (state, protection)
}

fn derive_protection(i: &Inputs) -> ProtectionState {
    match i.phase {
        // Rules are not installed yet (or the session is over and they were removed).
        Phase::Preparing => return ProtectionState::Off,
        Phase::Idle | Phase::Failed | Phase::Disconnecting => {
            if i.unknown_rules {
                return ProtectionState::Unavailable {
                    reason: i
                        .fail_reason
                        .clone()
                        .unwrap_or_else(|| "rules in an unknown state".into()),
                };
            }
            // Rules may still be in the kernel (failed connect, adopted rules, failed disconnect): report what
            // was measured, never "Off" while rules exist.
            return match i.posture {
                Some(Posture::Armed | Posture::Blocking) => ProtectionState::Blocking {
                    since_ms: i.blocked_since_ms,
                },
                Some(Posture::Disarmed) | None => {
                    if i.helper_unreachable && i.phase == Phase::Failed && i.protection_on {
                        ProtectionState::Unavailable {
                            reason: "helper_missing: protection state cannot be measured".into(),
                        }
                    } else {
                        ProtectionState::Off
                    }
                }
            };
        }
        Phase::Active => {}
    }
    if !i.protection_on {
        return ProtectionState::Off;
    }
    if i.helper_unreachable {
        return ProtectionState::Unavailable {
            reason: "helper_missing: protection state cannot be measured".into(),
        };
    }
    match i.posture {
        Some(Posture::Armed) => ProtectionState::Armed,
        Some(Posture::Blocking) => ProtectionState::Blocking {
            since_ms: i.blocked_since_ms,
        },
        Some(Posture::Disarmed) => ProtectionState::Unavailable {
            reason: "kill-switch rules are missing".into(),
        },
        None => ProtectionState::Unavailable {
            reason: "protection state has not been measured".into(),
        },
    }
}

fn derive_active(i: &Inputs) -> SystemState {
    // I7: nothing may claim Connected/Degraded without a measured kill switch.
    if i.protection_on && i.helper_unreachable {
        return SystemState::Failed {
            reason: i
                .fail_reason
                .clone()
                .unwrap_or_else(|| "helper_missing: the helper does not answer".into()),
        };
    }
    if i.protection_on && matches!(i.posture, Some(Posture::Disarmed) | None) {
        return SystemState::Blocked;
    }
    if !i.plane_up {
        return SystemState::Blocked;
    }
    if i.tunnel_open {
        // Open means "the helper permits the tunnel": the measurement must agree (I7).
        if i.protection_on && i.posture != Some(Posture::Armed) {
            return SystemState::Blocked;
        }
        if i.lanes_alive == 0 {
            return SystemState::Blocked;
        }
        // Armed must have been measured when protection is on (checked above: posture is Some(non-Disarmed)).
        return if i.lanes_alive >= i.lanes_total && !i.relay_degraded {
            SystemState::Connected
        } else {
            SystemState::Degraded {
                lanes_up: i.lanes_alive,
                lanes_total: i.lanes_total,
            }
        };
    }
    if i.pool_failed {
        return SystemState::Blocked;
    }
    if !i.ever_open || i.retrying {
        return SystemState::Connecting {
            lanes_up: i.lanes_alive,
            lanes_total: i.lanes_total,
        };
    }
    SystemState::Blocked
}

/// Is `from -> to` an allowed transition (same variant is always allowed: payload updates)?
pub fn is_legal(from: &SystemState, to: &SystemState) -> bool {
    use SystemState::*;
    if discriminant(from) == discriminant(to) {
        return true;
    }
    matches!(
        (from, to),
        (Disconnected, Preparing)
            | (Disconnected, Disconnecting) // restore / cleanup of adopted rules
            | (Preparing, Connecting { .. })
            | (Preparing, Failed { .. })
            | (Connecting { .. }, Connected)
            | (Connecting { .. }, Degraded { .. })
            | (Connecting { .. }, Blocked)
            | (Connecting { .. }, Disconnecting)
            | (Connecting { .. }, Failed { .. })
            | (Connected, Degraded { .. })
            | (Connected, Blocked)
            | (Connected, Disconnecting)
            | (Connected, Failed { .. })
            | (Degraded { .. }, Connected)
            | (Degraded { .. }, Blocked)
            | (Degraded { .. }, Disconnecting)
            | (Degraded { .. }, Failed { .. })
            | (Blocked, Connecting { .. })
            | (Blocked, Connected)
            | (Blocked, Degraded { .. })
            | (Blocked, Disconnecting)
            | (Blocked, Failed { .. })
            | (Disconnecting, Disconnected)
            | (Disconnecting, Failed { .. })
            | (Failed { .. }, Preparing)
            | (Failed { .. }, Connecting { .. })
            | (Failed { .. }, Disconnecting)
            | (Failed { .. }, Disconnected)
    )
}

/// The states to publish, in order, to get from `cur` to `target` using only legal transitions (the last element
/// is `target`; a single element when the direct transition is legal). Shortest path over the transition table.
pub fn path(cur: &SystemState, target: &SystemState) -> Vec<SystemState> {
    use SystemState::*;
    if is_legal(cur, target) {
        return vec![target.clone()];
    }
    let (up, total) = match target {
        Connecting {
            lanes_up,
            lanes_total,
        }
        | Degraded {
            lanes_up,
            lanes_total,
        } => (*lanes_up, *lanes_total),
        _ => (0, 0),
    };
    // One representative per variant; intermediate `Connecting`/`Degraded` carry the target's lane counts.
    let nodes = [
        Disconnected,
        Preparing,
        Connecting {
            lanes_up: up,
            lanes_total: total,
        },
        Connected,
        Degraded {
            lanes_up: up.max(1),
            lanes_total: total,
        },
        Blocked,
        Disconnecting,
        Failed {
            reason: String::new(),
        },
    ];
    let idx = |s: &SystemState| {
        nodes
            .iter()
            .position(|n| discriminant(n) == discriminant(s))
    };
    let (Some(from), Some(to)) = (idx(cur), idx(target)) else {
        return vec![target.clone()];
    };
    let mut prev: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut seen = vec![false; nodes.len()];
    let mut q = std::collections::VecDeque::from([from]);
    seen[from] = true;
    while let Some(n) = q.pop_front() {
        if n == to {
            break;
        }
        for m in 0..nodes.len() {
            if !seen[m] && is_legal(&nodes[n], &nodes[m]) {
                seen[m] = true;
                prev[m] = Some(n);
                q.push_back(m);
            }
        }
    }
    let mut rev = vec![target.clone()];
    let mut at = to;
    while let Some(p) = prev[at] {
        if p == from {
            break;
        }
        rev.push(nodes[p].clone());
        at = p;
    }
    rev.reverse();
    rev
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn inp() -> Inputs {
        Inputs {
            phase: Phase::Active,
            fail_reason: None,
            lanes_alive: 12,
            lanes_total: 12,
            protection_on: true,
            posture: Some(Posture::Armed),
            helper_unreachable: false,
            tunnel_open: true,
            plane_up: true,
            ever_open: true,
            retrying: false,
            pool_failed: false,
            blocked_since_ms: 5,
            unknown_rules: false,
            relay_degraded: false,
        }
    }

    #[test]
    fn relay_trouble_degrades_but_never_claims_connected() {
        let mut i = inp();
        i.relay_degraded = true;
        assert_eq!(
            derive(&i).0,
            SystemState::Degraded {
                lanes_up: 12,
                lanes_total: 12
            }
        );
        assert_eq!(derive(&i).1, ProtectionState::Armed);
        i.tunnel_open = false;
        i.posture = Some(Posture::Blocking);
        assert_eq!(
            derive(&i).0,
            SystemState::Blocked,
            "a closed tunnel stays Blocked"
        );
    }

    #[test]
    fn healthy_connected_armed() {
        let (s, p) = derive(&inp());
        assert_eq!(s, SystemState::Connected);
        assert_eq!(p, ProtectionState::Armed);
    }

    #[test]
    fn some_lanes_is_degraded_zero_is_blocked() {
        let mut i = inp();
        i.lanes_alive = 5;
        assert_eq!(
            derive(&i).0,
            SystemState::Degraded {
                lanes_up: 5,
                lanes_total: 12
            }
        );
        i.lanes_alive = 0;
        assert_eq!(derive(&i).0, SystemState::Blocked);
    }

    #[test]
    fn blocking_posture_reports_since() {
        let mut i = inp();
        i.tunnel_open = false;
        i.posture = Some(Posture::Blocking);
        let (s, p) = derive(&i);
        assert_eq!(s, SystemState::Blocked);
        assert_eq!(p, ProtectionState::Blocking { since_ms: 5 });
    }

    #[test]
    fn first_connect_is_connecting_until_the_tunnel_opened() {
        let mut i = inp();
        i.tunnel_open = false;
        i.ever_open = false;
        i.posture = Some(Posture::Blocking);
        i.lanes_alive = 0;
        assert_eq!(
            derive(&i).0,
            SystemState::Connecting {
                lanes_up: 0,
                lanes_total: 12
            }
        );
    }

    #[test]
    fn never_connected_without_measured_rules() {
        let mut i = inp();
        i.posture = Some(Posture::Disarmed);
        let (s, p) = derive(&i);
        assert_eq!(s, SystemState::Blocked);
        assert!(matches!(p, ProtectionState::Unavailable { .. }));
        i.posture = None;
        assert_eq!(derive(&i).0, SystemState::Blocked);
        i.posture = Some(Posture::Armed);
        i.helper_unreachable = true;
        let (s, p) = derive(&i);
        assert!(matches!(s, SystemState::Failed { .. }));
        assert!(matches!(p, ProtectionState::Unavailable { .. }));
    }

    #[test]
    fn protection_off_is_off_and_never_unavailable() {
        let mut i = inp();
        i.protection_on = false;
        i.posture = Some(Posture::Disarmed);
        let (s, p) = derive(&i);
        assert_eq!(s, SystemState::Connected);
        assert_eq!(p, ProtectionState::Off);
        i.tunnel_open = false;
        assert_eq!(
            derive(&i).0,
            SystemState::Blocked,
            "banner state, not a block"
        );
    }

    #[test]
    fn failed_session_with_rules_still_reports_blocking() {
        let mut i = inp();
        i.phase = Phase::Failed;
        i.fail_reason = Some("tun: boom".into());
        i.posture = Some(Posture::Blocking);
        let (s, p) = derive(&i);
        assert_eq!(
            s,
            SystemState::Failed {
                reason: "tun: boom".into()
            }
        );
        assert_eq!(p, ProtectionState::Blocking { since_ms: 5 });
    }

    #[test]
    fn table_spot_checks() {
        use SystemState::*;
        let c = Connecting {
            lanes_up: 0,
            lanes_total: 8,
        };
        assert!(is_legal(&Disconnected, &Preparing));
        assert!(!is_legal(&Disconnected, &Connected));
        assert!(!is_legal(&Preparing, &Connected));
        assert!(is_legal(&Preparing, &c));
        assert!(!is_legal(&Failed { reason: "x".into() }, &Connected));
        assert!(is_legal(&Failed { reason: "x".into() }, &c));
        assert!(
            !is_legal(&Connected, &c),
            "no way back to Connecting except via Blocked"
        );
        assert!(is_legal(&Blocked, &c));
        assert!(!is_legal(&Disconnecting, &Connected));
    }

    fn arb_state() -> impl Strategy<Value = SystemState> {
        prop_oneof![
            Just(SystemState::Disconnected),
            Just(SystemState::Preparing),
            (0u8..23, 8u8..23).prop_map(|(a, t)| SystemState::Connecting {
                lanes_up: a,
                lanes_total: t
            }),
            Just(SystemState::Connected),
            (1u8..22, 8u8..23).prop_map(|(a, t)| SystemState::Degraded {
                lanes_up: a,
                lanes_total: t
            }),
            Just(SystemState::Blocked),
            Just(SystemState::Disconnecting),
            Just(SystemState::Failed { reason: "r".into() }),
        ]
    }

    proptest! {
        #[test]
        fn every_path_is_legal_and_ends_at_target(a in arb_state(), b in arb_state()) {
            let p = path(&a, &b);
            prop_assert!(!p.is_empty());
            prop_assert_eq!(p.last().unwrap(), &b);
            let mut at = a.clone();
            for s in &p {
                prop_assert!(is_legal(&at, s), "{:?} -> {:?} illegal in path {:?}", at, s, p);
                at = s.clone();
            }
        }

        #[test]
        fn derive_never_claims_connected_without_armed_or_off(
            phase in 0u8..5, alive in 0u8..23, total in 8u8..23, prot: bool, posture in 0u8..4,
            unreachable: bool, open: bool, plane: bool, ever: bool, retry: bool, pf: bool, rd: bool,
        ) {
            let i = Inputs {
                phase: match phase { 0 => Phase::Idle, 1 => Phase::Preparing, 2 => Phase::Active, 3 => Phase::Disconnecting, _ => Phase::Failed },
                fail_reason: None,
                lanes_alive: alive.min(total), lanes_total: total,
                protection_on: prot,
                posture: match posture { 0 => None, 1 => Some(Posture::Disarmed), 2 => Some(Posture::Blocking), _ => Some(Posture::Armed) },
                helper_unreachable: unreachable, tunnel_open: open, plane_up: plane, ever_open: ever,
                retrying: retry, pool_failed: pf, blocked_since_ms: 1, unknown_rules: false, relay_degraded: rd,
            };
            let (s, p) = derive(&i);
            if matches!(s, SystemState::Connected | SystemState::Degraded { .. }) {
                // I7: with protection on, Connected/Degraded implies a measured Armed posture.
                if i.protection_on {
                    prop_assert_eq!(&p, &ProtectionState::Armed, "{:?}", i);
                }
                prop_assert!(i.plane_up && i.tunnel_open && i.lanes_alive >= 1);
            }
            if let ProtectionState::Off = p {
                // Off is only ever reported when the user switched protection off, or no rule exists.
                if i.phase == Phase::Active { prop_assert!(!i.protection_on); }
            }
        }
    }
}
