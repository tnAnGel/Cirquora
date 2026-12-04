//! The UI command contract (`apps/desktop/ui/README.md`) implemented once over a [`Backend`].
//!
//! Every method validates its inputs here (cheap, local, same rules as `cirquora-core`) before
//! the manager / daemon sees them, then reshapes IPC DTOs into what the UI expects.

use crate::backend::Backend;
use crate::error::AppError;
use crate::redact::redact;
use crate::secrets::{validate_secret, validate_secret_ref, SecretStore};
use cirquora_core::validate::{validate_group, validate_proxy};
use cirquora_core::{
    ActivityEvent, AppSettings, EngineState, ExitIpStat, ExitSort, GeoProfile, GroupConfig,
    GroupId, LogLevel, ProfileId, ProxyConfig, ProxyId, ProxyStatus, StatsOverview, StatsRange,
    StatsReport,
};
use cirquora_ipc::{
    ActivityQueryParams, Command, CountryDto, EngineStatusDto, ExportResult, ImportResult,
    OverviewDto, ProfileFormat, ProxyView, RotateResultDto, StatsExitIpsPage, StatsExportFormat,
    StatsExportResult, SuggestPortResult, WireError,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::task::JoinSet;

pub const MAX_IDS: usize = 10_000;
pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ACTIVITY_LIMIT: u32 = 5000;
pub const MAX_STATS_LIMIT: u32 = 1000;
pub const MAX_STATS_SEARCH: usize = 128;
/// Well under the daemon's per-connection in-flight cap (32), which other calls share.
const FAN_OUT: usize = 16;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProxyEntry {
    pub config: ProxyConfig,
    pub status: ProxyStatus,
}

impl From<ProxyView> for ProxyEntry {
    fn from(v: ProxyView) -> Self {
        Self {
            config: v.config,
            status: v.status,
        }
    }
}

/// Rates are bytes per second.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UiOverview {
    pub engine: EngineState,
    pub running: u32,
    pub problem: u32,
    pub total: u32,
    pub active_connections: u64,
    pub rate_in_bps: f64,
    pub rate_out_bps: f64,
}

impl From<OverviewDto> for UiOverview {
    fn from(o: OverviewDto) -> Self {
        Self {
            engine: o.engine.state,
            running: o.serving,
            problem: o.problems,
            total: o.endpoints,
            active_connections: o.active_connections,
            rate_in_bps: o.in_bps,
            rate_out_bps: o.out_bps,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UiCountry {
    pub code: String,
    pub name: String,
    pub available: bool,
}

/// Optional filters of `activity_query` (the UI sends them flattened).
#[derive(Clone, Debug, Default)]
pub struct ActivityFilter {
    pub level: Option<LogLevel>,
    pub component: Option<String>,
    pub search: Option<String>,
    pub limit: Option<u32>,
}

fn dec<T: DeserializeOwned>(v: Value) -> Result<T, AppError> {
    serde_json::from_value(v).map_err(|e| AppError::new("ipc", format!("invalid response: {e}")))
}

fn no_ctl(what: &str, s: &str, max: usize) -> Result<(), AppError> {
    if s.is_empty() || s.chars().count() > max || s.chars().any(|c| c.is_control()) {
        return Err(AppError::invalid(format!(
            "{what} must be 1-{max} printable characters"
        )));
    }
    Ok(())
}

/// Validate and de-duplicate a list of ids.
pub fn proxy_ids(ids: Vec<String>) -> Result<Vec<ProxyId>, AppError> {
    if ids.len() > MAX_IDS {
        return Err(AppError::invalid(format!("at most {MAX_IDS} ids per call")));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        no_ctl("id", &id, 64)?;
        if seen.insert(id.clone()) {
            out.push(ProxyId(id));
        }
    }
    Ok(out)
}

pub fn validate_settings(s: &AppSettings) -> Result<(), AppError> {
    if s.language.is_empty()
        || s.language.len() > 8
        || !s
            .language
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '-')
    {
        return Err(AppError::invalid("invalid language tag"));
    }
    if !(1..=86_400).contains(&s.health_interval_secs) {
        return Err(AppError::invalid("health interval must be 1-86400 seconds"));
    }
    if s.api_port == 0 {
        return Err(AppError::invalid("API port must be 1-65535"));
    }
    // Whole-system block: lanes 8-22, rotation floor, country list.
    crate::sysmode::validate_system_settings(&s.system)?;
    if !cirquora_daemon::engine_compiled_in(s.engine) {
        return Err(AppError::invalid(match s.engine {
            cirquora_core::EngineKind::Mock => {
                "the mock engine is a development tool and is not part of this build; choose Arti or C Tor"
            }
            cirquora_core::EngineKind::CTor => "this build does not include the C Tor backend",
            cirquora_core::EngineKind::Arti => "this build does not include the Arti backend",
        }));
    }
    Ok(())
}

pub struct Api {
    backend: Arc<dyn Backend>,
    secrets: Arc<dyn SecretStore>,
}

impl Api {
    pub fn new(backend: Arc<dyn Backend>, secrets: Arc<dyn SecretStore>) -> Self {
        Self { backend, secrets }
    }

    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }

    async fn call(&self, cmd: Command) -> Result<Value, AppError> {
        Ok(self.backend.call(cmd).await?)
    }

    async fn typed<T: DeserializeOwned>(&self, cmd: Command) -> Result<T, AppError> {
        dec(self.call(cmd).await?)
    }

    pub(crate) async fn typed_pub<T: DeserializeOwned>(&self, cmd: Command) -> Result<T, AppError> {
        self.typed(cmd).await
    }

    async fn unit(&self, cmd: Command) -> Result<(), AppError> {
        self.call(cmd).await.map(|_| ())
    }

    /// Run one command per id with bounded concurrency; report the first failure (and count).
    async fn fan_out(
        &self,
        ids: Vec<ProxyId>,
        make: fn(ProxyId) -> Command,
    ) -> Result<(), AppError> {
        let total = ids.len();
        let mut failures: Vec<WireError> = Vec::new();
        for chunk in ids.chunks(FAN_OUT) {
            let mut set = JoinSet::new();
            for id in chunk {
                let b = self.backend.clone();
                let cmd = make(id.clone());
                set.spawn(async move { b.call(cmd).await });
            }
            while let Some(r) = set.join_next().await {
                match r {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => failures.push(e),
                    Err(e) => failures.push(WireError::internal(e.to_string())),
                }
            }
        }
        match failures.into_iter().next() {
            None => Ok(()),
            Some(first) => Err(AppError::new(
                first.code,
                if total > 1 {
                    format!("{} (first failure of {total} endpoints)", first.message)
                } else {
                    first.message
                },
            )),
        }
    }

    // ---------------------------------------------------------------- engine

    pub async fn engine_status(&self) -> Result<EngineState, AppError> {
        Ok(self
            .typed::<EngineStatusDto>(Command::EngineStatus)
            .await?
            .state)
    }
    pub async fn engine_start(&self) -> Result<(), AppError> {
        self.unit(Command::EngineStart).await
    }
    pub async fn engine_stop(&self) -> Result<(), AppError> {
        self.unit(Command::EngineStop).await
    }
    pub async fn engine_refresh_circuits(&self) -> Result<(), AppError> {
        self.unit(Command::EngineRefreshCircuits).await
    }
    pub async fn overview(&self) -> Result<UiOverview, AppError> {
        Ok(self.typed::<OverviewDto>(Command::Overview).await?.into())
    }

    // ---------------------------------------------------------------- proxies

    pub async fn list_proxies(&self) -> Result<Vec<ProxyEntry>, AppError> {
        let v: Vec<ProxyView> = self.typed(Command::ListProxies).await?;
        Ok(v.into_iter().map(Into::into).collect())
    }
    pub async fn create_proxy(&self, config: ProxyConfig) -> Result<ProxyEntry, AppError> {
        validate_proxy(&config)?;
        Ok(self
            .typed::<ProxyView>(Command::CreateProxy { config })
            .await?
            .into())
    }
    pub async fn update_proxy(&self, config: ProxyConfig) -> Result<ProxyEntry, AppError> {
        validate_proxy(&config)?;
        Ok(self
            .typed::<ProxyView>(Command::UpdateProxy { config })
            .await?
            .into())
    }
    pub async fn delete_proxies(&self, ids: Vec<String>) -> Result<(), AppError> {
        self.fan_out(proxy_ids(ids)?, |id| Command::DeleteProxy { id })
            .await
    }
    pub async fn start_proxies(&self, ids: Vec<String>) -> Result<(), AppError> {
        // `wait: false`: return once requested; progress arrives through status events.
        self.fan_out(proxy_ids(ids)?, |id| Command::StartProxy {
            id,
            wait: false,
        })
        .await
    }
    pub async fn stop_proxies(&self, ids: Vec<String>) -> Result<(), AppError> {
        self.fan_out(proxy_ids(ids)?, |id| Command::StopProxy {
            id,
            force: false,
        })
        .await
    }
    pub async fn restart_proxies(&self, ids: Vec<String>) -> Result<(), AppError> {
        self.fan_out(proxy_ids(ids)?, |id| Command::RestartProxy { id })
            .await
    }
    /// New identity (new exit IP) for the given endpoints only. Waits for the result (bounded by
    /// the daemon); each entry says whether the IP changed and whether it is unique in the pool.
    pub async fn rotate_ip(&self, ids: Vec<String>) -> Result<Vec<RotateResultDto>, AppError> {
        let ids = proxy_ids(ids)?;
        if ids.is_empty() {
            return Ok(vec![]);
        }
        self.typed(Command::RotateIp { ids, wait: true }).await
    }
    pub async fn rotate_ip_all(&self) -> Result<Vec<RotateResultDto>, AppError> {
        self.typed(Command::RotateIpAll { wait: true }).await
    }
    pub async fn suggest_port(&self) -> Result<u16, AppError> {
        Ok(self
            .typed::<SuggestPortResult>(Command::SuggestPort { preferred: None })
            .await?
            .port)
    }
    pub async fn set_proxy_secret(
        &self,
        secret_ref: String,
        secret: String,
    ) -> Result<(), AppError> {
        validate_secret_ref(&secret_ref)?;
        validate_secret(&secret)?;
        let store = self.secrets.clone();
        // Keychain calls can block (and prompt); keep them off the async workers.
        tokio::task::spawn_blocking(move || store.set(&secret_ref, &secret))
            .await
            .map_err(|e| AppError::internal(e.to_string()))?
    }

    // ---------------------------------------------------------------- groups / geo

    pub async fn list_groups(&self) -> Result<Vec<GroupConfig>, AppError> {
        self.typed(Command::ListGroups).await
    }
    pub async fn upsert_group(&self, group: GroupConfig) -> Result<GroupConfig, AppError> {
        validate_group(&group)?;
        no_ctl("group id", group.id.as_str(), 64)?;
        self.typed(Command::UpsertGroup { group }).await
    }
    pub async fn delete_group(&self, id: String) -> Result<(), AppError> {
        no_ctl("id", &id, 64)?;
        self.unit(Command::DeleteGroup { id: GroupId(id) }).await
    }
    pub async fn list_countries(&self) -> Result<Vec<UiCountry>, AppError> {
        let v: Vec<CountryDto> = self.typed(Command::ListCountries).await?;
        Ok(v.into_iter()
            .map(|c| UiCountry {
                name: c.name.unwrap_or_else(|| c.code.clone()),
                code: c.code,
                available: true, // the engine reports only countries it can use
            })
            .collect())
    }
    pub async fn list_geo_profiles(&self) -> Result<Vec<GeoProfile>, AppError> {
        self.typed(Command::ListGeoProfiles).await
    }
    pub async fn upsert_geo_profile(&self, profile: GeoProfile) -> Result<GeoProfile, AppError> {
        cirquora_core::validate::validate_name(&profile.name)?;
        no_ctl("profile id", profile.id.as_str(), 64)?;
        self.typed(Command::UpsertGeoProfile { profile }).await
    }
    pub async fn delete_geo_profile(&self, id: String) -> Result<(), AppError> {
        no_ctl("id", &id, 64)?;
        self.unit(Command::DeleteGeoProfile { id: ProfileId(id) })
            .await
    }

    // ---------------------------------------------------------------- GeoIP database

    pub async fn geoip_status(&self) -> Result<cirquora_core::GeoipStatus, AppError> {
        self.typed(Command::GeoipStatus).await
    }
    pub async fn geoip_check_now(&self) -> Result<cirquora_core::GeoipStatus, AppError> {
        self.typed(Command::GeoipCheckNow).await
    }

    // ---------------------------------------------------------------- settings / activity

    pub async fn get_settings(&self) -> Result<AppSettings, AppError> {
        self.typed(Command::GetSettings).await
    }
    pub async fn set_settings(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        validate_settings(&settings)?;
        self.typed(Command::SetSettings { settings }).await
    }
    /// Newest first (the IPC returns oldest-to-newest).
    pub async fn activity_query(&self, f: ActivityFilter) -> Result<Vec<ActivityEvent>, AppError> {
        if let Some(s) = &f.search {
            if s.chars().count() > 256 {
                return Err(AppError::invalid(
                    "search text is limited to 256 characters",
                ));
            }
        }
        if let Some(c) = &f.component {
            if c.chars().count() > 64 {
                return Err(AppError::invalid(
                    "component filter is limited to 64 characters",
                ));
            }
        }
        let params = ActivityQueryParams {
            min_level: f.level,
            component: f.component.filter(|c| !c.is_empty()),
            text: f.search.filter(|s| !s.is_empty()),
            limit: Some(f.limit.unwrap_or(500).clamp(1, MAX_ACTIVITY_LIMIT)),
            ..Default::default()
        };
        let mut v: Vec<ActivityEvent> = self.typed(Command::ActivityQuery(params)).await?;
        v.reverse();
        Ok(v)
    }

    // ---------------------------------------------------------------- statistics

    /// `limit` 1-1000 (default 20), `tz_offset_minutes` -720..=840.
    pub async fn stats_report(
        &self,
        range: StatsRange,
        exit_sort: Option<ExitSort>,
        limit: Option<u32>,
        tz_offset_minutes: Option<i32>,
    ) -> Result<StatsReport, AppError> {
        if limit.is_some_and(|l| !(1..=MAX_STATS_LIMIT).contains(&l)) {
            return Err(AppError::invalid(format!(
                "limit must be 1-{MAX_STATS_LIMIT}"
            )));
        }
        if tz_offset_minutes.is_some_and(|m| !(-720..=840).contains(&m)) {
            return Err(AppError::invalid("tz_offset_minutes must be -720..840"));
        }
        self.typed(Command::StatsReport {
            range,
            exit_sort: exit_sort.unwrap_or_default(),
            limit,
            tz_offset_minutes,
        })
        .await
    }
    pub async fn stats_overview(&self) -> Result<StatsOverview, AppError> {
        self.typed(Command::StatsOverview).await
    }
    /// Rows only (the UI pages until a short page comes back).
    pub async fn stats_exit_ips(
        &self,
        sort: ExitSort,
        limit: u32,
        offset: u32,
        search: Option<String>,
    ) -> Result<Vec<ExitIpStat>, AppError> {
        if !(1..=MAX_STATS_LIMIT).contains(&limit) {
            return Err(AppError::invalid(format!(
                "limit must be 1-{MAX_STATS_LIMIT}"
            )));
        }
        if offset > 10_000_000 {
            return Err(AppError::invalid("offset is too large"));
        }
        let search = search
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if let Some(s) = &search {
            if s.chars().count() > MAX_STATS_SEARCH || s.chars().any(|c| c.is_control()) {
                return Err(AppError::invalid(format!(
                    "search must be at most {MAX_STATS_SEARCH} printable characters"
                )));
            }
        }
        Ok(self
            .typed::<StatsExitIpsPage>(Command::StatsExitIps {
                sort,
                limit,
                offset,
                search,
            })
            .await?
            .rows)
    }
    pub async fn stats_export(&self, format: StatsExportFormat) -> Result<String, AppError> {
        Ok(self
            .typed::<StatsExportResult>(Command::StatsExport { format })
            .await?
            .text)
    }
    pub async fn stats_reset(&self) -> Result<(), AppError> {
        self.unit(Command::StatsReset).await
    }

    // ---------------------------------------------------------------- diagnostics / profiles

    /// Gracefully stop the background daemon (Remote mode only; the embedded manager is stopped
    /// by quitting the app).
    pub async fn stop_background_service(&self) -> Result<(), AppError> {
        if self.backend.kind() != crate::backend::BackendKind::Remote {
            return Err(AppError::invalid("not connected to a background service"));
        }
        self.unit(Command::Shutdown).await
    }

    /// Redacted diagnostics text; the UI saves it through a Blob download.
    pub async fn export_diagnostics(&self) -> Result<String, AppError> {
        let v = self.call(Command::ExportDiagnostics).await?;
        let text = v
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::new("ipc", "invalid response: missing text"))?;
        Ok(redact(text))
    }
    pub async fn export_profile(&self, format: ProfileFormat) -> Result<String, AppError> {
        Ok(self
            .typed::<ExportResult>(Command::ExportProfile { format })
            .await?
            .text)
    }
    pub async fn import_profile(
        &self,
        text: String,
        format: Option<ProfileFormat>,
    ) -> Result<(), AppError> {
        if text.trim().is_empty() {
            return Err(AppError::invalid("profile is empty"));
        }
        if text.len() > MAX_IMPORT_BYTES {
            return Err(AppError::invalid("profile is larger than 16 MiB"));
        }
        let r: ImportResult = self
            .typed(Command::ImportProfile {
                text,
                format,
                dry_run: false,
                replace: false,
            })
            .await?;
        if r.applied {
            return Ok(());
        }
        let first = r
            .conflicts
            .first()
            .map(|c| format!("{} {}: {}", c.entity, c.name, c.detail))
            .unwrap_or_else(|| "nothing was imported".into());
        Err(AppError::invalid(format!(
            "import not applied ({} conflict(s)); {first}",
            r.conflicts.len()
        )))
    }
}
