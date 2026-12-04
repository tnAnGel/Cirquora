use crate::{CountryCode, EngineKind, GeoProfile, GroupConfig, ProxyConfig, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Network path of the GeoIP database download.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GeoipVia {
    /// Through the Tor client (default): GitHub never sees the user's IP address.
    #[default]
    Tor,
    /// Plain HTTPS from this machine. Explicit opt-in: reveals the user's IP to GitHub.
    Direct,
}

impl GeoipVia {
    pub fn as_str(self) -> &'static str {
        match self {
            GeoipVia::Tor => "tor",
            GeoipVia::Direct => "direct",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    /// Closing the GUI stops everything.
    #[default]
    Desktop,
    /// Daemon keeps endpoints running when the GUI closes.
    Background,
}

/// Resource limits; every field enforced by the manager/proxy layers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub max_endpoints: u32,
    pub max_connections_total: u32,
    pub max_connections_per_endpoint: u32,
    pub max_parallel_health_checks: u32,
    pub max_parallel_starts: u32,
    pub event_queue_capacity: u32,
    pub log_retention_rows: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_endpoints: 1000,
            max_connections_total: 8192,
            max_connections_per_endpoint: 512,
            max_parallel_health_checks: 4,
            max_parallel_starts: 16,
            event_queue_capacity: 1024,
            log_retention_rows: 10_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub language: String, // "en" | "ru"
    pub theme: Theme,
    pub run_mode: RunMode,
    pub engine: EngineKind,
    /// Default exit-country preference applied to new endpoints.
    pub default_exit_country: Option<CountryCode>,
    /// Default of `ProxyConfig::unique_exit` for new endpoints (best-effort unique exit IPs).
    pub unique_exit_default: bool,
    pub auto_reconnect: bool,
    /// Resolve DNS through Tor (always true for proxies; surfaced for transparency).
    pub dns_via_tor: bool,
    pub health_interval_secs: u32,
    pub notifications: bool,
    pub start_minimized: bool,
    pub limits: Limits,
    /// Optional local HTTP API; disabled by default.
    pub api_enabled: bool,
    pub api_port: u16,
    /// Telemetry is not implemented; the flag exists only to make the guarantee explicit.
    pub telemetry: bool,
    /// Keep the local GeoIP database up to date automatically (checked at start, then daily).
    pub geoip_auto_update: bool,
    /// How the GeoIP database is downloaded.
    pub geoip_update_via: GeoipVia,
    /// Whole-system ("direct connect") mode and IP-exposure protection. See `system.rs`.
    pub system: crate::SystemSettings,
    /// Local statistics collection (see `stats.rs`).
    pub stats: crate::StatsSettings,
    /// Also keep the GeoLite2 ASN database (about 9 MB): exit AS number and organisation.
    pub geoip_asn: bool,
    /// Also keep the GeoLite2 City database (about 50 MB): exit city.
    pub geoip_city: bool,
}
impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: "en".into(),
            theme: Theme::System,
            run_mode: RunMode::Desktop,
            engine: EngineKind::Arti,
            default_exit_country: None,
            unique_exit_default: true,
            auto_reconnect: true,
            dns_via_tor: true,
            health_interval_secs: 60,
            notifications: true,
            start_minimized: false,
            limits: Limits::default(),
            api_enabled: false,
            api_port: 17_650,
            telemetry: false,
            geoip_auto_update: true,
            geoip_update_via: GeoipVia::Tor,
            system: crate::SystemSettings::default(),
            stats: crate::StatsSettings::default(),
            geoip_asn: true,
            geoip_city: false,
        }
    }
}

/// Versioned, portable profile (JSON/TOML export & import).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub schema_version: u32,
    #[serde(default)]
    pub settings: Option<AppSettings>,
    #[serde(default)]
    pub groups: Vec<GroupConfig>,
    #[serde(default)]
    pub proxies: Vec<ProxyConfig>,
    #[serde(default)]
    pub geo_profiles: Vec<GeoProfile>,
}
impl Profile {
    pub fn empty() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            settings: None,
            groups: vec![],
            proxies: vec![],
            geo_profiles: vec![],
        }
    }
}
