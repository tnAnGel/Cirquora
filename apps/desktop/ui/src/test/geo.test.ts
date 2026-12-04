import { describe, expect, it } from 'vitest';
import type { Country, GeoPolicy } from '@/api/types';
import {
  applyPolicyToConfigs,
  buildCountryRows,
  effectivePolicy,
  exitCounts,
  filterCountryRows,
  hasOverride,
  isPolicyEmpty,
  normalizePolicy,
  policyEquals,
  policyOverlap,
  sortCountryRows,
  strictUnsatisfiable,
  unreachableAllowed,
  withGroupGeo,
} from '@/lib/geo';
import { cfg, st } from './fixtures';

const countries: Country[] = [
  { code: 'NL', name: 'Netherlands', available: true },
  { code: 'DE', name: 'Germany', available: true },
  { code: 'IS', name: 'Iceland', available: false },
  { code: 'LU', name: 'Luxembourg', available: false },
];
const pol = (allow: string[] = [], exclude: string[] = [], strict = false): GeoPolicy => ({ allow, exclude, strict });

describe('geo policy helpers', () => {
  it('normalises case, duplicates and empties', () => {
    expect(normalizePolicy(pol(['nl', 'NL', ' de '], []))).toEqual(pol(['NL', 'DE']));
    expect(normalizePolicy(pol())).toBeNull();
    expect(normalizePolicy(pol([], [], true))).toEqual(pol([], [], true));
    expect(isPolicyEmpty(null)).toBe(true);
  });

  it('compares policies ignoring order and case', () => {
    expect(policyEquals(pol(['NL', 'DE']), pol(['de', 'nl']))).toBe(true);
    expect(policyEquals(pol(['NL']), pol(['NL'], [], true))).toBe(false);
    expect(policyEquals(null, pol())).toBe(true);
  });

  it('detects allow/exclude overlap', () => {
    expect(policyOverlap(pol(['NL', 'DE'], ['de']))).toEqual(['DE']);
    expect(policyOverlap(pol(['NL'], ['DE']))).toEqual([]);
  });

  it('flags allowed countries without exit relays and strict policies that cannot be satisfied', () => {
    expect(unreachableAllowed(pol(['NL', 'IS']), countries)).toEqual(['IS']);
    expect(strictUnsatisfiable(pol(['IS', 'LU'], [], true), countries)).toBe(true);
    expect(strictUnsatisfiable(pol(['IS', 'NL'], [], true), countries)).toBe(false);
    expect(strictUnsatisfiable(pol(['IS'], [], false), countries)).toBe(false);
    // unknown exit list: nothing is claimed
    expect(strictUnsatisfiable(pol(['IS'], [], true), undefined)).toBe(false);
    expect(unreachableAllowed(pol(['IS']), [])).toEqual([]);
  });
});

describe('applying a geo profile', () => {
  const a = cfg('1');
  const b = cfg('2', { overrides: { geo: pol(['NL']) } });
  const c = cfg('3');

  it('sets the override only on targeted proxies and skips ones that already match', () => {
    const out = applyPolicyToConfigs([a, b, c], ['1', '2'], pol(['NL']));
    expect(out.map((x) => x.id)).toEqual(['1']); // 2 already matches, 3 not targeted
    expect(out[0]!.overrides.geo).toEqual(pol(['NL']));
  });

  it('clears the override for an empty policy and keeps other overrides', () => {
    const d = cfg('4', { overrides: { geo: pol(['DE']), recovery: { enabled: true, max_attempts: 2, base_backoff_ms: 100, max_backoff_ms: 200, auto_recover: true } } });
    const [res] = applyPolicyToConfigs([d], ['4'], null);
    expect(res!.overrides.geo).toBeNull();
    expect(res!.overrides.recovery?.max_attempts).toBe(2);
  });

  it('does not mutate its inputs', () => {
    const before = JSON.stringify(a);
    applyPolicyToConfigs([a], ['1'], pol(['DE']));
    expect(JSON.stringify(a)).toBe(before);
  });

  it('applies to a group defaults without touching recovery', () => {
    const g = { id: 'g', name: 'G', defaults: { recovery: { enabled: false, max_attempts: 1, base_backoff_ms: 100, max_backoff_ms: 100, auto_recover: true } } };
    const next = withGroupGeo(g, pol(['NL'], [], true));
    expect(next.defaults.geo).toEqual(pol(['NL'], [], true));
    expect(next.defaults.recovery).toEqual(g.defaults.recovery);
  });

  it('resolves the effective policy and override indicator', () => {
    const grp = { id: 'g', name: 'G', defaults: { geo: pol(['DE']) } };
    expect(effectivePolicy(cfg('1'), grp)).toEqual({ policy: pol(['DE']), source: 'group' });
    expect(effectivePolicy(cfg('1', { overrides: { geo: pol(['NL']) } }), grp).source).toBe('proxy');
    expect(effectivePolicy(cfg('1'), null).source).toBe('none');
    expect(hasOverride(cfg('1'))).toBe(false);
    expect(hasOverride(cfg('1', { overrides: { geo: pol(['NL']) } }))).toBe(true);
  });
});

describe('country list model', () => {
  const counts = exitCounts([st('1', { exit: { ip: '1.1.1.1', country: 'NL' } }), st('2', { exit: { ip: '1.1.1.2', country: 'NL' } }), st('3', { exit: null }), st('4', { exit: { ip: null, country: 'DE' } })]);
  const rows = buildCountryRows(countries, counts, 'en');
  const english = new Map(countries.map((c) => [c.code, c.name]));

  it('counts endpoints per exit country from real probes only', () => {
    expect(counts.get('NL')).toBe(2);
    expect(counts.get('DE')).toBe(1);
    expect(counts.has('IS')).toBe(false);
  });

  it('filters by search (name or code) and availability', () => {
    expect(filterCountryRows(rows, 'neth', 'all', english).map((r) => r.code)).toEqual(['NL']);
    expect(filterCountryRows(rows, 'is', 'all', english).map((r) => r.code)).toContain('IS');
    expect(filterCountryRows(rows, '', 'unavailable').map((r) => r.code).sort()).toEqual(['IS', 'LU']);
    expect(filterCountryRows(rows, '', 'available').length).toBe(2);
    expect(filterCountryRows(rows, '', 'in_use').map((r) => r.code).sort()).toEqual(['DE', 'NL']);
  });

  it('sorts by endpoints, availability, code and name in both directions', () => {
    expect(sortCountryRows(rows, { key: 'endpoints', dir: 'desc' })[0]!.code).toBe('NL');
    expect(sortCountryRows(rows, { key: 'code', dir: 'asc' }).map((r) => r.code)).toEqual(['DE', 'IS', 'LU', 'NL']);
    expect(sortCountryRows(rows, { key: 'name', dir: 'desc' })[0]!.code).toBe('NL');
    expect(sortCountryRows(rows, { key: 'availability', dir: 'desc' }).slice(0, 2).every((r) => r.available)).toBe(true);
  });
});
