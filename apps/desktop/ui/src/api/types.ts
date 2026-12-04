/**
 * TypeScript mirror of the Rust DTOs in `crates/cirquora-core` (serde JSON:
 * snake_case, internally-tagged enums as in the Rust definitions).
 * Keep in sync by hand; every field is optional-aware exactly as serde emits it.
 */

import type { SystemSettings } from './system';

export type Protocol = 'socks5' | 'http_connect';

export type HealthState =
  | 'stopped'
  | 'starting'
  | 'bootstrapping'
  | 'ready'
  | 'healthy'
  | 'degraded'
  | 'recovering'
  | 'failed'
  | 'stopping';

export type EngineState =
  | { state: 'stopped' }
  | { state: 'bootstrapping'; percent: number; note: string }
  | { state: 'ready' }
  | { state: 'failed'; reason: string }
  | { state: 'stopping' };

export type EngineKind = 'mock' | 'arti' | 'c_tor';
export type Theme = 'system' | 'light' | 'dark';
export type RunMode = 'desktop' | 'background';
export type LogLevel = 'debug' | 'info' | 'warn' | 'error';

/** ISO 3166-1 alpha-2, upper-case. */
export type CountryCode = string;

export interface GeoPolicy {
  allow: CountryCode[];
  exclude: CountryCode[];
  strict: boolean;
}

export interface RecoverySettings {
  enabled: boolean;
  max_attempts: number;
  base_backoff_ms: number;
  max_backoff_ms: number;
  /** Restart the endpoint after it fails, for as long as the user wants it running (never after a user stop). Default on. */
  auto_recover: boolean;
}

/** Automatic / sticky rotation of an endpoint's exit IP. */
export interface RotationPolicy {
  /** New IP every N seconds (min 30); null = only on demand. */
  interval_secs: number | null;
  /** Keep the current exit IP; never rotated by the app on its own. */
  sticky: boolean;
}

export interface Overridable {
  geo?: GeoPolicy | null;
  recovery?: RecoverySettings | null;
  /** Inherited by endpoints without their own rotation policy. */
  rotation?: RotationPolicy | null;
  /** Suggested `unique_exit` for new endpoints of the group (pre-fills the form). */
  unique_exit?: boolean | null;
}

/** Saved named geo policy. */
export interface GeoProfile {
  id: string;
  name: string;
  policy: GeoPolicy;
}

export interface GroupConfig {
  id: string;
  name: string;
  defaults: Overridable;
}

export interface ListenAuth {
  username: string;
  secret_ref: string;
}

export interface ProxyConfig {
  id: string;
  name: string;
  group: string | null;
  listen_ip: string;
  listen_port: number;
  protocol: Protocol;
  overrides: Overridable;
  allow_external: boolean;
  auth: ListenAuth | null;
  auto_start: boolean;
  /** Best-effort unique exit IP inside the pool (enforced by Cirquora, not guaranteed by Tor). */
  unique_exit: boolean;
  /** null = inherit the group default, else on demand. */
  rotation?: RotationPolicy | null;
}

export interface ExitInfo {
  ip: string | null;
  country: CountryCode | null;
  /** From the local GeoIP City database, when installed. */
  city?: string | null;
  /** From the local GeoIP ASN database, when installed. */
  asn?: number | null;
  asn_org?: string | null;
}

export interface ProxyStatus {
  id: string;
  state: HealthState;
  exit: ExitInfo | null;
  latency_ms: number | null;
  uptime_secs: number;
  active_connections: number;
  bytes_in: number;
  bytes_out: number;
  last_error: string | null;
  /** Unix seconds of last active probe. */
  last_check: number | null;
  /** Unix seconds when the observed exit IP last changed. */
  ip_changed_at?: number | null;
  /** true: no other serving endpoint shares this exit IP; false: measured duplicate; null: unknown. */
  exit_unique?: boolean | null;
  /** Unix seconds of the next automatic restart attempt of a failed endpoint (auto-recover on); null otherwise. */
  next_retry_at?: number | null;
}

/** Outcome of one endpoint's "New IP" request. */
export interface RotateResult {
  id: string;
  ok: boolean;
  old_ip: string | null;
  new_ip: string | null;
  attempts: number;
  unique: boolean | null;
  pending: boolean;
  error: string | null;
}

export interface ProxyEntry {
  config: ProxyConfig;
  status: ProxyStatus;
}

export interface Limits {
  max_endpoints: number;
  max_connections_total: number;
  max_connections_per_endpoint: number;
  max_parallel_health_checks: number;
  max_parallel_starts: number;
  event_queue_capacity: number;
  log_retention_rows: number;
}

export interface AppSettings {
  language: string;
  theme: Theme;
  run_mode: RunMode;
  engine: EngineKind;
  default_exit_country: CountryCode | null;
  /** Default of `ProxyConfig.unique_exit` for new endpoints. */
  unique_exit_default: boolean;
  auto_reconnect: boolean;
  dns_via_tor: boolean;
  health_interval_secs: number;
  notifications: boolean;
  start_minimized: boolean;
  limits: Limits;
  api_enabled: boolean;
  api_port: number;
  telemetry: boolean;
  /** Keep the local GeoIP database up to date automatically. */
  geoip_auto_update: boolean;
  /** `tor` (default) or `direct` (reveals this computer's IP address to GitHub). */
  geoip_update_via: GeoipVia;
  /** Also keep the ASN database (about 9 MB). */
  geoip_asn: boolean;
  /** Also keep the City database (about 50 MB). */
  geoip_city: boolean;
  /** Whole-system mode settings (`AppSettings.system`); absent in old files -> defaults. */
  system: SystemSettings;
}

export type GeoipVia = 'tor' | 'direct';
export type GeoipState = 'missing' | 'downloading' | 'ready' | 'updating' | 'error';

export interface GeoipEdition {
  edition: string;
  build_epoch: number;
  size: number;
}

/** Measured status of the local GeoIP database (MaxMind GeoLite2, downloaded and updated automatically). */
export interface GeoipStatus {
  state: GeoipState;
  /** Build date `YYYY-MM-DD`. */
  version: string | null;
  build_epoch: number | null;
  source: GeoipVia | null;
  /** Unix seconds. */
  last_checked: number | null;
  last_updated: number | null;
  error: string | null;
  waiting_for_tor: boolean;
  editions: GeoipEdition[];
}

/** Payload of the `geoip-updated` event. */
export interface GeoipUpdated {
  version: string;
  build_epoch: number;
}

export interface ActivityEvent {
  ts_ms: number;
  level: LogLevel;
  component: string;
  proxy: string | null;
  message: string;
}

export interface ActivityQuery {
  level?: LogLevel;
  component?: string;
  search?: string;
  limit: number;
}

export interface Overview {
  engine: EngineState;
  running: number;
  problem: number;
  total: number;
  active_connections: number;
  rate_in_bps: number;
  rate_out_bps: number;
}

export interface Country {
  code: CountryCode;
  name: string;
  available: boolean;
  /** Number of exit IPs in this country, when the backend reports it (used for the capacity estimate). */
  exit_ips?: number | null;
}

export type ProfileFormat = 'json' | 'toml';

/** Shell-only preferences (not part of AppSettings): stored by the desktop shell itself. */
export interface ShellPrefs {
  close_to_tray: boolean;
}

export interface ShellInfo {
  backend: 'embedded' | 'remote';
  version: string;
  /** Set when the shell deviated from the configured run mode (e.g. daemon unavailable). */
  note: string | null;
  /** False when no usable system tray exists (e.g. GNOME without AppIndicator): close-to-tray is ignored. */
  tray_available: boolean;
}

/** Rejection value of every command. */
export interface AppError {
  code: string;
  message: string;
}

/** Event names emitted by the shell. */
export const EVENTS = {
  statusBatch: 'cirquora://status-batch',
  engine: 'cirquora://engine',
  activity: 'cirquora://activity',
  geoip: 'cirquora://geoip',
  geoipUpdated: 'cirquora://geoip-updated',
} as const;
