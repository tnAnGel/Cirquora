//! Bootstrap progress: `GETINFO status/bootstrap-phase` and `STATUS_CLIENT` events -> [`EngineState`].

use crate::proto::{kv, tokenize};
use cirquora_core::EngineState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootstrapStatus {
    pub severity: String,
    pub progress: u8,
    pub tag: String,
    pub summary: String,
    /// Present on `WARN` lines: Tor says why it is stuck.
    pub warning: Option<String>,
    pub reason: Option<String>,
}

/// Parse `NOTICE BOOTSTRAP PROGRESS=.. TAG=.. SUMMARY=".."` (the text after `STATUS_CLIENT `
/// or after `status/bootstrap-phase=`). `None` for other STATUS_CLIENT actions.
pub fn parse_bootstrap(line: &str) -> Option<BootstrapStatus> {
    let t = tokenize(line);
    if t.len() < 2 || t[1].key.is_some() || t[1].value != "BOOTSTRAP" {
        return None;
    }
    let progress: u32 = kv(&t, "PROGRESS")?.parse().ok()?;
    Some(BootstrapStatus {
        severity: t[0].value.clone(),
        progress: progress.min(100) as u8,
        tag: kv(&t, "TAG").unwrap_or("").to_string(),
        summary: kv(&t, "SUMMARY").unwrap_or("").to_string(),
        warning: kv(&t, "WARNING").map(str::to_string),
        reason: kv(&t, "REASON").map(str::to_string),
    })
}

/// `Ready` only at 100 %; everything else is `Bootstrapping` capped at 99 so a half-finished
/// bootstrap can never look complete. Warnings are appended to the note (honest "blocked" hint).
pub fn map_bootstrap(s: &BootstrapStatus) -> EngineState {
    if s.progress >= 100 {
        return EngineState::Ready;
    }
    let mut note = if s.summary.is_empty() {
        s.tag.clone()
    } else {
        s.summary.clone()
    };
    if let Some(w) = &s.warning {
        note = format!("{note} (warning: {w})");
    }
    EngineState::Bootstrapping {
        percent: s.progress.min(99),
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_notice() {
        let s = parse_bootstrap(
            r#"NOTICE BOOTSTRAP PROGRESS=75 TAG=enough_dirinfo SUMMARY="Loaded enough directory info to build circuits""#,
        )
        .unwrap();
        assert_eq!(s.progress, 75);
        assert_eq!(s.tag, "enough_dirinfo");
        assert_eq!(
            map_bootstrap(&s),
            EngineState::Bootstrapping {
                percent: 75,
                note: "Loaded enough directory info to build circuits".into()
            }
        );
    }

    #[test]
    fn done_is_ready() {
        let s =
            parse_bootstrap(r#"NOTICE BOOTSTRAP PROGRESS=100 TAG=done SUMMARY="Done""#).unwrap();
        assert_eq!(map_bootstrap(&s), EngineState::Ready);
    }

    #[test]
    fn warning_is_surfaced() {
        let s = parse_bootstrap(
            r#"WARN BOOTSTRAP PROGRESS=10 TAG=conn_done SUMMARY="Connected to a relay" WARNING="Connection timed out" REASON=TIMEOUT COUNT=3"#,
        )
        .unwrap();
        assert_eq!(s.reason.as_deref(), Some("TIMEOUT"));
        match map_bootstrap(&s) {
            EngineState::Bootstrapping { percent, note } => {
                assert_eq!(percent, 10);
                assert!(note.contains("Connection timed out"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn other_status_client_events_ignored() {
        assert!(parse_bootstrap("NOTICE CIRCUIT_ESTABLISHED").is_none());
        assert!(parse_bootstrap("NOTICE BOOTSTRAP TAG=x").is_none()); // no PROGRESS
        assert!(parse_bootstrap("").is_none());
        assert!(parse_bootstrap("NOTICE BOOTSTRAP PROGRESS=abc").is_none());
    }

    #[test]
    fn progress_clamped() {
        let s = parse_bootstrap("NOTICE BOOTSTRAP PROGRESS=250 TAG=x").unwrap();
        assert_eq!(s.progress, 100);
    }
}
