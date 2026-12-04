import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { HealthState } from '@/api/types';

export type ScreenId = 'home' | 'system' | 'overview' | 'proxies' | 'groups' | 'locations' | 'stats' | 'activity' | 'settings';
export type StatusFilter = 'all' | 'running' | 'problem' | 'stopped';
export type SortKey = 'status' | 'name' | 'group' | 'country' | 'endpoint' | 'exit_ip' | 'latency' | 'uptime';
export interface SortState {
  key: SortKey;
  dir: 'asc' | 'desc';
}
export type OptionalColumn = 'protocol' | 'connections' | 'traffic' | 'last_check';

export interface Filters {
  search: string;
  status: StatusFilter;
  country: string; // '' = all
  group: string; // '' = all, '__none' = ungrouped
}

export const DEFAULT_FILTERS: Filters = { search: '', status: 'all', country: '', group: '' };

const STATUSES: StatusFilter[] = ['all', 'running', 'problem', 'stopped'];
const SORT_KEYS: SortKey[] = ['status', 'name', 'group', 'country', 'endpoint', 'exit_ip', 'latency', 'uptime'];

/** Persisted filters come from disk: accept only well-formed values, fall back to the defaults otherwise. */
export function sanitizeFilters(raw: unknown): Filters {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Partial<Record<keyof Filters, unknown>>;
  return {
    search: typeof r.search === 'string' ? r.search.slice(0, 200) : '',
    status: STATUSES.includes(r.status as StatusFilter) ? (r.status as StatusFilter) : 'all',
    country: typeof r.country === 'string' && /^[A-Za-z]{0,3}$/.test(r.country) ? r.country : '',
    group: typeof r.group === 'string' ? r.group.slice(0, 80) : '',
  };
}

export function sanitizeSort(raw: unknown, fallback: SortState): SortState {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Partial<SortState>;
  return SORT_KEYS.includes(r.key as SortKey) && (r.dir === 'asc' || r.dir === 'desc') ? { key: r.key as SortKey, dir: r.dir } : fallback;
}

const safeStorage = {
  getItem: (k: string) => {
    try {
      return localStorage.getItem(k);
    } catch {
      return null;
    }
  },
  setItem: (k: string, v: string) => {
    try {
      localStorage.setItem(k, v);
    } catch {
      /* storage unavailable: UI still works, just not persisted */
    }
  },
  removeItem: (k: string) => {
    try {
      localStorage.removeItem(k);
    } catch {
      /* ignore */
    }
  },
};

interface UiState {
  // persisted
  screen: ScreenId;
  sidebarCollapsed: boolean;
  columns: Record<OptionalColumn, boolean>;
  sort: SortState;
  filters: Filters;
  // session only
  selected: Record<string, true>;
  activeId: string | null;
  anchorId: string | null;
  paletteOpen: boolean;
  newProxyOpen: boolean;
  newBatchOpen: boolean;
  /** Export-pool dialog: `selected` / `all` endpoints, or closed. */
  poolExport: 'selected' | 'all' | null;
  /** Groups screen selection: group id, '__ungrouped' or null. */
  groupSelection: string | null;

  setScreen: (s: ScreenId) => void;
  toggleSidebar: () => void;
  setColumn: (c: OptionalColumn, v: boolean) => void;
  setSort: (k: SortKey) => void;
  setFilters: (f: Partial<Filters>) => void;
  clearFilters: () => void;
  setSelection: (ids: string[], activeId?: string | null) => void;
  toggleSelected: (id: string) => void;
  clearSelection: () => void;
  setActive: (id: string | null) => void;
  setAnchor: (id: string | null) => void;
  setPaletteOpen: (v: boolean) => void;
  setNewProxyOpen: (v: boolean) => void;
  setNewBatchOpen: (v: boolean) => void;
  setPoolExport: (v: 'selected' | 'all' | null) => void;
  setGroupSelection: (id: string | null) => void;
}

export const useUiStore = create<UiState>()(
  persist(
    (set) => ({
      screen: 'home',
      sidebarCollapsed: false,
      columns: { protocol: false, connections: false, traffic: false, last_check: false },
      sort: { key: 'name', dir: 'asc' },
      filters: DEFAULT_FILTERS,
      selected: {},
      activeId: null,
      anchorId: null,
      paletteOpen: false,
      newProxyOpen: false,
      newBatchOpen: false,
      poolExport: null,
      groupSelection: null,

      setScreen: (screen) => set({ screen }),
      toggleSidebar: () => set((s) => ({ sidebarCollapsed: !s.sidebarCollapsed })),
      setColumn: (c, v) => set((s) => ({ columns: { ...s.columns, [c]: v } })),
      setSort: (key) =>
        set((s) => ({
          sort: s.sort.key === key ? { key, dir: s.sort.dir === 'asc' ? 'desc' : 'asc' } : { key, dir: 'asc' },
        })),
      setFilters: (f) => set((s) => ({ filters: { ...s.filters, ...f } })),
      clearFilters: () => set({ filters: DEFAULT_FILTERS }),
      setSelection: (ids, activeId) =>
        set((s) => ({
          selected: Object.fromEntries(ids.map((i) => [i, true as const])),
          activeId: activeId === undefined ? s.activeId : activeId,
        })),
      toggleSelected: (id) =>
        set((s) => {
          const selected = { ...s.selected };
          if (selected[id]) delete selected[id];
          else selected[id] = true;
          return { selected };
        }),
      clearSelection: () => set({ selected: {}, activeId: null, anchorId: null }),
      setActive: (activeId) => set({ activeId }),
      setAnchor: (anchorId) => set({ anchorId }),
      setPaletteOpen: (paletteOpen) => set({ paletteOpen }),
      setNewProxyOpen: (newProxyOpen) => set({ newProxyOpen }),
      setNewBatchOpen: (newBatchOpen) => set({ newBatchOpen }),
      setPoolExport: (poolExport) => set({ poolExport }),
      setGroupSelection: (groupSelection) => set({ groupSelection }),
    }),
    {
      name: 'cirquora.ui',
      storage: createJSONStorage(() => safeStorage),
      partialize: (s) => ({
        screen: s.screen,
        sidebarCollapsed: s.sidebarCollapsed,
        columns: s.columns,
        sort: s.sort,
        filters: s.filters,
      }),
      merge: (persisted, current) => {
        const p = (persisted ?? {}) as Partial<UiState>;
        return {
          ...current,
          ...p,
          columns: { ...current.columns, ...(p.columns ?? {}) },
          sort: sanitizeSort(p.sort, current.sort),
          filters: sanitizeFilters(p.filters),
        };
      },
    },
  ),
);

export type { HealthState };
