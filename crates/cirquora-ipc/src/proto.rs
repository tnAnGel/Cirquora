//! Wire types shared by daemon, CLI and GUI.
//!
//! Framing: one JSON document per line (`\n` terminated, UTF-8, never contains a raw newline).
//!
//! Client -> server request:  `{"id":1,"protocol_version":1,"method":"list_proxies","params":{..}}`
//! Server -> client response: `{"id":1,"result":<json>}` or `{"id":1,"error":{"code":"..","message":".."}}`
//! Server -> client event:    `{"event":{"type":"status_batch",..}}` (only after `subscribe`)
//!
//! `params` may be omitted for commands without parameters.

pub use cirquora_core::ConnectMode;
use cirquora_core::{
    ActivityEvent, AppSettings, CirquoraError, EngineKind, EngineState, ExitIpStat, ExitSort,
    GeoPolicy, GeoProfile, GeoipStatus, GroupConfig, GroupId, HealthState, ProfileId, ProxyConfig,
    ProxyId, ProxyStatus, RecoverySettings, RotationPolicy, StatsRange, SystemStatus,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Bumped on any incompatible change. The server rejects requests announcing a newer version.
pub const PROTOCOL_VERSION: u32 = 1;

fn default_version() -> u32 {
    PROTOCOL_VERSION
}

fn default_true() -> bool {
    true
}

/// Event subscription topics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Coalesced `status_batch` events (<= 4 Hz).
    Status,
    /// `engine` state changes.
    Engine,
    /// `activity` log records.
    Activity,
    /// `config_changed` notifications.
    Config,
    /// `geoip_status` / `geoip_updated` (GeoIP database lifecycle).
    Geoip,
    /// `stats_updated` (statistics changed; coalesced to at most one per 5 s).
    Stats,
    /// Whole-system mode: `system` (coalesced `SystemStatus`, <= 4 Hz) and `system_blocked`.
    System,
}

/// Statistics export format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsExportFormat {
    Json,
    Csv,
}

fn default_exit_limit() -> u32 {
    100
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileFormat {
    Json,
    Toml,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivityQueryParams {
    pub min_level: Option<cirquora_core::LogLevel>,
    pub component: Option<String>,
    pub proxy: Option<ProxyId>,
    pub text: Option<String>,
    /// Max (newest) entries; the server caps this.
    pub limit: Option<u32>,
    /// Only entries with `ts_ms >= since_ms`.
    pub since_ms: Option<i64>,
}

/// The complete command surface. Method names are the snake_case variant names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Command {
    /// -> `Pong`
    Ping,
    /// Ask the daemon to stop gracefully (ordered, bounded shutdown; releases every port and
    /// the socket). Answered with `{"stopping":true}` before the daemon exits. Authorized
    /// like every other command: by the socket's OS permissions.
    Shutdown,
    /// -> `VersionInfo`
    Version,
    /// -> `{"subscribed":[Topic..]}` (all active topics)
    Subscribe {
        topics: Vec<Topic>,
    },
    Unsubscribe {
        topics: Vec<Topic>,
    },

    /// -> `EngineStatusDto`
    EngineStatus,
    /// Bootstrap the Tor client (waits for Ready/failure). -> `EngineStatusDto`
    EngineStart,
    /// Stops all endpoints, then the engine. -> `EngineStatusDto`
    EngineStop,
    /// -> `null`
    EngineRefreshCircuits,

    /// -> `OverviewDto`
    Overview,
    /// New identity (new circuit, typically a new exit IP) for specific endpoints only; all
    /// others are untouched. Honors `unique_exit`. With `wait` (default) answers when each
    /// endpoint converged (bounded; unfinished ones are reported `pending`). -> `[RotateResultDto]`
    RotateIp {
        ids: Vec<ProxyId>,
        #[serde(default = "default_true")]
        wait: bool,
    },
    /// `rotate_ip` for every serving endpoint. -> `[RotateResultDto]`
    RotateIpAll {
        #[serde(default = "default_true")]
        wait: bool,
    },
    /// -> `[ProxyView]`
    ListProxies,
    /// -> `ProxyView`
    GetProxy {
        id: ProxyId,
    },
    /// -> `ProxyView`
    CreateProxy {
        config: ProxyConfig,
    },
    /// -> `ProxyView`
    UpdateProxy {
        config: ProxyConfig,
    },
    /// -> `null`
    DeleteProxy {
        id: ProxyId,
    },
    /// Waits until the endpoint is serving or failed (unless `wait` is false: returns once
    /// the start was requested). -> `ProxyView`
    StartProxy {
        id: ProxyId,
        #[serde(default = "default_true")]
        wait: bool,
    },
    /// -> `ProxyView`
    StopProxy {
        id: ProxyId,
        #[serde(default)]
        force: bool,
    },
    /// -> `ProxyView`
    RestartProxy {
        id: ProxyId,
    },
    /// -> `SuggestPortResult`
    SuggestPort {
        #[serde(default)]
        preferred: Option<u16>,
    },

    /// -> `[GroupConfig]`
    ListGroups,
    /// -> `GroupConfig`
    UpsertGroup {
        group: GroupConfig,
    },
    /// -> `{"ungrouped":n}`
    DeleteGroup {
        id: GroupId,
    },

    /// -> `[CountryDto]`
    ListCountries,
    /// -> `[GeoProfile]`
    ListGeoProfiles,
    /// -> `GeoProfile`
    UpsertGeoProfile {
        profile: GeoProfile,
    },
    /// -> `null`
    DeleteGeoProfile {
        id: ProfileId,
    },

    /// Local GeoIP database status. -> `GeoipStatus`
    GeoipStatus,
    /// Ask the updater to check for a newer GeoIP database now; answers immediately with the
    /// current status (progress arrives as `geoip_status` events). -> `GeoipStatus`
    GeoipCheckNow,

    /// -> `AppSettings`
    GetSettings,
    /// -> `AppSettings`
    SetSettings {
        settings: AppSettings,
    },

    /// -> `[ActivityEvent]` oldest-to-newest
    ActivityQuery(ActivityQueryParams),
    /// -> `{"text":"<json>"}` (secret-free diagnostics bundle)
    ExportDiagnostics,
    /// -> `ExportResult`
    ExportProfile {
        format: ProfileFormat,
    },
    /// Everything the Statistics screen needs for `range`, in one call. -> `StatsReport`
    StatsReport {
        #[serde(default)]
        range: StatsRange,
        #[serde(default)]
        exit_sort: ExitSort,
        /// Top exit IPs to include (1-1000, default 20).
        #[serde(default)]
        limit: Option<u32>,
        /// The viewer's UTC offset in minutes (east positive, -720..=840) for the activity heatmap.
        #[serde(default)]
        tz_offset_minutes: Option<i32>,
    },
    /// Lifetime statistics overview. -> `StatsOverview`
    StatsOverview,
    /// Paginated, searchable table of exit IPs. -> `StatsExitIpsPage`
    StatsExitIps {
        #[serde(default)]
        sort: ExitSort,
        #[serde(default = "default_exit_limit")]
        limit: u32,
        #[serde(default)]
        offset: u32,
        /// Matches an IP prefix, a country code, an ASN or an organization name.
        #[serde(default)]
        search: Option<String>,
    },
    /// Export the exit-IP statistics (no destinations, no clients). -> `StatsExportResult`
    StatsExport {
        format: StatsExportFormat,
    },
    /// Delete all statistics. -> `null`
    StatsReset,
    /// Whole-system mode status (measured). Also valid when the mode is not compiled in or not
    /// configured: then it is a `disconnected` status. -> `SystemStatus`
    SystemStatus,
    /// Connect the chosen mode (default: the saved `system.mode`, which is updated). `whole_system`
    /// installs the kill switch and the TUN through the privileged helper and returns once they are
    /// measured; lanes come up in the background (follow `system` events). `proxy_pool` starts the
    /// configured endpoints. Error `helper_missing` when the helper is not installed/reachable.
    /// -> `SystemStatus`
    SystemConnect {
        #[serde(default)]
        mode: Option<ConnectMode>,
        /// WEAKENS the kill switch: accept an engine whose relay list is not complete (C Tor), so the
        /// firewall permit for Tor's connections is best-effort. Per connect, never saved. Default `false`:
        /// with protection on, such an engine is refused (`relay_list_incomplete`).
        #[serde(default)]
        accept_incomplete_relay_list: bool,
    },
    /// Disconnect: block, tear down, disarm (reverse order); `restore_network` also runs the
    /// stateless emergency restore. -> `SystemStatus`
    SystemDisconnect {
        #[serde(default)]
        restore_network: bool,
    },
    /// Emergency restore: removes every rule, route, TUN and DNS override. -> `SystemRestoreResult`
    SystemRestore,
    /// Switch the kill switch ("IP exposure protection") on or off at runtime. Switching OFF needs
    /// `confirmed: true` (error `confirmation_required` otherwise). -> `SystemStatus`
    SystemSetProtection {
        enabled: bool,
        #[serde(default)]
        confirmed: bool,
    },
    /// New identity for the given lanes (empty = all). -> `SystemRefreshResult`
    SystemRefreshLanes {
        #[serde(default)]
        ids: Vec<u8>,
    },
    /// -> `ImportResult`
    ImportProfile {
        text: String,
        /// Auto-detected (`{` => JSON, otherwise TOML) when absent.
        #[serde(default)]
        format: Option<ProfileFormat>,
        #[serde(default)]
        dry_run: bool,
        /// Replace all proxies/groups/geo profiles instead of merging.
        #[serde(default)]
        replace: bool,
    },
}

impl Command {
    /// Stable method name (for logging; contains no parameters).
    pub fn method(&self) -> &'static str {
        match self {
            Command::Ping => "ping",
            Command::Shutdown => "shutdown",
            Command::Version => "version",
            Command::Subscribe { .. } => "subscribe",
            Command::Unsubscribe { .. } => "unsubscribe",
            Command::EngineStatus => "engine_status",
            Command::EngineStart => "engine_start",
            Command::EngineStop => "engine_stop",
            Command::EngineRefreshCircuits => "engine_refresh_circuits",
            Command::RotateIp { .. } => "rotate_ip",
            Command::RotateIpAll { .. } => "rotate_ip_all",
            Command::Overview => "overview",
            Command::ListProxies => "list_proxies",
            Command::GetProxy { .. } => "get_proxy",
            Command::CreateProxy { .. } => "create_proxy",
            Command::UpdateProxy { .. } => "update_proxy",
            Command::DeleteProxy { .. } => "delete_proxy",
            Command::StartProxy { .. } => "start_proxy",
            Command::StopProxy { .. } => "stop_proxy",
            Command::RestartProxy { .. } => "restart_proxy",
            Command::SuggestPort { .. } => "suggest_port",
            Command::ListGroups => "list_groups",
            Command::UpsertGroup { .. } => "upsert_group",
            Command::DeleteGroup { .. } => "delete_group",
            Command::ListCountries => "list_countries",
            Command::ListGeoProfiles => "list_geo_profiles",
            Command::UpsertGeoProfile { .. } => "upsert_geo_profile",
            Command::DeleteGeoProfile { .. } => "delete_geo_profile",
            Command::GeoipStatus => "geoip_status",
            Command::GeoipCheckNow => "geoip_check_now",
            Command::GetSettings => "get_settings",
            Command::SetSettings { .. } => "set_settings",
            Command::ActivityQuery(_) => "activity_query",
            Command::ExportDiagnostics => "export_diagnostics",
            Command::ExportProfile { .. } => "export_profile",
            Command::ImportProfile { .. } => "import_profile",
            Command::StatsReport { .. } => "stats_report",
            Command::StatsOverview => "stats_overview",
            Command::StatsExitIps { .. } => "stats_exit_ips",
            Command::StatsExport { .. } => "stats_export",
            Command::StatsReset => "stats_reset",
            Command::SystemStatus => "system_status",
            Command::SystemConnect { .. } => "system_connect",
            Command::SystemDisconnect { .. } => "system_disconnect",
            Command::SystemRestore => "system_restore",
            Command::SystemSetProtection { .. } => "system_set_protection",
            Command::SystemRefreshLanes { .. } => "system_refresh_lanes",
        }
    }
}

/// Client -> server frame.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Request {
    pub id: u64,
    pub protocol_version: u32,
    #[serde(flatten)]
    pub command: Command,
}

#[derive(Deserialize)]
struct RawRequest {
    id: u64,
    #[serde(default = "default_version")]
    protocol_version: u32,
    method: String,
    #[serde(default)]
    params: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for Request {
    /// Lenient about `params`: absent / `null` / `{}` are interchangeable for commands
    /// without parameters (and for commands whose parameters are all optional).
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let raw = RawRequest::deserialize(d)?;
        let mut attempts: Vec<Option<serde_json::Value>> = vec![raw.params.clone()];
        let empty = match &raw.params {
            None | Some(serde_json::Value::Null) => true,
            Some(serde_json::Value::Object(m)) => m.is_empty(),
            _ => false,
        };
        if empty {
            attempts.push(None);
            attempts.push(Some(serde_json::json!({})));
        }
        let mut last = None;
        for params in attempts {
            let mut o = serde_json::Map::new();
            o.insert("method".into(), raw.method.clone().into());
            if let Some(p) = params {
                o.insert("params".into(), p);
            }
            match serde_json::from_value::<Command>(serde_json::Value::Object(o)) {
                Ok(command) => {
                    return Ok(Request {
                        id: raw.id,
                        protocol_version: raw.protocol_version,
                        command,
                    })
                }
                Err(e) => last = Some(e),
            }
        }
        Err(D::Error::custom(
            last.map(|e| e.to_string()).unwrap_or_default(),
        ))
    }
}

impl Request {
    pub fn new(id: u64, command: Command) -> Self {
        Self {
            id,
            protocol_version: PROTOCOL_VERSION,
            command,
        }
    }
}

/// Error body; `code` is `CirquoraError::code()` or one of the protocol codes:
/// `bad_request`, `unsupported_version`, `frame_too_large`, `overloaded`, `timeout`, `internal`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct WireError {
    pub code: String,
    pub message: String,
}

impl WireError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn bad_request(m: impl Into<String>) -> Self {
        Self::new("bad_request", m)
    }
    pub fn internal(m: impl Into<String>) -> Self {
        Self::new("internal", m)
    }
}

impl From<&CirquoraError> for WireError {
    fn from(e: &CirquoraError) -> Self {
        Self::new(e.code(), e.to_string())
    }
}
impl From<CirquoraError> for WireError {
    fn from(e: CirquoraError) -> Self {
        Self::from(&e)
    }
}

/// Server -> client frame: either a response (`id` set) or an event.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<WireError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Event>,
}

impl ServerFrame {
    pub fn ok(id: u64, result: serde_json::Value) -> Self {
        Self {
            id: Some(id),
            // A JSON `null` result must still be present on the wire.
            result: Some(result),
            ..Default::default()
        }
    }
    pub fn err(id: Option<u64>, error: WireError) -> Self {
        Self {
            id,
            error: Some(error),
            ..Default::default()
        }
    }
    pub fn event(e: Event) -> Self {
        Self {
            event: Some(e),
            ..Default::default()
        }
    }
}

// ------------------------------------------------------------------ events

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EndpointRateDto {
    pub id: ProxyId,
    pub in_bps: u64,
    pub out_bps: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GlobalStatsDto {
    pub endpoints: u32,
    pub serving: u32,
    pub problems: u32,
    pub active_connections: u64,
    pub accepted: u64,
    pub errors: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub in_bps: f64,
    pub out_bps: f64,
}

/// Coalesced status update (<= 4 Hz). `changed` carries full current statuses.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusBatchDto {
    pub seq: u64,
    pub changed: Vec<ProxyStatus>,
    pub removed: Vec<ProxyId>,
    pub rates: Vec<EndpointRateDto>,
    pub global: Option<GlobalStatsDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    StatusBatch {
        batch: StatusBatchDto,
    },
    Engine {
        state: EngineState,
    },
    Activity {
        event: ActivityEvent,
    },
    ConfigChanged,
    /// The GeoIP database lifecycle changed (downloading, ready, error, ...).
    GeoipStatus {
        status: GeoipStatus,
    },
    /// A newer GeoIP database was installed automatically.
    GeoipUpdated {
        /// Build date, `YYYY-MM-DD`.
        version: String,
        build_epoch: i64,
    },
    /// Statistics changed (coalesced, at most one per 5 s); re-query what is on screen.
    StatsUpdated,
    /// Whole-system mode status changed (coalesced, at most 4 per second; the full current status).
    System {
        status: Box<SystemStatus>,
    },
    /// The machine's traffic is being blocked because Tor is not usable (protection on), or Tor is down
    /// with protection off (`network_blocked: false`, a warning). Not coalesced.
    SystemBlocked {
        since_ms: i64,
        reason: String,
        network_blocked: bool,
    },
    /// This subscriber missed `skipped` events; re-fetch state (`list_proxies`/`overview`).
    Lagged {
        skipped: u64,
    },
}

impl Event {
    pub fn topic(&self) -> Option<Topic> {
        match self {
            Event::StatusBatch { .. } => Some(Topic::Status),
            Event::Engine { .. } => Some(Topic::Engine),
            Event::Activity { .. } => Some(Topic::Activity),
            Event::ConfigChanged => Some(Topic::Config),
            Event::GeoipStatus { .. } | Event::GeoipUpdated { .. } => Some(Topic::Geoip),
            Event::StatsUpdated => Some(Topic::Stats),
            Event::System { .. } | Event::SystemBlocked { .. } => Some(Topic::System),
            Event::Lagged { .. } => None,
        }
    }
}

// ------------------------------------------------------------------ results

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pong {
    pub protocol_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionInfo {
    pub protocol_version: u32,
    pub daemon_version: String,
    pub engine_kind: EngineKind,
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatusDto {
    pub kind: EngineKind,
    pub state: EngineState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverviewDto {
    pub engine: EngineStatusDto,
    pub endpoints: u32,
    pub by_state: BTreeMap<String, u32>,
    pub serving: u32,
    pub problems: u32,
    pub active_connections: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub in_bps: f64,
    pub out_bps: f64,
}

/// Effective (group-resolved) settings of an endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveDto {
    pub geo: GeoPolicy,
    pub recovery: RecoverySettings,
    #[serde(default)]
    pub rotation: Option<RotationPolicy>,
    #[serde(default)]
    pub unique_exit: bool,
}

/// Outcome of one endpoint's "new IP" request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateResultDto {
    pub id: ProxyId,
    /// The exit IP differs from before (and, with `unique_exit`, from every other serving endpoint).
    pub ok: bool,
    pub old_ip: Option<std::net::IpAddr>,
    pub new_ip: Option<std::net::IpAddr>,
    /// Circuit rotations used (each one followed by an exit probe).
    pub attempts: u32,
    /// Measured: no other serving endpoint shares `new_ip` (None = unknown).
    pub unique: Option<bool>,
    /// Still converging in the background (`wait` was false or the wait deadline passed).
    pub pending: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProxyView {
    pub config: ProxyConfig,
    pub effective: EffectiveDto,
    pub status: ProxyStatus,
}

impl ProxyView {
    pub fn state(&self) -> HealthState {
        self.status.state
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestPortResult {
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountryDto {
    pub code: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportResult {
    pub format: ProfileFormat,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictDto {
    pub kind: String,
    pub entity: String,
    pub id: String,
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportResult {
    pub applied: bool,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub conflicts: Vec<ConflictDto>,
    /// Imported settings that were deliberately not applied (security-relevant: engine, API, limits, ...).
    #[serde(default)]
    pub ignored_settings: Vec<String>,
    /// Notes about imported entries worth a look (external bindings, auto-start, auth).
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// One page of the exit-IP table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsExitIpsPage {
    pub rows: Vec<ExitIpStat>,
    /// Rows matching `search` in total (for pagination).
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsExportResult {
    pub format: StatsExportFormat,
    pub text: String,
}

/// Result of `system_restore`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemRestoreResult {
    /// Everything that was removed (rules, routes, TUN, resolver overrides).
    pub removed: Vec<String>,
    /// The network was already clean.
    pub already_clean: bool,
    /// Parts that could not be removed (non-empty: run `cirquora-restore` as administrator).
    pub errors: Vec<String>,
}

/// Result of `system_refresh_lanes`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemRefreshResult {
    /// Lanes that received a new identity.
    pub refreshed: u32,
}

/// Stable error codes of the system commands (in addition to `CirquoraError::code()`).
pub mod system_codes {
    /// The privileged network helper is not installed / not reachable.
    pub const HELPER_MISSING: &str = "helper_missing";
    /// The helper cannot install or verify the kill switch on this machine.
    pub const PROTECTION_UNAVAILABLE: &str = "protection_unavailable";
    /// Switching protection off was not confirmed.
    pub const CONFIRMATION_REQUIRED: &str = "confirmation_required";
    /// The command does not fit the current state (connect while connected, ...).
    pub const WRONG_STATE: &str = "wrong_state";
    /// Proxy-pool mode was asked to connect but no proxy exists yet.
    pub const NO_PROXIES: &str = "no_proxies";
    /// Whole-system mode is not compiled into this daemon build.
    pub const UNSUPPORTED: &str = "unsupported";
    /// The helper answered with another error.
    pub const NETD_FAILED: &str = "netd_failed";
    /// Whole-system mode needs the background service: the engine identity exempted by the kill switch must be a
    /// dedicated non-interactive account, never the interactive user. Returned by a daemon/app that is
    /// not that service (the embedded manager of the desktop app, a daemon run by the user).
    pub const REQUIRES_SERVICE: &str = "requires_service";
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::Protocol;

    #[test]
    fn request_roundtrip_flatten() {
        let r = Request::new(
            7,
            Command::CreateProxy {
                config: ProxyConfig::new("a", 9050, Protocol::Socks5),
            },
        );
        let s = serde_json::to_string(&r).unwrap();
        assert!(s.contains("\"method\":\"create_proxy\""));
        let back: Request = serde_json::from_str(&s).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn unit_commands_accept_missing_or_empty_params() {
        for s in [
            r#"{"id":1,"method":"list_proxies"}"#,
            r#"{"id":1,"method":"list_proxies","params":null}"#,
            r#"{"id":1,"method":"list_proxies","params":{}}"#,
        ] {
            let r: Request = serde_json::from_str(s).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert_eq!(r.command, Command::ListProxies);
            assert_eq!(r.protocol_version, PROTOCOL_VERSION);
        }
    }

    #[test]
    fn rotate_commands_roundtrip_and_default_wait() {
        let r: Request =
            serde_json::from_str(r#"{"id":1,"method":"rotate_ip","params":{"ids":["a","b"]}}"#)
                .unwrap();
        match r.command {
            Command::RotateIp { ids, wait } => {
                assert_eq!(ids.len(), 2);
                assert!(wait, "wait defaults to true");
            }
            _ => panic!(),
        }
        for s in [
            r#"{"id":1,"method":"rotate_ip_all"}"#,
            r#"{"id":1,"method":"rotate_ip_all","params":{}}"#,
        ] {
            let r: Request = serde_json::from_str(s).unwrap();
            assert_eq!(r.command, Command::RotateIpAll { wait: true });
            assert_eq!(r.command.method(), "rotate_ip_all");
        }
    }

    #[test]
    fn activity_query_params_default() {
        let r: Request =
            serde_json::from_str(r#"{"id":1,"method":"activity_query","params":{"limit":5}}"#)
                .unwrap();
        match r.command {
            Command::ActivityQuery(p) => assert_eq!(p.limit, Some(5)),
            _ => panic!(),
        }
    }

    #[test]
    fn system_commands_roundtrip_and_default_params() {
        for (s, want) in [
            (
                r#"{"id":1,"method":"system_status"}"#,
                Command::SystemStatus,
            ),
            (
                r#"{"id":1,"method":"system_connect"}"#,
                Command::SystemConnect {
                    mode: None,
                    accept_incomplete_relay_list: false,
                },
            ),
            (
                r#"{"id":1,"method":"system_connect","params":{"mode":"whole_system"}}"#,
                Command::SystemConnect {
                    mode: Some(ConnectMode::WholeSystem),
                    accept_incomplete_relay_list: false,
                },
            ),
            (
                r#"{"id":1,"method":"system_connect","params":{"accept_incomplete_relay_list":true}}"#,
                Command::SystemConnect {
                    mode: None,
                    accept_incomplete_relay_list: true,
                },
            ),
            (
                r#"{"id":1,"method":"system_disconnect"}"#,
                Command::SystemDisconnect {
                    restore_network: false,
                },
            ),
            (
                r#"{"id":1,"method":"system_restore"}"#,
                Command::SystemRestore,
            ),
            (
                r#"{"id":1,"method":"system_set_protection","params":{"enabled":false}}"#,
                Command::SystemSetProtection {
                    enabled: false,
                    confirmed: false,
                },
            ),
            (
                r#"{"id":1,"method":"system_refresh_lanes"}"#,
                Command::SystemRefreshLanes { ids: vec![] },
            ),
        ] {
            let r: Request = serde_json::from_str(s).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert_eq!(r.command, want, "{s}");
            let back = serde_json::to_string(&r).unwrap();
            assert!(back.contains(want.method()));
        }
        assert!(
            serde_json::from_str::<Request>(r#"{"id":1,"method":"system_set_protection"}"#)
                .is_err()
        );
    }

    #[test]
    fn system_events_use_the_system_topic() {
        let st = SystemStatus::disconnected(&cirquora_core::SystemSettings::default());
        let e = Event::System {
            status: Box::new(st),
        };
        assert_eq!(e.topic(), Some(Topic::System));
        let j = serde_json::to_value(&e).unwrap();
        assert_eq!(j["type"], "system");
        let b = Event::SystemBlocked {
            since_ms: 1,
            reason: "x".into(),
            network_blocked: true,
        };
        assert_eq!(b.topic(), Some(Topic::System));
        assert_eq!(serde_json::to_value(&b).unwrap()["type"], "system_blocked");
        let back: Event = serde_json::from_value(j).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn unknown_method_is_error() {
        assert!(serde_json::from_str::<Request>(r#"{"id":1,"method":"rm_rf"}"#).is_err());
    }

    #[test]
    fn null_result_is_serialized() {
        let s = serde_json::to_string(&ServerFrame::ok(1, serde_json::Value::Null)).unwrap();
        assert_eq!(s, r#"{"id":1,"result":null}"#);
    }

    #[test]
    fn stats_commands_default_params_and_roundtrip() {
        let r: Request = serde_json::from_str(r#"{"id":1,"method":"stats_report"}"#).unwrap();
        assert_eq!(
            r.command,
            Command::StatsReport {
                range: StatsRange::Week,
                exit_sort: ExitSort::Traffic,
                limit: None,
                tz_offset_minutes: None
            }
        );
        let r: Request = serde_json::from_str(
            r#"{"id":2,"method":"stats_exit_ips","params":{"sort":"times_used","search":"de"}}"#,
        )
        .unwrap();
        assert_eq!(
            r.command,
            Command::StatsExitIps {
                sort: ExitSort::TimesUsed,
                limit: 100,
                offset: 0,
                search: Some("de".into())
            }
        );
        let r: Request =
            serde_json::from_str(r#"{"id":3,"method":"stats_overview","params":{}}"#).unwrap();
        assert_eq!(r.command, Command::StatsOverview);
        assert_eq!(r.command.method(), "stats_overview");
        assert!(serde_json::from_str::<Request>(
            r#"{"id":4,"method":"stats_export","params":{"format":"xml"}}"#
        )
        .is_err());
        let e = Event::StatsUpdated;
        assert_eq!(e.topic(), Some(Topic::Stats));
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"stats_updated"}"#
        );
    }
}
