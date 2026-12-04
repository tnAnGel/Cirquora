import type { EngineState, HealthState } from '@/api/types';

export type StatusBucket = 'running' | 'problem' | 'stopped';
export type Tone = 'ok' | 'warn' | 'danger' | 'info' | 'idle';

export const isServing = (s: HealthState) => s === 'ready' || s === 'healthy' || s === 'degraded';
export const isProblem = (s: HealthState) => s === 'degraded' || s === 'recovering' || s === 'failed';
export const isTransitional = (s: HealthState) =>
  s === 'starting' || s === 'bootstrapping' || s === 'recovering' || s === 'stopping';
/** Can be started / stopped from the UI. */
export const canStart = (s: HealthState) => s === 'stopped' || s === 'failed';
export const canStop = (s: HealthState) => s !== 'stopped' && s !== 'stopping';

export function stateTone(s: HealthState): Tone {
  switch (s) {
    case 'healthy':
    case 'ready':
      return 'ok';
    case 'degraded':
      return 'warn';
    case 'failed':
      return 'danger';
    case 'starting':
    case 'bootstrapping':
    case 'recovering':
    case 'stopping':
      return 'info';
    default:
      return 'idle';
  }
}

export function engineTone(e: EngineState | undefined): Tone {
  if (!e) return 'idle';
  switch (e.state) {
    case 'ready':
      return 'ok';
    case 'failed':
      return 'danger';
    case 'bootstrapping':
    case 'stopping':
      return 'info';
    default:
      return 'idle';
  }
}

/** Sort rank: problems first, then serving, then transitional, then stopped. */
export function statusRank(s: HealthState): number {
  if (s === 'failed') return 0;
  if (s === 'recovering') return 1;
  if (s === 'degraded') return 2;
  if (s === 'healthy' || s === 'ready') return 3;
  if (s === 'starting' || s === 'bootstrapping') return 4;
  if (s === 'stopping') return 5;
  return 6;
}
