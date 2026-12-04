use crate::{CountryCode, ExitInfo, GeoPolicy, GroupId, HealthState, ProxyId};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Socks5,
    HttpConnect,
}

/// Recovery tuning. All fields optional in groups/proxies (inheritance); resolved before use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoverySettings {
    pub enabled: bool,
    /// Max consecutive recovery attempts before the endpoint stays `Failed` (circuit breaker opens).
    pub max_attempts: u32,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
    /// Auto-recover: while the user wants the endpoint running (it was started and not stopped),
    /// an endpoint that ends up `Failed` (circuit open, attempts exhausted, listener/engine error)
    /// is restarted again and again with a slow, jittered cadence ([`LONG_TAIL_MIN_SECS`] ..
    /// [`LONG_TAIL_MAX_SECS`]) instead of staying failed forever. An endpoint the user stopped is
    /// never restarted. Defaults to on (also for stored documents that predate the field).
    pub auto_recover: bool,
}
impl Default for RecoverySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_attempts: 5,
            base_backoff_ms: 1_000,
            max_backoff_ms: 60_000,
            auto_recover: true,
        }
    }
}

/// Long-tail auto-recovery cadence: after the fast attempts are used up, an endpoint that is still
/// wanted is retried every `LONG_TAIL_MIN_SECS ..= LONG_TAIL_MAX_SECS` seconds (jittered, capped).
pub const LONG_TAIL_MIN_SECS: u64 = 30;
pub const LONG_TAIL_MAX_SECS: u64 = 60;

/// Upper bounds accepted for recovery tuning (sanity, not policy).
pub const MAX_RECOVERY_ATTEMPTS: u32 = 1_000;
pub const MAX_RECOVERY_BACKOFF_MS: u64 = 24 * 3600 * 1000;

impl RecoverySettings {
    pub fn validate(&self) -> crate::Result<()> {
        if self.max_attempts > MAX_RECOVERY_ATTEMPTS {
            return Err(crate::CirquoraError::InvalidConfig(format!(
                "recovery max_attempts must be at most {MAX_RECOVERY_ATTEMPTS}"
            )));
        }
        if self.base_backoff_ms > MAX_RECOVERY_BACKOFF_MS
            || self.max_backoff_ms > MAX_RECOVERY_BACKOFF_MS
        {
            return Err(crate::CirquoraError::InvalidConfig(
                "recovery backoff must be at most 24 hours".into(),
            ));
        }
        Ok(())
    }
}

/// Minimum automatic rotation interval (seconds); lower values would churn circuits for no gain.
pub const MIN_ROTATION_INTERVAL_SECS: u64 = 30;
/// Upper bound accepted for the rotation interval (one week).
pub const MAX_ROTATION_INTERVAL_SECS: u64 = 7 * 24 * 3600;

/// How an endpoint's exit IP changes over time.
///
/// * `interval_secs`: request a new circuit (new exit IP) automatically every N seconds
///   (minimum [`MIN_ROTATION_INTERVAL_SECS`]); `None` = only on demand.
/// * `sticky`: keep the current exit IP for as long as possible. A sticky endpoint is never
///   rotated by Cirquora on its own (no timer, and it never yields in a uniqueness conflict);
///   only an explicit "new IP" request changes it. Best effort: Tor itself still replaces
///   circuits when they expire, so the IP can change without Cirquora's involvement.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RotationPolicy {
    pub interval_secs: Option<u64>,
    pub sticky: bool,
}

impl RotationPolicy {
    pub fn validate(&self) -> crate::Result<()> {
        if let Some(n) = self.interval_secs {
            if !(MIN_ROTATION_INTERVAL_SECS..=MAX_ROTATION_INTERVAL_SECS).contains(&n) {
                return Err(crate::CirquoraError::InvalidConfig(format!(
                    "rotation interval must be {MIN_ROTATION_INTERVAL_SECS}-{MAX_ROTATION_INTERVAL_SECS} seconds"
                )));
            }
            if self.sticky {
                return Err(crate::CirquoraError::InvalidConfig(
                    "a sticky endpoint is never rotated automatically; clear the interval or the sticky flag"
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

fn default_true() -> bool {
    true
}

/// Group-level defaults inherited by proxies; per-proxy `Some(..)` overrides.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overridable {
    pub geo: Option<GeoPolicy>,
    pub recovery: Option<RecoverySettings>,
    /// Inherited by endpoints without their own `rotation`.
    pub rotation: Option<RotationPolicy>,
    /// Suggested `unique_exit` for *new* endpoints of the group (the flag itself lives on
    /// each endpoint; clients use this to pre-fill their creation form).
    pub unique_exit: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupConfig {
    pub id: GroupId,
    pub name: String,
    #[serde(default)]
    pub defaults: Overridable,
}

/// Credentials for non-loopback listeners (stored via keychain; only a reference lives in config).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenAuth {
    pub username: String,
    /// Keychain entry name; the secret itself is never serialized into configs/exports.
    pub secret_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyConfig {
    pub id: ProxyId,
    pub name: String,
    #[serde(default)]
    pub group: Option<GroupId>,
    pub listen_ip: IpAddr,
    /// 0 is rejected; use the port allocator to pick a free one.
    pub listen_port: u16,
    pub protocol: Protocol,
    #[serde(default)]
    pub overrides: Overridable,
    /// Explicit opt-in for non-loopback binding; requires `auth`.
    #[serde(default)]
    pub allow_external: bool,
    #[serde(default)]
    pub auth: Option<ListenAuth>,
    #[serde(default)]
    pub auto_start: bool,
    /// Best-effort exit-IP uniqueness inside the pool: Cirquora probes the exit and rotates
    /// this endpoint's circuit while another serving endpoint shares its exit IP. Tor itself
    /// does not guarantee distinct exits. Defaults to `AppSettings::unique_exit_default`.
    #[serde(default = "default_true")]
    pub unique_exit: bool,
    /// Automatic / sticky rotation; `None` inherits the group default (else on demand only).
    #[serde(default)]
    pub rotation: Option<RotationPolicy>,
}

impl ProxyConfig {
    pub fn new(name: impl Into<String>, port: u16, protocol: Protocol) -> Self {
        Self {
            id: ProxyId::new(),
            name: name.into(),
            group: None,
            listen_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            listen_port: port,
            protocol,
            overrides: Overridable::default(),
            allow_external: false,
            auth: None,
            auto_start: false,
            unique_exit: true,
            rotation: None,
        }
    }
    pub fn endpoint(&self) -> String {
        match self.listen_ip {
            IpAddr::V4(ip) => format!("{ip}:{}", self.listen_port),
            IpAddr::V6(ip) => format!("[{ip}]:{}", self.listen_port),
        }
    }
}

/// Effective settings after group inheritance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveSettings {
    pub geo: GeoPolicy,
    pub recovery: RecoverySettings,
    pub rotation: Option<RotationPolicy>,
    pub unique_exit: bool,
}

pub fn resolve(proxy: &ProxyConfig, group: Option<&GroupConfig>) -> EffectiveSettings {
    let g = group.map(|g| &g.defaults);
    EffectiveSettings {
        geo: proxy
            .overrides
            .geo
            .clone()
            .or_else(|| g.and_then(|d| d.geo.clone()))
            .unwrap_or_default(),
        recovery: proxy
            .overrides
            .recovery
            .clone()
            .or_else(|| g.and_then(|d| d.recovery.clone()))
            .unwrap_or_default(),
        rotation: proxy
            .rotation
            .clone()
            .or_else(|| g.and_then(|d| d.rotation.clone())),
        unique_exit: proxy.unique_exit,
    }
}

/// Live, aggregated runtime view of one proxy endpoint. Every field is measured, never invented.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProxyStatus {
    pub id: ProxyId,
    pub state: HealthState,
    pub exit: Option<ExitInfo>,
    pub latency_ms: Option<u32>,
    pub uptime_secs: u64,
    pub active_connections: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub last_error: Option<String>,
    /// Unix seconds of last active probe.
    pub last_check: Option<i64>,
    /// Unix seconds when the observed exit IP last changed (first observation included).
    #[serde(default)]
    pub ip_changed_at: Option<i64>,
    /// `Some(true)`: no other serving endpoint shares this exit IP; `Some(false)`: at least one
    /// does (a *measured* duplicate); `None`: unknown (not serving / exit IP not observed).
    #[serde(default)]
    pub exit_unique: Option<bool>,
    /// Unix seconds of the next automatic restart attempt of a `Failed` endpoint whose
    /// auto-recover is on and which the user still wants running; `None` otherwise.
    #[serde(default)]
    pub next_retry_at: Option<i64>,
}

impl ProxyStatus {
    pub fn stopped(id: ProxyId) -> Self {
        Self {
            id,
            state: HealthState::Stopped,
            exit: None,
            latency_ms: None,
            uptime_secs: 0,
            active_connections: 0,
            bytes_in: 0,
            bytes_out: 0,
            last_error: None,
            last_check: None,
            ip_changed_at: None,
            exit_unique: None,
            next_retry_at: None,
        }
    }
    pub fn country(&self) -> Option<&CountryCode> {
        self.exit.as_ref().and_then(|e| e.country.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_json_without_new_fields_still_loads() {
        let old = r#"{"id":"p1","name":"a","listen_ip":"127.0.0.1","listen_port":9050,"protocol":"socks5"}"#;
        let p: ProxyConfig = serde_json::from_str(old).unwrap();
        assert!(p.unique_exit, "defaults to unique exits");
        assert_eq!(p.rotation, None);
        let st = r#"{"id":"p1","state":"stopped","exit":null,"latency_ms":null,"uptime_secs":0,"active_connections":0,"bytes_in":0,"bytes_out":0,"last_error":null,"last_check":null}"#;
        let s: ProxyStatus = serde_json::from_str(st).unwrap();
        assert_eq!((s.ip_changed_at, s.exit_unique), (None, None));
        assert_eq!(s.next_retry_at, None);
    }

    #[test]
    fn auto_recover_defaults_on_for_old_documents() {
        // A stored recovery override that predates the field keeps working and gets auto-recover on.
        let old =
            r#"{"enabled":true,"max_attempts":3,"base_backoff_ms":500,"max_backoff_ms":4000}"#;
        let r: RecoverySettings = serde_json::from_str(old).unwrap();
        assert!(r.auto_recover);
        assert_eq!(r.max_attempts, 3);
        assert!(RecoverySettings::default().auto_recover);
        let off: RecoverySettings = serde_json::from_str(r#"{"auto_recover":false}"#).unwrap();
        assert!(!off.auto_recover && off.enabled);
        // inheritance: proxy override wins over the group default, else the group, else default on
        let mut g = GroupConfig {
            id: GroupId::new(),
            name: "g".into(),
            defaults: Overridable::default(),
        };
        let mut p = ProxyConfig::new("a", 9050, Protocol::Socks5);
        assert!(resolve(&p, Some(&g)).recovery.auto_recover);
        g.defaults.recovery = Some(off.clone());
        assert!(!resolve(&p, Some(&g)).recovery.auto_recover);
        p.overrides.recovery = Some(RecoverySettings::default());
        assert!(resolve(&p, Some(&g)).recovery.auto_recover);
    }

    #[test]
    fn recovery_validation_bounds() {
        assert!(RecoverySettings::default().validate().is_ok());
        let bad = RecoverySettings {
            max_attempts: MAX_RECOVERY_ATTEMPTS + 1,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
        let bad = RecoverySettings {
            max_backoff_ms: MAX_RECOVERY_BACKOFF_MS + 1,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn rotation_validation_and_inheritance() {
        assert!(RotationPolicy::default().validate().is_ok());
        let ok = RotationPolicy {
            interval_secs: Some(30),
            sticky: false,
        };
        assert!(ok.validate().is_ok());
        let low = RotationPolicy {
            interval_secs: Some(29),
            sticky: false,
        };
        assert!(low.validate().is_err());
        let both = RotationPolicy {
            interval_secs: Some(60),
            sticky: true,
        };
        assert!(both.validate().is_err());
        let sticky = RotationPolicy {
            interval_secs: None,
            sticky: true,
        };
        assert!(sticky.validate().is_ok());

        let mut g = GroupConfig {
            id: GroupId::new(),
            name: "g".into(),
            defaults: Overridable::default(),
        };
        g.defaults.rotation = Some(ok.clone());
        let mut p = ProxyConfig::new("a", 9050, Protocol::Socks5);
        assert_eq!(resolve(&p, Some(&g)).rotation, Some(ok));
        p.rotation = Some(sticky.clone());
        assert_eq!(resolve(&p, Some(&g)).rotation, Some(sticky));
        assert!(resolve(&p, None).rotation.is_some());
    }
}
