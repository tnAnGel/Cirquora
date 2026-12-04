import { create } from 'zustand';
import type { ProxyConfig, ProxyEntry, ProxyStatus } from '@/api/types';

/**
 * Normalised live proxy state. Rows subscribe to their own slice
 * (`useProxyStore(s => s.statuses[id])`) so a 4 Hz status batch only re-renders
 * the rows whose status actually changed.
 */
interface ProxyState {
  loaded: boolean;
  order: string[];
  configs: Record<string, ProxyConfig>;
  statuses: Record<string, ProxyStatus>;
  hydrate: (entries: ProxyEntry[]) => void;
  applyStatusBatch: (batch: ProxyStatus[]) => void;
  reset: () => void;
}

export function statusEqual(a: ProxyStatus, b: ProxyStatus): boolean {
  return (
    a.state === b.state &&
    a.latency_ms === b.latency_ms &&
    a.uptime_secs === b.uptime_secs &&
    a.active_connections === b.active_connections &&
    a.bytes_in === b.bytes_in &&
    a.bytes_out === b.bytes_out &&
    a.last_error === b.last_error &&
    a.last_check === b.last_check &&
    (a.ip_changed_at ?? null) === (b.ip_changed_at ?? null) &&
    (a.exit_unique ?? null) === (b.exit_unique ?? null) &&
    a.exit?.ip === b.exit?.ip &&
    a.exit?.country === b.exit?.country
  );
}

/** Pure reducer so it can be unit-tested without React. */
export function mergeStatuses(
  current: Record<string, ProxyStatus>,
  configs: Record<string, ProxyConfig>,
  batch: ProxyStatus[],
): Record<string, ProxyStatus> {
  let next: Record<string, ProxyStatus> | null = null;
  for (const s of batch) {
    if (!configs[s.id]) continue; // delta for an unknown/removed proxy is ignored
    const prev = (next ?? current)[s.id];
    if (prev && statusEqual(prev, s)) continue;
    next ??= { ...current };
    next[s.id] = s;
  }
  return next ?? current;
}

export const useProxyStore = create<ProxyState>((set) => ({
  loaded: false,
  order: [],
  configs: {},
  statuses: {},
  hydrate: (entries) =>
    set((state) => {
      const configs: Record<string, ProxyConfig> = {};
      const statuses: Record<string, ProxyStatus> = {};
      const order: string[] = [];
      for (const e of entries) {
        const id = e.config.id;
        order.push(id);
        configs[id] = e.config;
        const prev = state.statuses[id];
        statuses[id] = prev && statusEqual(prev, e.status) ? prev : e.status;
      }
      return { loaded: true, order, configs, statuses };
    }),
  applyStatusBatch: (batch) =>
    set((state) => {
      const statuses = mergeStatuses(state.statuses, state.configs, batch);
      return statuses === state.statuses ? state : { statuses };
    }),
  reset: () => set({ loaded: false, order: [], configs: {}, statuses: {} }),
}));
