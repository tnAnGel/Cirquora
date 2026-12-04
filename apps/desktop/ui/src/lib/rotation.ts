import type { ProxyStatus, RotationPolicy } from '@/api/types';

export type RotationMode = 'default' | 'interval' | 'sticky';

/** Mirror of `MIN_ROTATION_INTERVAL_SECS` / `MAX_ROTATION_INTERVAL_SECS` in cirquora-core. */
export const MIN_ROTATION_SECS = 30;
export const MAX_ROTATION_SECS = 7 * 24 * 3600;

export function modeOf(r: RotationPolicy | null | undefined): RotationMode {
  if (!r) return 'default';
  if (r.sticky) return 'sticky';
  return r.interval_secs ? 'interval' : 'default';
}

/** Draft -> wire value. `default` means "no own policy" (inherit the group default, else on demand). */
export function rotationFrom(mode: RotationMode, secs: number): RotationPolicy | null {
  if (mode === 'sticky') return { interval_secs: null, sticky: true };
  if (mode === 'interval') return { interval_secs: secs, sticky: false };
  return null;
}

/** True when the interval field is not a whole number in the allowed range (only relevant in interval mode). */
export function intervalInvalid(mode: RotationMode, secs: number): boolean {
  if (mode !== 'interval') return false;
  return !Number.isInteger(secs) || secs < MIN_ROTATION_SECS || secs > MAX_ROTATION_SECS;
}

export const policyEq = (a: RotationPolicy | null | undefined, b: RotationPolicy | null | undefined) =>
  (a?.interval_secs ?? null) === (b?.interval_secs ?? null) && !!a?.sticky === !!b?.sticky;

/** Number of serving endpoints that measurably share their exit IP with another endpoint. */
export function duplicateCount(statuses: Iterable<ProxyStatus>): number {
  let n = 0;
  for (const s of statuses) if (s.exit_unique === false) n++;
  return n;
}

export type RotationSummary = { ok: number; failed: number; pending: number; duplicate: number; firstError: string | null };

/** Fold per-endpoint results into counts for one honest toast. */
export function summarizeRotation(results: Array<{ ok: boolean; pending: boolean; unique: boolean | null; error: string | null }>): RotationSummary {
  const s: RotationSummary = { ok: 0, failed: 0, pending: 0, duplicate: 0, firstError: null };
  for (const r of results) {
    if (r.pending) s.pending++;
    else if (r.ok) {
      s.ok++;
      if (r.unique === false) s.duplicate++;
    } else {
      s.failed++;
      s.firstError ??= r.error;
    }
  }
  return s;
}
