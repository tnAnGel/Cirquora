//! Whole-system mode in the shell: the `system_*` command bodies over [`Api`] (so they work on both
//! backends), their input validation, the emergency-restore fallback and the quit decision.
//!
//! Error codes reach the UI untouched as `{ code, message }`: `helper_missing`,
//! `protection_unavailable`, `confirmation_required`, `wrong_state` come from the daemon
//! (`cirquora_ipc::system_codes`); this module adds `invalid_config` (bad arguments) and
//! `restore_incomplete`.

use crate::api::Api;
use crate::error::AppError;
use async_trait::async_trait;
use cirquora_core::{
    AppSettings, ConnectMode, ProtectionState, SystemSettings, SystemState, SystemStatus, LANES_MAX,
};
use cirquora_ipc::{Command, SystemRefreshResult, SystemRestoreResult};
use serde_json::Value;

pub const HELPER_MISSING: &str = "helper_missing";
pub const RESTORE_INCOMPLETE: &str = "restore_incomplete";

/// `mode` as sent by the UI: `whole_system` | `proxy_pool` (anything else is an `invalid_config`).
pub fn parse_mode(mode: Option<String>) -> Result<Option<ConnectMode>, AppError> {
    match mode.as_deref() {
        None => Ok(None),
        Some("whole_system") => Ok(Some(ConnectMode::WholeSystem)),
        Some("proxy_pool") => Ok(Some(ConnectMode::ProxyPool)),
        Some(_) => Err(AppError::invalid(
            "mode must be `whole_system` or `proxy_pool`",
        )),
    }
}

/// Lane ids of `system_refresh_lanes`: at most `LANES_MAX` distinct ids, each `<= LANES_MAX`
/// (`None`/empty = all lanes).
pub fn lane_ids(ids: Option<Vec<u32>>) -> Result<Vec<u8>, AppError> {
    let ids = ids.unwrap_or_default();
    if ids.len() > LANES_MAX as usize {
        return Err(AppError::invalid(format!(
            "at most {LANES_MAX} lane ids per call"
        )));
    }
    let mut out: Vec<u8> = Vec::with_capacity(ids.len());
    for id in ids {
        if id > LANES_MAX as u32 {
            return Err(AppError::invalid(format!(
                "lane id {id} is out of range (0-{LANES_MAX})"
            )));
        }
        if !out.contains(&(id as u8)) {
            out.push(id as u8);
        }
    }
    Ok(out)
}

/// Full validation of the system block (lanes 8-22, rotation floor, country list; country codes are
/// validated by their type).
pub fn validate_system_settings(s: &SystemSettings) -> Result<(), AppError> {
    Ok(s.validate()?)
}

/// Error codes after which the restore may be done by the elevated emergency tool instead (no daemon
/// reachable, or its helper is gone).
pub fn restore_fallback_applies(code: &str) -> bool {
    matches!(code, HELPER_MISSING | "ipc" | "unsupported" | "internal")
}

/// The daemonless restore (implemented by `HelperService::emergency_restore`).
#[async_trait]
pub trait EmergencyRestore: Send + Sync {
    async fn run(&self) -> Result<(), AppError>;
}

impl Api {
    pub async fn system_status(&self) -> Result<SystemStatus, AppError> {
        self.typed_pub(Command::SystemStatus).await
    }

    pub async fn system_connect(&self, mode: Option<String>) -> Result<SystemStatus, AppError> {
        let mode = parse_mode(mode)?;
        // The desktop never weakens the kill switch for an incomplete relay list (CLI-only, per connect).
        self.typed_pub(Command::SystemConnect {
            mode,
            accept_incomplete_relay_list: false,
        })
        .await
    }

    pub async fn system_disconnect(
        &self,
        restore_network: Option<bool>,
    ) -> Result<SystemStatus, AppError> {
        self.typed_pub(Command::SystemDisconnect {
            restore_network: restore_network.unwrap_or(false),
        })
        .await
    }

    /// Restore through the daemon/manager. A partial result (something could not be removed) is an
    /// error, never a success.
    pub async fn system_restore(&self) -> Result<SystemStatus, AppError> {
        let r: SystemRestoreResult = self.typed_pub(Command::SystemRestore).await?;
        if !r.errors.is_empty() {
            return Err(AppError::new(
                RESTORE_INCOMPLETE,
                format!(
                    "the network could not be fully restored ({}); run cirquora-restore as administrator",
                    r.errors.join("; ")
                ),
            ));
        }
        self.system_status().await
    }

    /// `confirmed` is the user's answer to the "this exposes your IP address" question; switching OFF
    /// without it is `confirmation_required`.
    pub async fn system_set_protection(
        &self,
        enabled: bool,
        confirmed: Option<bool>,
    ) -> Result<SystemStatus, AppError> {
        self.typed_pub(Command::SystemSetProtection {
            enabled,
            confirmed: confirmed.unwrap_or(false),
        })
        .await
    }

    pub async fn system_refresh_lanes(
        &self,
        ids: Option<Vec<u32>>,
    ) -> Result<SystemStatus, AppError> {
        let ids = lane_ids(ids)?;
        let _: SystemRefreshResult = self.typed_pub(Command::SystemRefreshLanes { ids }).await?;
        self.system_status().await
    }

    pub async fn system_settings_get(&self) -> Result<SystemSettings, AppError> {
        Ok(self.get_settings().await?.system)
    }

    /// Replace only the `system` block of the saved settings.
    pub async fn system_settings_set(
        &self,
        settings: SystemSettings,
    ) -> Result<SystemSettings, AppError> {
        validate_system_settings(&settings)?;
        let mut app: AppSettings = self.get_settings().await?;
        app.system = settings;
        Ok(self.set_settings(app).await?.system)
    }
}

/// Restore through the backend; when no daemon/helper answers, through `fallback` (the elevated
/// `cirquora-restore`), then report the measured status.
pub async fn restore_with_fallback(
    api: &Api,
    fallback: &dyn EmergencyRestore,
) -> Result<SystemStatus, AppError> {
    match api.system_restore().await {
        Ok(s) => Ok(s),
        Err(e) if restore_fallback_applies(&e.code) => {
            tracing::warn!(error = %e, "restore through the daemon failed; using the emergency tool");
            fallback.run().await?;
            // The daemon may still be down: a missing status is not a failed restore.
            Ok(api
                .system_status()
                .await
                .unwrap_or_else(|_| SystemStatus::disconnected(&SystemSettings::default())))
        }
        Err(e) => Err(e),
    }
}

// ------------------------------------------------------------------------------------- quit rule

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitDecision {
    Proceed,
    /// Tell the user once that the rules stay active; the next quit goes through.
    Warn,
}

/// True when firewall rules are (or may be) in force: protection armed/blocking, or an active whole-system session.
pub fn rules_armed(s: &SystemStatus) -> bool {
    matches!(
        s.protection,
        ProtectionState::Armed | ProtectionState::Blocking { .. }
    )
}

/// Quitting while protection is armed warns once per run (`warned` = already warned).
pub fn quit_decision(status: Option<&SystemStatus>, warned: bool) -> QuitDecision {
    match status {
        Some(s) if rules_armed(s) && !warned => QuitDecision::Warn,
        _ => QuitDecision::Proceed,
    }
}

/// Stable tag of a system state (notification transitions, tray labels).
pub fn state_tag(s: &SystemState) -> &'static str {
    match s {
        SystemState::Disconnected => "disconnected",
        SystemState::Preparing => "preparing",
        SystemState::Connecting { .. } => "connecting",
        SystemState::Connected => "connected",
        SystemState::Degraded { .. } => "degraded",
        SystemState::Blocked => "blocked",
        SystemState::Disconnecting => "disconnecting",
        SystemState::Failed { .. } => "failed",
    }
}

pub fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::SystemSettings;

    fn st(state: SystemState, p: ProtectionState) -> SystemStatus {
        let mut s = SystemStatus::disconnected(&SystemSettings::default());
        s.state = state;
        s.protection = p;
        s
    }

    #[test]
    fn mode_is_a_closed_enum() {
        assert_eq!(parse_mode(None).unwrap(), None);
        assert_eq!(
            parse_mode(Some("whole_system".into())).unwrap(),
            Some(ConnectMode::WholeSystem)
        );
        assert_eq!(
            parse_mode(Some("proxy_pool".into())).unwrap(),
            Some(ConnectMode::ProxyPool)
        );
        for bad in ["", "WholeSystem", "whole-system", "vpn", "whole_system "] {
            assert_eq!(
                parse_mode(Some(bad.into())).unwrap_err().code,
                "invalid_config",
                "{bad:?}"
            );
        }
    }

    #[test]
    fn lane_ids_are_bounded_and_deduplicated() {
        assert_eq!(lane_ids(None).unwrap(), Vec::<u8>::new());
        assert_eq!(lane_ids(Some(vec![3, 1, 3])).unwrap(), vec![3, 1]);
        assert!(lane_ids(Some(vec![22])).is_ok());
        assert!(lane_ids(Some(vec![23])).is_err());
        assert!(lane_ids(Some(vec![256])).is_err(), "no u8 wrap-around");
        assert!(lane_ids(Some(vec![u32::MAX])).is_err());
        assert!(lane_ids(Some((0..23).collect())).is_err(), "too many ids");
    }

    #[test]
    fn lanes_must_be_8_to_22_everywhere() {
        let mut s = SystemSettings::default();
        for n in [8u8, 12, 22] {
            s.lanes = n;
            assert!(validate_system_settings(&s).is_ok(), "{n}");
        }
        for n in [0u8, 7, 23, 255] {
            s.lanes = n;
            assert_eq!(
                validate_system_settings(&s).unwrap_err().code,
                "invalid_config",
                "{n}"
            );
        }
        s.lanes = 12;
        s.lane_rotation_secs = Some(59);
        assert!(validate_system_settings(&s).is_err());
        s.lane_rotation_secs = Some(60);
        assert!(validate_system_settings(&s).is_ok());
        s.exit_countries = (0..65)
            .map(|i| {
                cirquora_core::CountryCode::new(&format!(
                    "{}{}",
                    (b'A' + (i / 26) as u8) as char,
                    (b'A' + (i % 26) as u8) as char
                ))
                .unwrap()
            })
            .collect();
        assert!(
            validate_system_settings(&s).is_err(),
            "more than 64 countries"
        );
    }

    #[test]
    fn fallback_only_for_unreachable_daemon_or_helper() {
        for c in ["helper_missing", "ipc", "unsupported"] {
            assert!(restore_fallback_applies(c), "{c}");
        }
        for c in [
            "wrong_state",
            "confirmation_required",
            "netd_failed",
            "invalid_config",
        ] {
            assert!(!restore_fallback_applies(c), "{c}");
        }
    }

    #[test]
    fn quit_warns_once_while_rules_are_armed() {
        let armed = st(SystemState::Connected, ProtectionState::Armed);
        let blocking = st(
            SystemState::Blocked,
            ProtectionState::Blocking { since_ms: 1 },
        );
        let off = st(SystemState::Connected, ProtectionState::Off);
        let idle = st(SystemState::Disconnected, ProtectionState::Off);
        assert_eq!(quit_decision(Some(&armed), false), QuitDecision::Warn);
        assert_eq!(quit_decision(Some(&blocking), false), QuitDecision::Warn);
        assert_eq!(
            quit_decision(Some(&armed), true),
            QuitDecision::Proceed,
            "only once"
        );
        assert_eq!(quit_decision(Some(&off), false), QuitDecision::Proceed);
        assert_eq!(quit_decision(Some(&idle), false), QuitDecision::Proceed);
        assert_eq!(quit_decision(None, false), QuitDecision::Proceed);
    }
}
