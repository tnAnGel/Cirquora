import { describe, expect, it } from 'vitest';
import { matchesFilters, sortRows } from '@/lib/filters';
import type { ProxyRow } from '@/lib/filters';
import { DEFAULT_FILTERS } from '@/store/uiStore';
import { cfg, st } from './fixtures';

const row = (id: string, c = {}, s = {}): ProxyRow => ({ id, config: cfg(id, c), status: st(id, s) });
const gn = (id: string | null) => (id === 'g1' ? 'Dev' : '');

const rows = [
  row('1', { group: 'g1' }),
  row('2', {}, { state: 'stopped', exit: null, latency_ms: null }),
  row('3', {}, { state: 'degraded', latency_ms: 500, exit: { ip: '10.0.0.9', country: 'DE' } }),
  row('4', {}, { state: 'failed', latency_ms: null, exit: null }),
];

describe('matchesFilters', () => {
  it('filters by status buckets', () => {
    const f = (status: 'running' | 'problem' | 'stopped') =>
      rows.filter((r) => matchesFilters(r, { ...DEFAULT_FILTERS, status }, gn)).map((r) => r.id);
    expect(f('running')).toEqual(['1', '3']);
    expect(f('problem')).toEqual(['3', '4']);
    expect(f('stopped')).toEqual(['2']);
  });
  it('filters by country and group', () => {
    expect(rows.filter((r) => matchesFilters(r, { ...DEFAULT_FILTERS, country: 'DE' }, gn)).map((r) => r.id)).toEqual(['3']);
    expect(rows.filter((r) => matchesFilters(r, { ...DEFAULT_FILTERS, group: 'g1' }, gn)).map((r) => r.id)).toEqual(['1']);
    expect(rows.filter((r) => matchesFilters(r, { ...DEFAULT_FILTERS, group: '__none' }, gn)).map((r) => r.id)).toEqual(['2', '3', '4']);
  });
  it('searches name, port, group and exit ip case-insensitively', () => {
    const s = (search: string) => rows.filter((r) => matchesFilters(r, { ...DEFAULT_FILTERS, search }, gn)).map((r) => r.id);
    expect(s('PROXY 2')).toEqual(['2']);
    expect(s('9003')).toEqual(['3']);
    expect(s('dev')).toEqual(['1']);
    expect(s('10.0.0.9')).toEqual(['3']);
    expect(s('127.0.0.1:9001')).toEqual(['1']);
    expect(s('nothing')).toEqual([]);
  });
});

describe('sortRows', () => {
  it('sorts latency ascending with missing values last, and descending keeps them last', () => {
    expect(sortRows(rows, { key: 'latency', dir: 'asc' }, gn).map((r) => r.id)).toEqual(['1', '3', '2', '4']);
    expect(sortRows(rows, { key: 'latency', dir: 'desc' }, gn).map((r) => r.id)).toEqual(['3', '1', '2', '4']);
  });
  it('sorts names naturally', () => {
    const r = [row('10', { name: 'P10' }), row('2', { name: 'P2' })];
    expect(sortRows(r, { key: 'name', dir: 'asc' }, gn).map((x) => x.id)).toEqual(['2', '10']);
  });
  it('puts problems first when sorting by status ascending', () => {
    expect(sortRows(rows, { key: 'status', dir: 'asc' }, gn).map((r) => r.id)[0]).toBe('4');
  });
  it('does not mutate its input', () => {
    const copy = rows.slice();
    sortRows(rows, { key: 'latency', dir: 'desc' }, gn);
    expect(rows).toEqual(copy);
  });
});
