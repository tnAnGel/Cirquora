import type { ConnectMode, SystemStatus } from './sys';
import type { Tone } from '@/lib/status';
import { latencyTone } from '@/lib/format';
import type { LatencyTone } from '@/lib/format';

export type Phase = 'disconnected' | 'preparing' | 'connecting' | 'connected' | 'degraded' | 'blocked' | 'disconnecting' | 'failed';

export interface HomeModel {
  phase: Phase;
  mode: ConnectMode;
  /** Mode can only be changed while nothing is running. */
  modeLocked: boolean;
  tone: Tone;
  /** Lanes progress while connecting / degraded. */
  up: number;
  total: number;
  reason: string | null;
  /** What the single primary button does. */
  action: 'connect' | 'disconnect' | 'none';
  /** The system is doing something (rules installed / Tor running). */
  active: boolean;
}

/**
 * What the proxy pool is doing, from the live proxy store. In Proxy-pool mode this (not the whole-system
 * controller, which is idle then) is what Connected / Disconnected mean. `desired` = proxies the user wants
 * running (started and not stopped), `serving` of them forward traffic, `failed` of them are `failed`.
 */
export interface PoolSummary {
  total: number;
  desired: number;
  serving: number;
  failed: number;
  reason: string | null;
}

/** Same rules as the daemon's `pool_state` (crates/cirquora-daemon/src/system.rs). */
export function poolPhase(p: PoolSummary): { phase: Phase; up: number; total: number; reason: string | null } {
  const pending = p.desired - p.serving - p.failed;
  const base = { up: p.serving, total: p.desired, reason: null };
  if (p.desired === 0) return { phase: 'disconnected', up: 0, total: p.total, reason: null };
  if (p.serving === p.desired) return { phase: 'connected', ...base };
  if (p.failed > 0 && p.serving > 0) return { phase: 'degraded', ...base };
  if (p.failed > 0 && pending === 0) return { phase: 'failed', ...base, reason: p.reason };
  return { phase: 'connecting', ...base };
}

export function deriveModel(status: SystemStatus | undefined, selected: ConnectMode, pool?: PoolSummary): HomeModel {
  const s = status?.state;
  const sysPhase: Phase = s?.state ?? 'disconnected';
  const sysActive = sysPhase !== 'disconnected' && sysPhase !== 'failed';
  // Running proxies pin the mode to the pool (whole-system is idle then): after a restart of the screen the
  // saved choice may say otherwise, but the pool is what is actually on.
  const mode: ConnectMode = status && sysActive ? status.mode : pool && pool.desired > 0 ? 'proxy_pool' : selected;
  const pp = pool && mode === 'proxy_pool' ? poolPhase(pool) : null;
  const phase: Phase = pp ? pp.phase : sysPhase;
  const active = phase !== 'disconnected' && phase !== 'failed';
  const up = pp ? pp.up : s && 'lanes_up' in s ? s.lanes_up : (status?.lanes_alive ?? 0);
  const total = pp ? pp.total : s && 'lanes_total' in s ? s.lanes_total : (status?.lanes_total ?? 0);
  const tone: Tone =
    phase === 'connected' ? 'ok' : phase === 'degraded' ? 'warn' : phase === 'blocked' || phase === 'failed' ? 'danger' : phase === 'disconnected' ? 'idle' : 'info';
  const action = phase === 'disconnected' || phase === 'failed' ? 'connect' : phase === 'preparing' || phase === 'disconnecting' ? 'none' : 'disconnect';
  return {
    phase,
    mode,
    modeLocked: active,
    tone,
    up,
    total,
    reason: pp ? pp.reason : s?.state === 'failed' ? s.reason : null,
    action,
    active,
  };
}

export const LATENCY_TEXT: Record<LatencyTone, string> = { good: 'text-ok', fair: 'text-warn', poor: 'text-danger', none: 'text-fg-subtle' };
export const latencyClass = (ms: number | null | undefined) => LATENCY_TEXT[latencyTone(ms)];

export function median(values: number[]): number | null {
  if (values.length === 0) return null;
  const v = [...values].sort((a, b) => a - b);
  const m = Math.floor(v.length / 2);
  return v.length % 2 ? v[m]! : Math.round((v[m - 1]! + v[m]!) / 2);
}
