//! Tauri commands: thin, named-argument (snake_case) wrappers over [`Api`].
//! Every command resolves to the value or rejects with `{ code, message }`.

use crate::api::{ActivityFilter, ProxyEntry, UiCountry, UiOverview};
use crate::backend::BackendKind;
use crate::error::AppError;
use crate::helper::HelperStatus;
use crate::runtime::ShellPrefs;
use crate::AppState;
use cirquora_core::{
    ActivityEvent, AppSettings, EngineState, ExitIpStat, ExitSort, GeoProfile, GeoipStatus,
    GroupConfig, LogLevel, ProxyConfig, StatsOverview, StatsRange, StatsReport, SystemSettings,
    SystemStatus,
};
use cirquora_ipc::{ProfileFormat, RotateResultDto, StatsExportFormat};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

type R<T> = Result<T, AppError>;

#[tauri::command(rename_all = "snake_case")]
pub async fn engine_status(s: State<'_, AppState>) -> R<EngineState> {
    s.api.engine_status().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn engine_start(s: State<'_, AppState>) -> R<()> {
    s.api.engine_start().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn engine_stop(s: State<'_, AppState>) -> R<()> {
    s.api.engine_stop().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn engine_refresh_circuits(s: State<'_, AppState>) -> R<()> {
    s.api.engine_refresh_circuits().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn overview(s: State<'_, AppState>) -> R<UiOverview> {
    s.api.overview().await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_proxies(s: State<'_, AppState>) -> R<Vec<ProxyEntry>> {
    s.api.list_proxies().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn create_proxy(s: State<'_, AppState>, config: ProxyConfig) -> R<ProxyEntry> {
    s.api.create_proxy(config).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn update_proxy(s: State<'_, AppState>, config: ProxyConfig) -> R<ProxyEntry> {
    s.api.update_proxy(config).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn delete_proxies(s: State<'_, AppState>, ids: Vec<String>) -> R<()> {
    s.api.delete_proxies(ids).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn start_proxies(s: State<'_, AppState>, ids: Vec<String>) -> R<()> {
    s.api.start_proxies(ids).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn stop_proxies(s: State<'_, AppState>, ids: Vec<String>) -> R<()> {
    s.api.stop_proxies(ids).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn restart_proxies(s: State<'_, AppState>, ids: Vec<String>) -> R<()> {
    s.api.restart_proxies(ids).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn rotate_ip(s: State<'_, AppState>, ids: Vec<String>) -> R<Vec<RotateResultDto>> {
    s.api.rotate_ip(ids).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn rotate_ip_all(s: State<'_, AppState>) -> R<Vec<RotateResultDto>> {
    s.api.rotate_ip_all().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn suggest_port(s: State<'_, AppState>) -> R<u16> {
    s.api.suggest_port().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn set_proxy_secret(s: State<'_, AppState>, secret_ref: String, secret: String) -> R<()> {
    s.api.set_proxy_secret(secret_ref, secret).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_groups(s: State<'_, AppState>) -> R<Vec<GroupConfig>> {
    s.api.list_groups().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn upsert_group(s: State<'_, AppState>, group: GroupConfig) -> R<GroupConfig> {
    s.api.upsert_group(group).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn delete_group(s: State<'_, AppState>, id: String) -> R<()> {
    s.api.delete_group(id).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn list_countries(s: State<'_, AppState>) -> R<Vec<UiCountry>> {
    s.api.list_countries().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn list_geo_profiles(s: State<'_, AppState>) -> R<Vec<GeoProfile>> {
    s.api.list_geo_profiles().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn upsert_geo_profile(s: State<'_, AppState>, profile: GeoProfile) -> R<GeoProfile> {
    s.api.upsert_geo_profile(profile).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn delete_geo_profile(s: State<'_, AppState>, id: String) -> R<()> {
    s.api.delete_geo_profile(id).await
}

/// Local GeoIP database status (docs/design-notes.md).
#[tauri::command(rename_all = "snake_case")]
pub async fn geoip_status(s: State<'_, AppState>) -> R<GeoipStatus> {
    s.api.geoip_status().await
}
/// "Check now": answers immediately; progress arrives as `cirquora://geoip` events.
#[tauri::command(rename_all = "snake_case")]
pub async fn geoip_check_now(s: State<'_, AppState>) -> R<GeoipStatus> {
    s.api.geoip_check_now().await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_settings(s: State<'_, AppState>) -> R<AppSettings> {
    let v = s.api.get_settings().await?;
    s.flags.set_notifications(v.notifications);
    Ok(v)
}
#[tauri::command(rename_all = "snake_case")]
pub async fn set_settings(s: State<'_, AppState>, settings: AppSettings) -> R<AppSettings> {
    let v = s.api.set_settings(settings).await?;
    s.flags.set_notifications(v.notifications);
    Ok(v)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn activity_query(
    s: State<'_, AppState>,
    level: Option<LogLevel>,
    component: Option<String>,
    search: Option<String>,
    limit: Option<u32>,
) -> R<Vec<ActivityEvent>> {
    s.api
        .activity_query(ActivityFilter {
            level,
            component,
            search,
            limit,
        })
        .await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn export_diagnostics(s: State<'_, AppState>) -> R<String> {
    s.api.export_diagnostics().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn export_profile(s: State<'_, AppState>, format: ProfileFormat) -> R<String> {
    s.api.export_profile(format).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn import_profile(
    s: State<'_, AppState>,
    text: String,
    format: Option<ProfileFormat>,
) -> R<()> {
    s.api.import_profile(text, format).await
}

// ------------------------------------------------------------------ whole-system mode
// See docs/system-mode-desktop.md. Errors keep the daemon's codes:
// `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`.

#[tauri::command(rename_all = "snake_case")]
pub async fn system_status(s: State<'_, AppState>) -> R<SystemStatus> {
    s.api.system_status().await
}
/// `mode`: `whole_system` | `proxy_pool` (default: the saved one). `helper_missing` when the helper is absent.
#[tauri::command(rename_all = "snake_case")]
pub async fn system_connect(s: State<'_, AppState>, mode: Option<String>) -> R<SystemStatus> {
    s.api.system_connect(mode).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn system_disconnect(
    s: State<'_, AppState>,
    restore_network: Option<bool>,
) -> R<SystemStatus> {
    s.api.system_disconnect(restore_network).await
}
/// Emergency restore: through the daemon, else through the elevated `cirquora-restore`.
#[tauri::command(rename_all = "snake_case")]
pub async fn system_restore(app: AppHandle) -> R<SystemStatus> {
    crate::tray::do_restore(&app).await
}
/// Switching protection OFF needs `confirmed: true` (the UI sends it after its confirmation dialog).
#[tauri::command(rename_all = "snake_case")]
pub async fn system_set_protection(
    s: State<'_, AppState>,
    enabled: bool,
    confirmed: Option<bool>,
) -> R<SystemStatus> {
    s.api.system_set_protection(enabled, confirmed).await
}
/// New identity for the given lanes (none = all).
#[tauri::command(rename_all = "snake_case")]
pub async fn system_refresh_lanes(
    s: State<'_, AppState>,
    ids: Option<Vec<u32>>,
) -> R<SystemStatus> {
    s.api.system_refresh_lanes(ids).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn system_settings_get(s: State<'_, AppState>) -> R<SystemSettings> {
    s.api.system_settings_get().await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn system_settings_set(
    s: State<'_, AppState>,
    settings: SystemSettings,
) -> R<SystemSettings> {
    s.api.system_settings_set(settings).await
}
/// Installed? reachable? Is the bundled installer usable? No arguments, no side effects.
#[tauri::command(rename_all = "snake_case")]
pub async fn system_helper_status(s: State<'_, AppState>) -> R<HelperStatus> {
    Ok(s.helper.status().await)
}
/// Install (or repair) the privileged helper through the OS authorization prompt. Takes no argument:
/// the installer is the verified script inside the app bundle. Progress: `cirquora://helper-install`.
#[tauri::command(rename_all = "snake_case")]
pub async fn system_install_helper(app: AppHandle) -> R<HelperStatus> {
    let s = app.state::<AppState>();
    s.helper.install(&s.helper_emit(&app)).await
}
/// Uninstall the helper (the script restores the network first and stops if that fails).
#[tauri::command(rename_all = "snake_case")]
pub async fn system_uninstall_helper(app: AppHandle) -> R<HelperStatus> {
    let s = app.state::<AppState>();
    s.helper.uninstall(&s.helper_emit(&app)).await
}

// ------------------------------------------------------------------ statistics (docs/statistics.md)
// Everything is measured and local; no command accepts or returns destinations or clients.

/// Everything the Statistics screen needs for `range` in one call. `tz_offset_minutes` is the
/// viewer's UTC offset (east positive) for the activity heatmap.
#[tauri::command(rename_all = "snake_case")]
pub async fn stats_report(
    s: State<'_, AppState>,
    range: StatsRange,
    exit_sort: Option<ExitSort>,
    limit: Option<u32>,
    tz_offset_minutes: Option<i32>,
) -> R<StatsReport> {
    s.api
        .stats_report(range, exit_sort, limit, tz_offset_minutes)
        .await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn stats_overview(s: State<'_, AppState>) -> R<StatsOverview> {
    s.api.stats_overview().await
}
/// One page of the exit-IP table (the UI pages by `limit`/`offset`).
#[tauri::command(rename_all = "snake_case")]
pub async fn stats_exit_ips(
    s: State<'_, AppState>,
    sort: ExitSort,
    limit: u32,
    offset: u32,
    search: Option<String>,
) -> R<Vec<ExitIpStat>> {
    s.api.stats_exit_ips(sort, limit, offset, search).await
}
/// The export file contents (JSON or CSV text); the UI saves it through a Blob download.
#[tauri::command(rename_all = "snake_case")]
pub async fn stats_export(s: State<'_, AppState>, format: StatsExportFormat) -> R<String> {
    s.api.stats_export(format).await
}
/// Delete all statistics (the UI asks for confirmation first).
#[tauri::command(rename_all = "snake_case")]
pub async fn stats_reset(s: State<'_, AppState>) -> R<()> {
    s.api.stats_reset().await
}

// ------------------------------------------------------------------ shell extras (not in the
// core contract): which backend is serving, and window-close behaviour.

#[derive(Serialize)]
pub struct ShellInfo {
    pub backend: BackendKind,
    pub version: &'static str,
    /// Set when the app had to deviate from the configured run mode (e.g. daemon unavailable).
    pub note: Option<String>,
    /// False when no usable system tray exists (e.g. GNOME without the AppIndicator extension):
    /// "close to tray" is then ignored so the window can never become unreachable.
    pub tray_available: bool,
}

#[tauri::command(rename_all = "snake_case")]
pub fn shell_info(s: State<'_, AppState>) -> ShellInfo {
    ShellInfo {
        backend: s.api.backend().kind(),
        version: env!("CARGO_PKG_VERSION"),
        note: s.note.clone(),
        tray_available: s.tray_ok,
    }
}

/// Open an allow-listed https URL (see `nav.rs`) in the system browser. The webview itself has
/// no opener permission and cannot navigate away from the app.
#[tauri::command(rename_all = "snake_case")]
pub fn open_external(app: AppHandle, url: String) -> R<()> {
    use tauri_plugin_opener::OpenerExt;
    let u = tauri::Url::parse(&url).map_err(|_| AppError::invalid("invalid URL"))?;
    if !crate::nav::external_allowed(&u) {
        return Err(AppError::invalid("this link is not allowed"));
    }
    app.opener()
        .open_url(u.as_str(), None::<&str>)
        .map_err(|e| AppError::new("io", format!("cannot open the browser: {e}")))
}
/// Remote mode: gracefully stop the background daemon (all endpoints stop with it).
#[tauri::command(rename_all = "snake_case")]
pub async fn stop_background_service(s: State<'_, AppState>) -> R<()> {
    s.api.stop_background_service().await
}
#[tauri::command(rename_all = "snake_case")]
pub fn get_shell_prefs(s: State<'_, AppState>) -> ShellPrefs {
    s.prefs.lock().unwrap_or_else(|p| p.into_inner()).clone()
}
#[tauri::command(rename_all = "snake_case")]
pub fn set_shell_prefs(s: State<'_, AppState>, prefs: ShellPrefs) -> R<ShellPrefs> {
    prefs.save(&s.data_dir)?;
    *s.prefs.lock().unwrap_or_else(|p| p.into_inner()) = prefs.clone();
    Ok(prefs)
}

// ------------------------------------------------------------------------------ updater
// The webview holds no updater-plugin permission; these commands are the whole surface.

/// Look for a newer signed release. `null` = up to date. Also emits `cirquora://update`.
#[tauri::command(rename_all = "snake_case")]
pub async fn check_for_update(app: AppHandle) -> R<Option<crate::update::UpdateInfo>> {
    crate::update::check(&app).await
}
/// Install the update the user confirmed (`version` must equal the one `check_for_update`
/// returned). Downloads, verifies, backs up the database, installs and restarts the app.
#[tauri::command(rename_all = "snake_case")]
pub async fn install_update(app: AppHandle, version: String) -> R<()> {
    crate::update::install(&app, version).await
}
#[tauri::command(rename_all = "snake_case")]
pub fn get_update_prefs(s: State<'_, AppState>) -> crate::update::UpdatePrefs {
    s.update_prefs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}
#[tauri::command(rename_all = "snake_case")]
pub fn set_update_prefs(
    s: State<'_, AppState>,
    prefs: crate::update::UpdatePrefs,
) -> R<crate::update::UpdatePrefs> {
    prefs.save(&s.data_dir)?;
    *s.update_prefs.lock().unwrap_or_else(|p| p.into_inner()) = prefs.clone();
    Ok(prefs)
}
