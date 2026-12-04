use cirquora_core::EngineState;

/// Map Arti bootstrap progress to `EngineState::Bootstrapping`.
/// `frac` is `BootstrapStatus::as_frac()`; capped at 99 because `Ready` is only
/// published after `bootstrap()` has actually returned.
pub fn map_bootstrap(frac: f32, blocked: Option<String>, display: &str) -> EngineState {
    let frac = if frac.is_finite() { frac } else { 0.0 };
    let percent = (frac.clamp(0.0, 1.0) * 100.0).floor().min(99.0) as u8;
    let note = match blocked {
        Some(b) => format!("blocked: {b}"),
        None => display.to_string(),
    };
    EngineState::Bootstrapping { percent, note }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_and_caps() {
        assert_eq!(
            map_bootstrap(0.5, None, "half"),
            EngineState::Bootstrapping {
                percent: 50,
                note: "half".into()
            }
        );
        assert!(matches!(
            map_bootstrap(1.0, None, "x"),
            EngineState::Bootstrapping { percent: 99, .. }
        ));
        assert!(matches!(
            map_bootstrap(f32::NAN, None, "x"),
            EngineState::Bootstrapping { percent: 0, .. }
        ));
        match map_bootstrap(0.1, Some("no net".into()), "x") {
            EngineState::Bootstrapping { note, .. } => assert!(note.contains("no net")),
            _ => panic!(),
        }
    }
}
