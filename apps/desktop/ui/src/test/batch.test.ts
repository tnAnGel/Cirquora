import { describe, expect, it, vi } from 'vitest';
import { batchNames, batchRoom, planPorts, runBatch, validateCount } from '@/lib/batch';
import { activeFilterCount, toolbarLayout } from '@/lib/toolbarLayout';
import { cfg } from './fixtures';

const items = (n: number) => Array.from({ length: n }, (_, i) => cfg(String(i + 1), { name: `P ${i + 1}`, listen_port: 9100 + i }));
const entry = (c: { id: string; group?: string | null }) => Promise.resolve({ config: cfg(c.id), status: {} as never });

describe('planPorts', () => {
  it('allocates sequentially and skips used ports', () => {
    const p = planPorts('9000', 3, [cfg('1', { listen_port: 9001 })]);
    expect(p).toEqual({ ports: [9000, 9002, 9003], skipped: 1, error: null });
  });
  it('treats a wildcard bind as occupying the port', () => {
    const p = planPorts('9000', 2, [cfg('1', { listen_port: 9000, listen_ip: '0.0.0.0' })]);
    expect(p.ports).toEqual([9001, 9002]);
  });
  it('reports overflow past 65535 and invalid starts', () => {
    expect(planPorts('65534', 5, []).error).toBe('portsOverflow');
    expect(planPorts('80', 2, []).error).toBe('portPrivileged');
    expect(planPorts('', 2, []).error).toBe('portInvalid');
  });
});

describe('batch helpers', () => {
  it('names, count and room', () => {
    expect(batchNames(' Proxy ', 2)).toEqual(['Proxy 1', 'Proxy 2']);
    expect(batchRoom(10, 4)).toBe(6);
    expect(batchRoom(1000, 0)).toBe(200);
    expect(validateCount(0, 5)).toBe('countInvalid');
    expect(validateCount(NaN, 5)).toBe('countInvalid');
    expect(validateCount(201, 500)).toBe('countInvalid');
    expect(validateCount(6, 5)).toBe('countLimit');
    expect(validateCount(5, 5)).toBeNull();
  });
});

describe('runBatch', () => {
  it('creates strictly sequentially and reports progress', async () => {
    let inFlight = 0;
    let maxInFlight = 0;
    const createProxy = vi.fn(async (c: { id: string; group?: string | null }) => {
      maxInFlight = Math.max(maxInFlight, ++inFlight);
      await Promise.resolve();
      inFlight--;
      return entry(c);
    });
    const prog: number[] = [];
    const r = await runBatch(items(4), { createProxy, upsertGroup: vi.fn() }, { onProgress: (d) => prog.push(d) });
    expect(maxInFlight).toBe(1);
    expect(r.created).toEqual(['1', '2', '3', '4']);
    expect(r.failure).toBeNull();
    expect(prog).toEqual([0, 1, 2, 3, 4]);
  });

  it('stops at the first failure and says exactly what was created and why', async () => {
    const createProxy = vi.fn(async (c: { id: string; group?: string | null }) => {
      if (c.id === '3') throw { code: 'port_in_use', message: 'port busy' };
      return entry(c);
    });
    const r = await runBatch(items(5), { createProxy, upsertGroup: vi.fn() });
    expect(r.created).toEqual(['1', '2']);
    expect(r.failure).toEqual({ index: 2, name: 'P 3', error: 'port busy' });
    expect(createProxy).toHaveBeenCalledTimes(3);
  });

  it('can be cancelled between items', async () => {
    const ac = new AbortController();
    const createProxy = vi.fn(async (c: { id: string; group?: string | null }) => {
      if (c.id === '2') ac.abort();
      return entry(c);
    });
    const r = await runBatch(items(5), { createProxy, upsertGroup: vi.fn() }, { signal: ac.signal });
    expect(r.cancelled).toBe(true);
    expect(r.created).toEqual(['1', '2']);
    expect(r.failure).toBeNull();
  });

  it('creates a new group first and assigns it; a group failure creates nothing', async () => {
    const upsertGroup = vi.fn(async (g) => g);
    const createProxy = vi.fn(entry as (c: { id: string; group: string | null }) => ReturnType<typeof entry>);
    const g = { id: 'g1', name: 'Pool', defaults: {} };
    const r = await runBatch(items(2), { createProxy, upsertGroup }, { newGroup: g });
    expect(r.newGroup).toEqual(g);
    expect(createProxy.mock.calls.every((c) => c[0].group === 'g1')).toBe(true);

    const bad = vi.fn().mockRejectedValue({ message: 'nope' });
    const create2 = vi.fn(entry);
    const r2 = await runBatch(items(2), { createProxy: create2, upsertGroup: bad }, { newGroup: g });
    expect(r2.failure).toEqual({ index: -1, name: 'Pool', error: 'nope' });
    expect(create2).not.toHaveBeenCalled();
  });
});

describe('toolbarLayout', () => {
  it('collapses progressively and never needs a wrap', () => {
    expect(toolbarLayout(0)).toEqual({ filters: 'full', iconOnly: false });
    expect(toolbarLayout(1176)).toEqual({ filters: 'full', iconOnly: false });
    expect(toolbarLayout(700)).toEqual({ filters: 'compact', iconOnly: false });
    expect(toolbarLayout(600)).toEqual({ filters: 'popover', iconOnly: false });
    expect(toolbarLayout(420)).toEqual({ filters: 'popover', iconOnly: true });
  });
  it('counts active filter facets', () => {
    expect(activeFilterCount({ status: 'all', country: '', group: '' })).toBe(0);
    expect(activeFilterCount({ status: 'running', country: 'NL', group: '' })).toBe(2);
  });
});
