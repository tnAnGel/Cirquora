import { call, toAppError } from './transport';
import { HELPER_MISSING_CODE, HelperMissingError } from './system';
import type { ConnectMode, HelperStatus, SystemSettings, SystemStatus } from './system';
import type {
  ActivityEvent,
  ActivityQuery,
  AppSettings,
  Country,
  EngineState,
  GeoProfile,
  GeoipStatus,
  GroupConfig,
  Overview,
  ProfileFormat,
  ProxyConfig,
  ProxyEntry,
  RotateResult,
  ShellInfo,
  ShellPrefs,
} from './types';

/** Runs a system command; `helper_missing` becomes a typed `HelperMissingError`. */
async function sys<T>(run: () => Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (e) {
    const err = toAppError(e);
    if (err.code === HELPER_MISSING_CODE) throw new HelperMissingError(err.message);
    throw e;
  }
}

/** Typed wrappers over the IPC contract (see README). One function per command. */
export const api = {
  engineStatus: () => call<EngineState>('engine_status'),
  engineStart: () => call<void>('engine_start'),
  engineStop: () => call<void>('engine_stop'),
  engineRefreshCircuits: () => call<void>('engine_refresh_circuits'),
  overview: () => call<Overview>('overview'),

  listProxies: () => call<ProxyEntry[]>('list_proxies'),
  createProxy: (config: ProxyConfig) => call<ProxyEntry>('create_proxy', { config }),
  updateProxy: (config: ProxyConfig) => call<ProxyEntry>('update_proxy', { config }),
  deleteProxies: (ids: string[]) => call<void>('delete_proxies', { ids }),
  startProxies: (ids: string[]) => call<void>('start_proxies', { ids }),
  stopProxies: (ids: string[]) => call<void>('stop_proxies', { ids }),
  restartProxies: (ids: string[]) => call<void>('restart_proxies', { ids }),
  /** New identity (new exit IP) for these endpoints only; others keep theirs. */
  rotateIp: (ids: string[]) => call<RotateResult[]>('rotate_ip', { ids }),
  rotateIpAll: () => call<RotateResult[]>('rotate_ip_all'),
  /** Stores the listener password in the OS keychain under `secretRef` (never echoed back). */
  setProxySecret: (secretRef: string, secret: string) => call<void>('set_proxy_secret', { secret_ref: secretRef, secret }),
  suggestPort: () => call<number>('suggest_port'),

  listGroups: () => call<GroupConfig[]>('list_groups'),
  upsertGroup: (group: GroupConfig) => call<GroupConfig>('upsert_group', { group }),
  deleteGroup: (id: string) => call<void>('delete_group', { id }),
  listCountries: () => call<Country[]>('list_countries'),
  listGeoProfiles: () => call<GeoProfile[]>('list_geo_profiles'),
  upsertGeoProfile: (profile: GeoProfile) => call<GeoProfile>('upsert_geo_profile', { profile }),
  deleteGeoProfile: (id: string) => call<void>('delete_geo_profile', { id }),

  geoipStatus: () => call<GeoipStatus>('geoip_status'),
  /** Asks the updater to check now; answers at once, progress arrives as `geoip` events. */
  geoipCheckNow: () => call<GeoipStatus>('geoip_check_now'),

  getSettings: () => call<AppSettings>('get_settings'),
  setSettings: (settings: AppSettings) => call<AppSettings>('set_settings', { settings }),

  activityQuery: (q: ActivityQuery) => call<ActivityEvent[]>('activity_query', { ...q }),
  exportDiagnostics: () => call<string>('export_diagnostics'),
  exportProfile: (format: ProfileFormat) => call<string>('export_profile', { format }),
  shellInfo: () => call<ShellInfo>('shell_info'),
  /** Opens an allow-listed https link in the system browser (the webview itself never navigates away). */
  openExternal: (url: string) => call<void>('open_external', { url }),
  getShellPrefs: () => call<ShellPrefs>('get_shell_prefs'),
  setShellPrefs: (prefs: ShellPrefs) => call<ShellPrefs>('set_shell_prefs', { prefs }),
  /** Remote (background service) mode only: gracefully stops the daemon. */
  stopBackgroundService: () => call<void>('stop_background_service'),
  importProfile: (text: string, format?: ProfileFormat) => call<void>('import_profile', format ? { text, format } : { text }),

  // Whole-system mode . `helper_missing` rejects with `HelperMissingError`.
  systemStatus: () => call<SystemStatus>('system_status'),
  systemConnect: (mode?: ConnectMode) => sys(() => call<SystemStatus>('system_connect', { mode })),
  systemDisconnect: (restoreNetwork?: boolean) => sys(() => call<SystemStatus>('system_disconnect', { restore_network: restoreNetwork })),
  systemRestore: () => sys(() => call<SystemStatus>('system_restore')),
  // Every UI entry point asks before switching protection OFF (ProtectionPanel, tray confirmation), so that answer is `confirmed`.
  systemSetProtection: (enabled: boolean) => sys(() => call<SystemStatus>('system_set_protection', { enabled, confirmed: !enabled })),
  systemRefreshLanes: (ids?: number[]) => sys(() => call<SystemStatus>('system_refresh_lanes', { ids })),
  /** Installed / reachable / is the bundled installer usable. No side effects. */
  systemHelperStatus: () => call<HelperStatus>('system_helper_status'),
  /** Runs the OS authorization prompt and the bundled, hash-verified installer. Progress: `cirquora://helper-install`. */
  systemInstallHelper: () => call<HelperStatus>('system_install_helper'),
  systemUninstallHelper: () => call<HelperStatus>('system_uninstall_helper'),
  systemSettingsGet: () => call<SystemSettings>('system_settings_get'),
  systemSettingsSet: (settings: SystemSettings) => call<SystemSettings>('system_settings_set', { settings }),
};
