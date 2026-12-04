import type { Country, GeoPolicy, GroupConfig, ProxyConfig, ProxyStatus, RecoverySettings } from '@/api/types';
import { countryName } from './format';

export const emptyPolicy = (): GeoPolicy => ({ allow: [], exclude: [], strict: false });

export const DEFAULT_RECOVERY: RecoverySettings = { enabled: true, max_attempts: 5, base_backoff_ms: 1000, max_backoff_ms: 60000, auto_recover: true };

export const isPolicyEmpty = (p: GeoPolicy | null | undefined): boolean =>
  !p || (p.allow.length === 0 && p.exclude.length === 0 && !p.strict);

const norm = (codes: string[]) => [...new Set(codes.map((c) => c.trim().toUpperCase()).filter(Boolean))];

/** Canonical form: upper-case, de-duplicated, and `null` when it constrains nothing. */
export function normalizePolicy(p: GeoPolicy | null | undefined): GeoPolicy | null {
  if (!p) return null;
  const out: GeoPolicy = { allow: norm(p.allow), exclude: norm(p.exclude), strict: p.strict };
  return isPolicyEmpty(out) ? null : out;
}

export function policyEquals(a: GeoPolicy | null | undefined, b: GeoPolicy | null | undefined): boolean {
  const x = normalizePolicy(a);
  const y = normalizePolicy(b);
  if (!x || !y) return x === y;
  const same = (l: string[], r: string[]) => l.length === r.length && [...l].sort().every((c, i) => c === [...r].sort()[i]);
  return x.strict === y.strict && same(x.allow, y.allow) && same(x.exclude, y.exclude);
}

/** Countries present in both lists (an invalid policy). */
export function policyOverlap(p: GeoPolicy): string[] {
  const ex = new Set(p.exclude.map((c) => c.toUpperCase()));
  return norm(p.allow).filter((c) => ex.has(c));
}

/** Allowed countries that the engine reports as having no exit relays (or does not list at all). */
export function unreachableAllowed(p: GeoPolicy | null | undefined, countries: Country[] | undefined): string[] {
  if (!p || !countries || countries.length === 0) return [];
  const avail = new Map(countries.map((c) => [c.code, c.available]));
  return norm(p.allow).filter((c) => avail.get(c) !== true);
}

/** True when a strict allow-list cannot currently be satisfied by any exit. */
export function strictUnsatisfiable(p: GeoPolicy | null | undefined, countries: Country[] | undefined): boolean {
  if (!p || !p.strict || p.allow.length === 0) return false;
  return unreachableAllowed(p, countries).length === norm(p.allow).length;
}

export const hasOverride = (c: ProxyConfig): boolean => !!c.overrides.geo || !!c.overrides.recovery;
export function overrideKinds(c: ProxyConfig): Array<'geo' | 'recovery'> {
  const k: Array<'geo' | 'recovery'> = [];
  if (c.overrides.geo) k.push('geo');
  if (c.overrides.recovery) k.push('recovery');
  return k;
}

export function effectivePolicy(c: ProxyConfig, group: GroupConfig | null | undefined): { policy: GeoPolicy | null; source: 'proxy' | 'group' | 'none' } {
  if (c.overrides.geo) return { policy: c.overrides.geo, source: 'proxy' };
  if (group?.defaults.geo) return { policy: group.defaults.geo, source: 'group' };
  return { policy: null, source: 'none' };
}

/** Sets (or clears, for an empty policy) the per-proxy geo override. */
export function withGeoOverride(c: ProxyConfig, policy: GeoPolicy | null): ProxyConfig {
  return { ...c, overrides: { ...c.overrides, geo: normalizePolicy(policy) } };
}

/** Configs that actually change when `policy` is applied; unchanged proxies are skipped to avoid needless writes. */
export function applyPolicyToConfigs(configs: ProxyConfig[], ids: string[], policy: GeoPolicy | null): ProxyConfig[] {
  const want = new Set(ids);
  const out: ProxyConfig[] = [];
  for (const c of configs) {
    if (!want.has(c.id)) continue;
    if (policyEquals(c.overrides.geo, policy)) continue;
    out.push(withGeoOverride(c, policy));
  }
  return out;
}

export function withGroupGeo(g: GroupConfig, policy: GeoPolicy | null): GroupConfig {
  return { ...g, defaults: { ...g.defaults, geo: normalizePolicy(policy) } };
}

export function withGroupRecovery(g: GroupConfig, recovery: RecoverySettings | null): GroupConfig {
  return { ...g, defaults: { ...g.defaults, recovery } };
}

/** Number of endpoints currently exiting in each country (from real probes only). */
export function exitCounts(statuses: Iterable<ProxyStatus>): Map<string, number> {
  const m = new Map<string, number>();
  for (const s of statuses) {
    const c = s.exit?.country;
    if (c) m.set(c, (m.get(c) ?? 0) + 1);
  }
  return m;
}

export type AvailFilter = 'all' | 'available' | 'unavailable' | 'in_use';
export type CountrySortKey = 'name' | 'code' | 'endpoints' | 'availability';
export interface CountrySort {
  key: CountrySortKey;
  dir: 'asc' | 'desc';
}
export interface CountryRow {
  code: string;
  name: string;
  available: boolean;
  endpoints: number;
  /** Live exit-IP count when the backend reports it. */
  exit_ips?: number | null;
}

export function localName(c: Country, lang: string): string {
  const n = countryName(c.code, lang);
  return n === c.code ? c.name : n;
}

export function buildCountryRows(countries: Country[], counts: Map<string, number>, lang: string): CountryRow[] {
  return countries.map((c) => ({ code: c.code, name: localName(c, lang), available: c.available, endpoints: counts.get(c.code) ?? 0, ...(c.exit_ips != null ? { exit_ips: c.exit_ips } : {}) }));
}

export function filterCountryRows(rows: CountryRow[], q: string, avail: AvailFilter, englishNames?: Map<string, string>): CountryRow[] {
  const s = q.trim().toLowerCase();
  return rows.filter((r) => {
    if (avail === 'available' && !r.available) return false;
    if (avail === 'unavailable' && r.available) return false;
    if (avail === 'in_use' && r.endpoints === 0) return false;
    if (!s) return true;
    return r.code.toLowerCase().includes(s) || r.name.toLowerCase().includes(s) || (englishNames?.get(r.code) ?? '').toLowerCase().includes(s);
  });
}

const collator = new Intl.Collator(undefined, { sensitivity: 'base' });
export function sortCountryRows(rows: CountryRow[], sort: CountrySort): CountryRow[] {
  const dir = sort.dir === 'asc' ? 1 : -1;
  return rows.slice().sort((a, b) => {
    const r =
      sort.key === 'code'
        ? a.code.localeCompare(b.code) * dir
        : sort.key === 'endpoints'
          ? (a.endpoints - b.endpoints) * dir
          : sort.key === 'availability'
            ? (Number(a.available) - Number(b.available)) * dir
            : collator.compare(a.name, b.name) * dir;
    return r !== 0 ? r : collator.compare(a.name, b.name);
  });
}

/** Effective auto-recover of an endpoint: its own recovery override, else the group default, else on. */
export function effectiveAutoRecover(c: Pick<ProxyConfig, 'overrides'> | null | undefined, group: GroupConfig | null | undefined): boolean {
  return c?.overrides.recovery?.auto_recover ?? group?.defaults.recovery?.auto_recover ?? true;
}

/**
 * Recovery override to store when the user sets auto-recover to `value`. If nothing is overridden yet
 * and the value equals what the endpoint inherits, stay inherited (`null`); otherwise keep the other
 * recovery fields (own override, else the group's, else the defaults) and change only the flag.
 */
export function withAutoRecover(current: RecoverySettings | null | undefined, group: GroupConfig | null | undefined, value: boolean): RecoverySettings | null {
  const inherited = group?.defaults.recovery ?? null;
  if (!current && value === (inherited?.auto_recover ?? true)) return null;
  return { ...(current ?? inherited ?? DEFAULT_RECOVERY), auto_recover: value };
}

/** Whole seconds until the next automatic attempt (>= 0), or null when none is planned. */
export function retrySecondsLeft(at: number | null | undefined, nowMs: number): number | null {
  if (at == null) return null;
  return Math.max(0, Math.ceil(at - nowMs / 1000));
}
