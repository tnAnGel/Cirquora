/**
 * Statistics: TypeScript mirror of `crates/cirquora-core/src/stats.rs` (serde JSON, snake_case), the client for the
 * `stats_*` IPC commands, and the TanStack Query hooks. The Rust side stays authoritative.
 *
 * Everything here is MEASURED local data. In a production browser build (no Tauri) every call fails with
 * `no_backend`; the DEV-only demo generator lives in `./dev/statsBackend` and is reached through a guarded dynamic
 * import, so it is tree-shaken from production bundles.
 */
import { useEffect, useRef } from 'react';
import { keepPreviousData, useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { InfiniteData } from '@tanstack/react-query';
import { call, isTauri, subscribe, toAppError } from './transport';
import { api } from './client';
import { qk, useSettings } from './hooks';
import type { AppError, AppSettings, CountryCode } from './types';

// ---------------------------------------------------------------- contract types (1:1 with stats.rs)

export const STATS_RETENTION_MIN_DAYS = 7;
export const STATS_RETENTION_MAX_DAYS = 3650;
export const STATS_RETENTION_DEFAULT_DAYS = 365;

export const STATS_EVENT = 'cirquora://stats-updated';

export interface StatsSettings {
  /** Collect statistics locally (default on; nothing ever leaves the machine). */
  enabled: boolean;
  retention_days: number;
}

export type StatsRange = 'day' | 'week' | 'month' | 'year' | 'all';
export const STATS_RANGES: readonly StatsRange[] = ['day', 'week', 'month', 'year', 'all'];

export interface StatsTotals {
  bytes_in: number;
  bytes_out: number;
  connections: number;
  sessions: number;
  /** Seconds the Tor client was ready. */
  engine_uptime_secs: number;
  identity_changes: number;
  probes_ok: number;
  probes_failed: number;
  /** Distinct exit IPs observed (by probes). */
  exit_ips_seen: number;
  countries_seen: number;
  asns_seen: number;
  /** Unique-exit rotations that ended with a duplicate left unresolved. */
  duplicate_unresolved: number;
}

/** Facts about the Tor network from the engine's current consensus (not about our usage). */
export interface NetworkInfo {
  relays_known: number | null;
  exit_relays_known: number | null;
  exit_countries_known: number | null;
  /** Unix seconds. */
  taken_at: number | null;
}

export interface StatsOverview {
  collecting: boolean;
  /** Unix seconds when collection started (first record), if any. */
  since: number | null;
  totals: StatsTotals;
  network: NetworkInfo;
  /** Currently live exit IPs (endpoints + lanes), measured now. */
  live_exit_ips: number;
}

export interface ExitIpStat {
  ip: string;
  country: CountryCode | null;
  asn: number | null;
  asn_org: string | null;
  city: string | null;
  first_seen: number;
  last_seen: number;
  times_used: number;
  seconds_used: number;
  bytes_in: number;
  bytes_out: number;
  connections: number;
}

export type ExitSort = 'traffic' | 'times_used' | 'seconds_used' | 'last_seen';
export const EXIT_SORTS: readonly ExitSort[] = ['traffic', 'times_used', 'seconds_used', 'last_seen'];

export interface CountryStat {
  country: CountryCode;
  exit_ips: number;
  times_used: number;
  bytes_in: number;
  bytes_out: number;
}

export interface AsnStat {
  asn: number;
  org: string | null;
  exit_ips: number;
  times_used: number;
  bytes_in: number;
  bytes_out: number;
}

export interface TimePoint {
  /** Bucket start, unix seconds. */
  ts: number;
  bytes_in: number;
  bytes_out: number;
  connections: number;
  identity_changes: number;
  distinct_exits: number;
}

export interface TimeSeries {
  range: StatsRange;
  bucket_secs: number;
  points: TimePoint[];
}

export interface Histogram {
  /** Upper bounds (inclusive) of each bin; the last bin is open-ended. */
  bounds: number[];
  counts: number[];
}

export interface Heatmap {
  /** 7 x 24, weekday 0 = Monday. */
  bytes: number[][];
}

export interface EndpointStat {
  id: string;
  name: string;
  bytes_in: number;
  bytes_out: number;
  connections: number;
  identity_changes: number;
}

export interface StatsReport {
  range: StatsRange;
  overview: StatsOverview;
  series: TimeSeries;
  top_exits: ExitIpStat[];
  countries: CountryStat[];
  asns: AsnStat[];
  latency: Histogram;
  heatmap: Heatmap;
  top_endpoints: EndpointStat[];
  /** Share of rotations that ended on a UNIQUE exit (0..1), if measurable. */
  uniqueness_success_rate: number | null;
}

export type StatsExportFormat = 'json' | 'csv';

export interface StatsReportArgs {
  range: StatsRange;
  exit_sort: ExitSort;
  limit: number;
}
export interface StatsExitIpsArgs {
  sort: ExitSort;
  limit: number;
  offset: number;
  search: string;
}

// ---------------------------------------------------------------- settings

export function defaultStatsSettings(): StatsSettings {
  return { enabled: true, retention_days: STATS_RETENTION_DEFAULT_DAYS };
}

/** Fills missing fields (old settings without a `stats` block) with the defaults. */
export function normalizeStatsSettings(s: Partial<StatsSettings> | null | undefined): StatsSettings {
  return { ...defaultStatsSettings(), ...(s ?? {}) };
}

export type StatsSettingsErrorKey = 'retentionRange';
export interface StatsSettingsError {
  field: 'retention_days';
  key: StatsSettingsErrorKey;
  /** English fallback (the Rust message); the UI prefers its own i18n by `key`. */
  message: string;
}

/** Mirror of `StatsSettings::validate`: retention must be an integer within 7-3650. Empty array = valid. */
export function validateStatsSettings(s: StatsSettings): StatsSettingsError[] {
  const d = s.retention_days;
  if (!Number.isInteger(d) || d < STATS_RETENTION_MIN_DAYS || d > STATS_RETENTION_MAX_DAYS) {
    return [{ field: 'retention_days', key: 'retentionRange', message: `stats retention_days must be ${STATS_RETENTION_MIN_DAYS}-${STATS_RETENTION_MAX_DAYS}` }];
  }
  return [];
}

// The core's `AppSettings.stats` (optional here so old fixtures and files without the block still type-check).
declare module './types' {
  interface AppSettings {
    stats?: StatsSettings;
  }
}

// ---------------------------------------------------------------- transport

/**
 * Commands go to the Tauri shell; in a DEV browser (no Tauri) to the labelled demo generator; in a production browser
 * build they fail with `no_backend`. Nothing is ever fabricated outside DEV.
 */
export async function statsCall<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauri()) return call<T>(cmd, args);
  if (import.meta.env.DEV) {
    try {
      const dev = await import('./dev/statsBackend');
      return (await dev.devStatsInvoke(cmd, args)) as T;
    } catch (e) {
      throw toAppError(e);
    }
  }
  throw { code: 'no_backend', message: 'No Cirquora backend is available in this environment.' } satisfies AppError;
}

async function statsSubscribe(handler: () => void): Promise<() => void> {
  if (isTauri()) return subscribe<unknown>(STATS_EVENT, handler);
  if (import.meta.env.DEV) {
    const dev = await import('./dev/statsBackend');
    return dev.devStatsListen(handler);
  }
  return () => {};
}

/** Typed wrappers over the `stats_*` IPC commands. */
export const statsApi = {
  report: (a: StatsReportArgs) =>
    statsCall<StatsReport>('stats_report', { ...a, tz_offset_minutes: -new Date().getTimezoneOffset() }),
  overview: () => statsCall<StatsOverview>('stats_overview'),
  exitIps: (a: StatsExitIpsArgs) => statsCall<ExitIpStat[]>('stats_exit_ips', { ...a }),
  /** Returns the export file contents (text). */
  export: (format: StatsExportFormat) => statsCall<string>('stats_export', { format }),
  reset: () => statsCall<void>('stats_reset'),
  /** DEV demo backend only: lets the generator follow the saved settings (the real core reads `AppSettings.stats`). */
  applySettings: async (s: StatsSettings) => {
    if (!isTauri() && import.meta.env.DEV) await statsCall<void>('stats_apply_settings', { ...s });
  },
};

// ---------------------------------------------------------------- hooks

export const STATS_REFETCH_MS = 5000;
export const EXIT_PAGE_SIZE = 100;
export const REPORT_TOP_LIMIT = 20;

export const statsKeys = {
  all: ['stats'] as const,
  report: (range: StatsRange, sort: ExitSort) => ['stats', 'report', range, sort] as const,
  exitIps: (sort: ExitSort, search: string) => ['stats', 'exit-ips', sort, search] as const,
};

export function useStatsOverview() {
  return useQuery<StatsOverview, AppError>({ queryKey: [...statsKeys.all, 'overview'], queryFn: statsApi.overview, refetchInterval: STATS_REFETCH_MS * 3, staleTime: STATS_REFETCH_MS, retry: false });
}

export function useStatsReport(range: StatsRange, exitSort: ExitSort) {
  return useQuery<StatsReport, AppError>({
    queryKey: statsKeys.report(range, exitSort),
    queryFn: () => statsApi.report({ range, exit_sort: exitSort, limit: REPORT_TOP_LIMIT }),
    refetchInterval: STATS_REFETCH_MS,
    staleTime: STATS_REFETCH_MS,
    placeholderData: keepPreviousData,
    retry: false,
  });
}

/** Paged exit-IP table: 100 rows per request, the next page is fetched when the user scrolls near the end. */
export function useStatsExitIps(sort: ExitSort, search: string, enabled = true) {
  return useInfiniteQuery<ExitIpStat[], AppError, InfiniteData<ExitIpStat[], number>, readonly unknown[], number>({
    queryKey: statsKeys.exitIps(sort, search),
    queryFn: ({ pageParam }) => statsApi.exitIps({ sort, limit: EXIT_PAGE_SIZE, offset: pageParam, search }),
    initialPageParam: 0,
    getNextPageParam: (last, all) => (last.length < EXIT_PAGE_SIZE ? undefined : all.length * EXIT_PAGE_SIZE),
    refetchInterval: STATS_REFETCH_MS * 3,
    staleTime: STATS_REFETCH_MS,
    placeholderData: keepPreviousData,
    retry: false,
    enabled,
  });
}

/** Flattens the loaded pages. */
export function flattenPages(d: InfiniteData<ExitIpStat[], number> | undefined): ExitIpStat[] {
  return d ? d.pages.flat() : [];
}

/**
 * `cirquora://stats-updated` -> invalidate the stats queries at most once per 5 s (leading + trailing).
 * Mount once on the Statistics screen.
 */
export function useStatsSync() {
  const qc = useQueryClient();
  const last = useRef(0);
  useEffect(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let unlisten: (() => void) | null = null;
    const fire = () => {
      last.current = Date.now();
      timer = null;
      void qc.invalidateQueries({ queryKey: statsKeys.all });
    };
    const onEvent = () => {
      if (timer) return;
      const wait = Math.max(0, STATS_REFETCH_MS - (Date.now() - last.current));
      timer = setTimeout(fire, wait);
    };
    void statsSubscribe(onEvent).then((u) => (disposed ? u() : (unlisten = u)));
    return () => {
      disposed = true;
      if (timer) clearTimeout(timer);
      unlisten?.();
    };
  }, [qc]);
}

/** Current stats settings from `AppSettings.stats` (defaults while loading or when absent). */
export function useStatsSettings() {
  const q = useSettings();
  const settings = normalizeStatsSettings(q.data?.stats);
  return { settings, query: q };
}

export function useSaveStatsSettings() {
  const qc = useQueryClient();
  return useMutation<AppSettings, AppError, StatsSettings>({
    mutationFn: async (next) => {
      const errs = validateStatsSettings(next);
      if (errs.length) throw { code: 'invalid_config', message: errs[0]!.message } satisfies AppError;
      const current = qc.getQueryData<AppSettings>(qk.settings) ?? (await api.getSettings());
      const saved = await api.setSettings({ ...current, stats: next });
      await statsApi.applySettings(next);
      return saved;
    },
    onSuccess: (saved) => {
      qc.setQueryData(qk.settings, saved);
      void qc.invalidateQueries({ queryKey: statsKeys.all });
    },
  });
}

export function useStatsExport() {
  return useMutation<string, AppError, StatsExportFormat>({ mutationFn: (f) => statsApi.export(f) });
}

export function useStatsReset() {
  const qc = useQueryClient();
  return useMutation<void, AppError, void>({
    mutationFn: () => statsApi.reset(),
    onSuccess: () => {
      qc.removeQueries({ queryKey: statsKeys.all });
      void qc.invalidateQueries({ queryKey: statsKeys.all });
    },
  });
}
