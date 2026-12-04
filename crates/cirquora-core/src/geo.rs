use serde::{Deserialize, Serialize};
use std::fmt;

/// ISO 3166-1 alpha-2 country code, stored upper-case.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CountryCode(String);

impl CountryCode {
    pub fn new(code: &str) -> Option<Self> {
        let c = code.trim();
        if c.len() == 2 && c.chars().all(|ch| ch.is_ascii_alphabetic()) {
            Some(Self(c.to_ascii_uppercase()))
        } else {
            None
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for CountryCode {
    type Error = String;
    fn try_from(v: String) -> Result<Self, String> {
        Self::new(&v).ok_or_else(|| format!("invalid country code: {v}"))
    }
}
impl From<CountryCode> for String {
    fn from(c: CountryCode) -> String {
        c.0
    }
}
impl fmt::Display for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Exit-relay country policy.
///
/// With `strict = true` the engine MUST fail the connection when no matching
/// exit is available; it may never silently relax the policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeoPolicy {
    /// Allowed exit countries. Empty = any.
    pub allow: Vec<CountryCode>,
    /// Excluded exit countries.
    pub exclude: Vec<CountryCode>,
    pub strict: bool,
}

impl GeoPolicy {
    pub fn is_unrestricted(&self) -> bool {
        self.allow.is_empty() && self.exclude.is_empty()
    }
    pub fn permits(&self, c: &CountryCode) -> bool {
        !self.exclude.contains(c) && (self.allow.is_empty() || self.allow.contains(c))
    }
}

/// Saved named geo policy (geo profile).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoProfile {
    pub id: crate::ProfileId,
    pub name: String,
    pub policy: GeoPolicy,
}

/// Fact observed through a real probe. Never fabricated.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitInfo {
    pub ip: Option<std::net::IpAddr>,
    pub country: Option<CountryCode>,
    /// City from the local GeoLite2 City database (English name); `None` if not installed/known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    /// Autonomous system number from the local GeoLite2 ASN database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asn: Option<u32>,
    /// Autonomous system organisation (e.g. `HETZNER-AS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asn_org: Option<String>,
}

/// Lifecycle of the local GeoIP database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeoipState {
    /// No database installed yet and none being fetched right now.
    Missing,
    /// First download in progress.
    Downloading,
    Ready,
    /// A newer database is downloading; the old one keeps serving lookups.
    Updating,
    /// No database and the last attempt failed.
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoipEditionStatus {
    /// Upstream name, e.g. `GeoLite2-Country`.
    pub edition: String,
    /// Unix seconds of the database build.
    pub build_epoch: i64,
    pub size: u64,
}

/// Measured status of the local GeoIP database (see docs/design-notes.md).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoipStatus {
    pub state: GeoipState,
    /// Build date of the primary database, `YYYY-MM-DD`.
    pub version: Option<String>,
    pub build_epoch: Option<i64>,
    /// `tor` or `direct`: the path the last successful check used.
    pub source: Option<String>,
    pub last_checked: Option<i64>,
    pub last_updated: Option<i64>,
    /// Last failure (kept while an older database still serves lookups).
    pub error: Option<String>,
    /// The next check waits for the Tor client to become ready.
    pub waiting_for_tor: bool,
    pub editions: Vec<GeoipEditionStatus>,
}

/// Static English names for ISO codes, for display only (data comes from the engine).
pub fn country_name(code: &str) -> Option<&'static str> {
    COUNTRIES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(code))
        .map(|(_, n)| *n)
}

pub const COUNTRIES: &[(&str, &str)] = &[
    ("AL", "Albania"),
    ("AR", "Argentina"),
    ("AT", "Austria"),
    ("AU", "Australia"),
    ("BE", "Belgium"),
    ("BG", "Bulgaria"),
    ("BR", "Brazil"),
    ("CA", "Canada"),
    ("CH", "Switzerland"),
    ("CL", "Chile"),
    ("CZ", "Czechia"),
    ("DE", "Germany"),
    ("DK", "Denmark"),
    ("EE", "Estonia"),
    ("ES", "Spain"),
    ("FI", "Finland"),
    ("FR", "France"),
    ("GB", "United Kingdom"),
    ("GR", "Greece"),
    ("HK", "Hong Kong"),
    ("HR", "Croatia"),
    ("HU", "Hungary"),
    ("IE", "Ireland"),
    ("IL", "Israel"),
    ("IN", "India"),
    ("IS", "Iceland"),
    ("IT", "Italy"),
    ("JP", "Japan"),
    ("KR", "South Korea"),
    ("LT", "Lithuania"),
    ("LU", "Luxembourg"),
    ("LV", "Latvia"),
    ("MD", "Moldova"),
    ("MX", "Mexico"),
    ("NL", "Netherlands"),
    ("NO", "Norway"),
    ("NZ", "New Zealand"),
    ("PL", "Poland"),
    ("PT", "Portugal"),
    ("RO", "Romania"),
    ("RS", "Serbia"),
    ("RU", "Russia"),
    ("SE", "Sweden"),
    ("SG", "Singapore"),
    ("SI", "Slovenia"),
    ("SK", "Slovakia"),
    ("TR", "Turkey"),
    ("UA", "Ukraine"),
    ("US", "United States"),
    ("ZA", "South Africa"),
];
