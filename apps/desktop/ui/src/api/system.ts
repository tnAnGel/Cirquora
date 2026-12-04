/**
 * Whole-system ("direct connect") mode: TypeScript mirror of `crates/cirquora-core/src/system.rs`
 * (serde JSON: snake_case, internally tagged enums `{state: ...}`), plus the client-side validation mirror.
 * The Rust side stays authoritative.
 */
import type { CountryCode, ExitInfo, HealthState } from './types';

export const LANES_MIN = 8;
export const LANES_MAX = 22;
export const LANES_DEFAULT = 12;
export const LANE_ROTATION_MIN_SECS = 60;
export const MAX_EXIT_COUNTRIES = 64;

export type ConnectMode = 'proxy_pool' | 'whole_system';
export type DispatchPolicy = 'sticky' | 'round_robin';
export type Ipv6Policy = 'block' | 'route';
/** UDP cannot be carried by Tor: the only policy is `block`. */
export type UdpPolicy = 'block';

export interface SystemSettings {
  mode: ConnectMode;
  /** "IP exposure protection" (kill switch). DEFAULT: true. */
  ip_protection: boolean;
  /** `LANES_MIN..=LANES_MAX`. */
  lanes: number;
  dispatch: DispatchPolicy;
  /** null = rotate only when a lane dies or on request; else >= LANE_ROTATION_MIN_SECS. */
  lane_rotation_secs: number | null;
  lan_exempt: boolean;
  ipv6: Ipv6Policy;
  udp: UdpPolicy;
  exit_countries: CountryCode[];
  auto_connect: boolean;
}

/** Mirror of `SystemSettings::default()`: protective, ip_protection ON. */
export function defaultSystemSettings(): SystemSettings {
  return {
    mode: 'proxy_pool',
    ip_protection: true,
    lanes: LANES_DEFAULT,
    dispatch: 'sticky',
    lane_rotation_secs: null,
    lan_exempt: true,
    ipv6: 'block',
    udp: 'block',
    exit_countries: [],
    auto_connect: false,
  };
}

/** Fills missing fields (old settings without a `system` block) with the defaults. */
export function normalizeSystemSettings(s: Partial<SystemSettings> | null | undefined): SystemSettings {
  return { ...defaultSystemSettings(), ...(s ?? {}) };
}

export type SystemSettingsErrorKey = 'lanesRange' | 'rotationFloor' | 'tooManyCountries';
export interface SystemSettingsError {
  field: 'lanes' | 'lane_rotation_secs' | 'exit_countries';
  key: SystemSettingsErrorKey;
  /** English fallback (the Rust message); UI should prefer its own i18n by `key`. */
  message: string;
}

/** Mirror of `SystemSettings::validate`. Empty array = valid. A non-integer `lanes` is rejected like an out-of-range u8. */
export function validateSystemSettings(s: SystemSettings): SystemSettingsError[] {
  const errs: SystemSettingsError[] = [];
  if (!Number.isInteger(s.lanes) || s.lanes < LANES_MIN || s.lanes > LANES_MAX) {
    errs.push({ field: 'lanes', key: 'lanesRange', message: `system settings: lanes must be ${LANES_MIN}-${LANES_MAX}` });
  }
  if (s.lane_rotation_secs !== null && s.lane_rotation_secs !== undefined && !(s.lane_rotation_secs >= LANE_ROTATION_MIN_SECS)) {
    errs.push({ field: 'lane_rotation_secs', key: 'rotationFloor', message: `system settings: lane_rotation_secs must be at least ${LANE_ROTATION_MIN_SECS}` });
  }
  if (s.exit_countries.length > MAX_EXIT_COUNTRIES) {
    errs.push({ field: 'exit_countries', key: 'tooManyCountries', message: 'system settings: too many exit countries' });
  }
  return errs;
}

export type ProtectionState =
  | { state: 'off' }
  | { state: 'armed' }
  | { state: 'blocking'; since_ms: number }
  | { state: 'unavailable'; reason: string };

export type SystemState =
  | { state: 'disconnected' }
  | { state: 'preparing' }
  | { state: 'connecting'; lanes_up: number; lanes_total: number }
  | { state: 'connected' }
  | { state: 'degraded'; lanes_up: number; lanes_total: number }
  | { state: 'blocked' }
  | { state: 'disconnecting' }
  | { state: 'failed'; reason: string };

/** Mirror of `SystemState::is_active`: everything except disconnected/failed. */
export const isSystemActive = (s: SystemState): boolean => s.state !== 'disconnected' && s.state !== 'failed';

export interface LaneStatus {
  id: number;
  state: HealthState;
  exit: ExitInfo | null;
  latency_ms: number | null;
  active_flows: number;
  bytes_in: number;
  bytes_out: number;
  last_error: string | null;
  /** Unix seconds of the last identity change. */
  ip_changed_at: number | null;
  /** Unix seconds of the last successful liveness probe. */
  last_ok: number | null;
  /** Another live lane currently has the same exit IP (measured). */
  duplicate_exit: boolean;
}

export interface SystemStatus {
  mode: ConnectMode;
  state: SystemState;
  protection: ProtectionState;
  ip_protection_enabled: boolean;
  lanes_total: number;
  lanes_alive: number;
  lanes: LaneStatus[];
  exit_countries: CountryCode[];
  median_latency_ms: number | null;
  active_flows: number;
  blocked_udp_packets: number;
  bytes_in: number;
  bytes_out: number;
  last_error: string | null;
}

/** Mirror of `SystemStatus::disconnected`. */
export function disconnectedStatus(settings: SystemSettings): SystemStatus {
  return {
    mode: settings.mode,
    state: { state: 'disconnected' },
    protection: { state: 'off' },
    ip_protection_enabled: settings.ip_protection,
    lanes_total: settings.lanes,
    lanes_alive: 0,
    lanes: [],
    exit_countries: [],
    median_latency_ms: null,
    active_flows: 0,
    blocked_udp_packets: 0,
    bytes_in: 0,
    bytes_out: 0,
    last_error: null,
  };
}

/** Payload of `cirquora://system-blocked`: traffic is being blocked (protection on, no live lane). */
export interface SystemBlockedEvent {
  since_ms: number;
  reason?: string | null;
}

export interface SystemConnectArgs {
  /** Defaults to the saved `SystemSettings.mode`. */
  mode?: ConnectMode;
}
export interface SystemDisconnectArgs {
  /** Also lift the network block (fail-closed rules) when disconnecting. */
  restore_network?: boolean;
}

/** Result of `system_helper_status` (privileged helper `cirquora-netd`). */
export interface HelperStatus {
  platform: 'linux' | 'macos' | 'windows';
  socket: string;
  /** The helper's socket (pipe) exists or it answered. */
  installed: boolean;
  /** The helper answered `hello`. */
  reachable: boolean;
  protocol: number | null;
  backend: string | null;
  /** The installer for this OS is part of this build and verified. */
  installer_ready: boolean;
  /** Error code explaining `installer_ready === false` (e.g. `installer_missing`, `installer_required`). */
  installer_problem: string | null;
  /** The background service of whole-system mode (a dedicated account, never the interactive user) is installed. */
  service_installed?: boolean;
  /** The service answers on its IPC socket. */
  service_reachable?: boolean;
  /** Windows: a per-user installation cannot install the service; a per-machine (all users) install is needed. */
  needs_machine_install?: boolean;
  /** The installer check's own message when `installer_ready` is false. */
  installer_detail?: string | null;
  /** The same install typed by hand (shown only next to a real problem). */
  manual_command?: string | null;
}

export type HelperPhase = 'verifying' | 'authorizing' | 'waiting' | 'done' | 'failed';

/** Payload of `cirquora://helper-install` (install, uninstall and the emergency restore). */
export interface HelperProgressEvent {
  op: 'install' | 'uninstall' | 'restore';
  phase: HelperPhase;
  message: string | null;
  code: string | null;
}

/** Things the tray asks the window to do (`cirquora://tray-action`). */
export type TrayAction = 'confirm_protection_off' | 'install_helper' | 'quit_warning';

export const SYSTEM_EVENTS = {
  status: 'cirquora://system',
  blocked: 'cirquora://system-blocked',
  helper: 'cirquora://helper-install',
  trayAction: 'cirquora://tray-action',
} as const;

/** Error code of "the privileged network helper is not installed / not reachable". */
export const HELPER_MISSING_CODE = 'helper_missing';

/** Typed rejection of system commands when the privileged helper is missing; the Home screen offers installation. */
export class HelperMissingError extends Error {
  readonly code = HELPER_MISSING_CODE;
  constructor(message = 'The network helper is not installed.') {
    super(message);
    this.name = 'HelperMissingError';
  }
}

/**
 * Error code of "whole-system mode needs the background service": the app's own (embedded) manager runs as the
 * interactive user and must not run whole-system mode; the Home screen offers "Install background service".
 */
export const REQUIRES_SERVICE_CODE = 'requires_service';

export const isRequiresService = (e: unknown): boolean =>
  typeof e === 'object' && e !== null && (e as { code?: unknown }).code === REQUIRES_SERVICE_CODE;

export const isHelperMissing = (e: unknown): e is HelperMissingError =>
  e instanceof HelperMissingError ||
  (typeof e === 'object' && e !== null && (e as { code?: unknown }).code === HELPER_MISSING_CODE);
