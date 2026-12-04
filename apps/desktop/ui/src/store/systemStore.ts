import { create } from 'zustand';
import type { LaneStatus, SystemBlockedEvent, SystemStatus, TrayAction } from '@/api/system';

/**
 * Live whole-system status (`cirquora://system`, <= 4 Hz). Snapshots replace the state structurally:
 * unchanged lanes keep their object identity, an identical snapshot is a no-op (same references), so
 * components using selectors do not re-render on every tick.
 */
interface SystemState {
  status: SystemStatus | null;
  /** Last `cirquora://system-blocked` event (null until one arrives or after the network is restored). */
  blocked: SystemBlockedEvent | null;
  /** A request from the tray that needs the Home screen (confirmation / install dialog). */
  trayRequest: Exclude<TrayAction, 'quit_warning'> | null;
  setTrayRequest: (r: Exclude<TrayAction, 'quit_warning'> | null) => void;
  apply: (s: SystemStatus) => void;
  setBlocked: (b: SystemBlockedEvent | null) => void;
  reset: () => void;
}

export function laneEqual(a: LaneStatus, b: LaneStatus): boolean {
  return (
    a.id === b.id &&
    a.state === b.state &&
    a.exit?.ip === b.exit?.ip &&
    a.exit?.country === b.exit?.country &&
    (a.exit?.city ?? null) === (b.exit?.city ?? null) &&
    (a.exit?.asn ?? null) === (b.exit?.asn ?? null) &&
    a.latency_ms === b.latency_ms &&
    a.active_flows === b.active_flows &&
    a.bytes_in === b.bytes_in &&
    a.bytes_out === b.bytes_out &&
    a.last_error === b.last_error &&
    a.ip_changed_at === b.ip_changed_at &&
    a.last_ok === b.last_ok &&
    a.duplicate_exit === b.duplicate_exit
  );
}

/** Returns `prev` itself when `next` is structurally identical (lanes keep identity where unchanged). */
export function mergeSystemStatus(prev: SystemStatus | null, next: SystemStatus): SystemStatus {
  if (!prev) return next;
  let lanesSame = prev.lanes.length === next.lanes.length;
  const lanes = next.lanes.map((l, i) => {
    const old = prev.lanes[i];
    if (old && laneEqual(old, l)) return old;
    lanesSame = false;
    return l;
  });
  const { lanes: _pl, ...pRest } = prev;
  const { lanes: _nl, ...nRest } = next;
  void _pl;
  void _nl;
  if (lanesSame && JSON.stringify(pRest) === JSON.stringify(nRest)) return prev;
  return { ...next, lanes };
}

export const useSystemStore = create<SystemState>((set) => ({
  status: null,
  blocked: null,
  trayRequest: null,
  setTrayRequest: (trayRequest) => set({ trayRequest }),
  apply: (s) =>
    set((st) => {
      const merged = mergeSystemStatus(st.status, s);
      // Leaving the blocked state clears the banner source.
      const clear = s.protection.state !== 'blocking' && st.blocked !== null;
      if (merged === st.status && !clear) return st;
      return { status: merged, ...(clear ? { blocked: null } : {}) };
    }),
  setBlocked: (blocked) => set({ blocked }),
  reset: () => set({ status: null, blocked: null, trayRequest: null }),
}));
