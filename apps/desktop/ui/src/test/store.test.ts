import { beforeEach, describe, expect, it } from 'vitest';
import { mergeStatuses, statusEqual, useProxyStore } from '@/store/proxyStore';
import { pushSample } from '@/store/trafficStore';
import { useUiStore, DEFAULT_FILTERS } from '@/store/uiStore';
import { cfg, st } from './fixtures';

describe('proxy store status deltas', () => {
  beforeEach(() => {
    useProxyStore.getState().reset();
    useProxyStore.getState().hydrate([
      { config: cfg('1'), status: st('1') },
      { config: cfg('2'), status: st('2', { state: 'stopped', exit: null, latency_ms: null }) },
    ]);
  });

  it('hydrates normalised state and marks loaded', () => {
    const s = useProxyStore.getState();
    expect(s.loaded).toBe(true);
    expect(s.order).toEqual(['1', '2']);
    expect(s.statuses['2']!.state).toBe('stopped');
  });

  it('applies a delta by replacing only the changed status and keeping other identities', () => {
    const before = useProxyStore.getState().statuses;
    useProxyStore.getState().applyStatusBatch([st('1', { latency_ms: 250 })]);
    const after = useProxyStore.getState().statuses;
    expect(after['1']!.latency_ms).toBe(250);
    expect(after['2']).toBe(before['2']);
    expect(after).not.toBe(before);
  });

  it('is a no-op (same references) when the delta changes nothing', () => {
    const before = useProxyStore.getState();
    before.applyStatusBatch([st('1')]);
    expect(useProxyStore.getState().statuses).toBe(before.statuses);
  });

  it('ignores deltas for unknown proxies', () => {
    const before = useProxyStore.getState().statuses;
    useProxyStore.getState().applyStatusBatch([st('999')]);
    expect(useProxyStore.getState().statuses).toBe(before);
  });

  it('last write wins inside a batch', () => {
    useProxyStore.getState().applyStatusBatch([st('1', { latency_ms: 1 }), st('1', { latency_ms: 2 })]);
    expect(useProxyStore.getState().statuses['1']!.latency_ms).toBe(2);
  });

  it('hydrate keeps identity of unchanged statuses', () => {
    const prev = useProxyStore.getState().statuses['1'];
    useProxyStore.getState().hydrate([{ config: cfg('1'), status: st('1') }]);
    expect(useProxyStore.getState().statuses['1']).toBe(prev);
    expect(useProxyStore.getState().order).toEqual(['1']);
  });

  it('mergeStatuses is pure', () => {
    const cur = { '1': st('1') };
    const out = mergeStatuses(cur, { '1': cfg('1') }, [st('1', { state: 'failed' })]);
    expect(cur['1']!.state).toBe('healthy');
    expect(out['1']!.state).toBe('failed');
    expect(statusEqual(cur['1']!, st('1'))).toBe(true);
  });
});

describe('traffic ring buffer', () => {
  it('keeps at most max samples, dropping the oldest', () => {
    let s: ReturnType<typeof pushSample> = [];
    for (let i = 0; i < 10; i++) s = pushSample(s, { t: i, inBps: i, outBps: 0 }, 4);
    expect(s.map((x) => x.t)).toEqual([6, 7, 8, 9]);
  });
});

describe('ui store selection and sort', () => {
  beforeEach(() => useUiStore.setState({ selected: {}, activeId: null, filters: DEFAULT_FILTERS, sort: { key: 'name', dir: 'asc' } }));
  it('toggles selection', () => {
    useUiStore.getState().toggleSelected('a');
    useUiStore.getState().toggleSelected('b');
    useUiStore.getState().toggleSelected('a');
    expect(Object.keys(useUiStore.getState().selected)).toEqual(['b']);
  });
  it('cycles sort direction on the same key and resets on a new key', () => {
    useUiStore.getState().setSort('name');
    expect(useUiStore.getState().sort).toEqual({ key: 'name', dir: 'desc' });
    useUiStore.getState().setSort('latency');
    expect(useUiStore.getState().sort).toEqual({ key: 'latency', dir: 'asc' });
  });
});
