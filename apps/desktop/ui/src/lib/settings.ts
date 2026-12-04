import type { AppSettings, Limits } from '@/api/types';
import { defaultSystemSettings } from '@/api/system';

/** Mirror of `AppSettings::default()` in cirquora-core. */
export const DEFAULT_SETTINGS: AppSettings = {
  language: 'en',
  theme: 'system',
  run_mode: 'desktop',
  engine: 'arti',
  default_exit_country: null,
  unique_exit_default: true,
  auto_reconnect: true,
  dns_via_tor: true,
  health_interval_secs: 60,
  notifications: true,
  start_minimized: false,
  limits: {
    max_endpoints: 1000,
    max_connections_total: 8192,
    max_connections_per_endpoint: 512,
    max_parallel_health_checks: 4,
    max_parallel_starts: 16,
    event_queue_capacity: 1024,
    log_retention_rows: 10000,
  },
  api_enabled: false,
  api_port: 17650,
  telemetry: false,
  geoip_auto_update: true,
  geoip_update_via: 'tor',
  geoip_asn: true,
  geoip_city: false,
  system: defaultSystemSettings(),
};

export interface NumRange {
  min: number;
  max: number;
}
/** Sanity ranges for instant feedback; the core stays authoritative. */
export const LIMIT_RANGES: Record<keyof Limits, NumRange> = {
  max_endpoints: { min: 1, max: 10000 },
  max_connections_total: { min: 1, max: 100000 },
  max_connections_per_endpoint: { min: 1, max: 100000 },
  max_parallel_health_checks: { min: 1, max: 256 },
  max_parallel_starts: { min: 1, max: 256 },
  event_queue_capacity: { min: 16, max: 65536 },
  log_retention_rows: { min: 100, max: 1000000 },
};
export const LIMIT_KEYS = Object.keys(LIMIT_RANGES) as Array<keyof Limits>;
export const HEALTH_INTERVAL: NumRange = { min: 5, max: 3600 };
export const API_PORT: NumRange = { min: 1024, max: 65535 };

/** Fields that apply immediately from the UI (appearance) and are therefore not part of the dirty state. */
const LIVE_KEYS: Array<keyof AppSettings> = ['theme', 'language'];

export function isSettingsDirty(draft: AppSettings | null, saved: AppSettings | null | undefined): boolean {
  if (!draft || !saved) return false;
  for (const k of Object.keys(draft) as Array<keyof AppSettings>) {
    if (LIVE_KEYS.includes(k)) continue;
    if (k === 'limits') {
      if (LIMIT_KEYS.some((l) => draft.limits[l] !== saved.limits[l])) return true;
    } else if (draft[k] !== saved[k]) return true;
  }
  return false;
}

export type SettingsErrors = Partial<Record<'health_interval_secs' | 'api_port' | `limits.${keyof Limits}`, NumRange>>;

const bad = (v: number, r: NumRange) => !Number.isInteger(v) || v < r.min || v > r.max;

/** Returns the violated range per field (empty object when the draft is valid). */
export function validateSettings(s: AppSettings): SettingsErrors {
  const e: SettingsErrors = {};
  if (bad(s.health_interval_secs, HEALTH_INTERVAL)) e.health_interval_secs = HEALTH_INTERVAL;
  if (bad(s.api_port, API_PORT)) e.api_port = API_PORT;
  for (const k of LIMIT_KEYS) if (bad(s.limits[k], LIMIT_RANGES[k])) e[`limits.${k}`] = LIMIT_RANGES[k];
  return e;
}

/** Defaults for everything except appearance, which applies live and is not part of the draft. */
export function resetToDefaults(current: AppSettings): AppSettings {
  return { ...DEFAULT_SETTINGS, theme: current.theme, language: current.language, limits: { ...DEFAULT_SETTINGS.limits } };
}

export function parseIntInput(raw: string): number {
  return raw.trim() === '' ? NaN : Number(raw);
}
