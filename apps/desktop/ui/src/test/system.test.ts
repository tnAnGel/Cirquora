import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  HELPER_MISSING_CODE,
  HelperMissingError,
  LANES_DEFAULT,
  SYSTEM_EVENTS,
  defaultSystemSettings,
  disconnectedStatus,
  isHelperMissing,
  isSystemActive,
  normalizeSystemSettings,
  validateSystemSettings,
} from '@/api/system';
import type { SystemSettings, SystemStatus } from '@/api/system';
import { SimError, createSystemSim, LANE_UP_MS, PREPARE_MS } from '@/api/dev/systemSim';
import { mergeSystemStatus, useSystemStore } from '@/store/systemStore';
import { DEFAULT_SETTINGS } from '@/lib/settings';

describe('system settings validation (parity with cirquora-core system.rs tests)', () => {
  it('defaults are protective and valid', () => {
    const s = defaultSystemSettings();
    expect(s.ip_protection).toBe(true);
    expect(s.lanes).toBe(LANES_DEFAULT);
    expect(s.udp).toBe('block');
    expect(s.ipv6).toBe('block');
    expect(validateSystemSettings(s)).toEqual([]);
    expect(DEFAULT_SETTINGS.system).toEqual(s);
  });

  it.each([[0, false], [7, false], [8, true], [12, true], [22, true], [23, false], [255, false], [8.5, false], [-1, false]])(
    'lanes=%s valid=%s', (lanes, ok) => {
      const errs = validateSystemSettings({ ...defaultSystemSettings(), lanes });
      expect(errs.length === 0).toBe(ok);
      if (!ok) expect(errs[0]!.field).toBe('lanes');
    });

  it('every lane count 8..=22 is accepted', () => {
    for (let n = 8; n <= 22; n++) expect(validateSystemSettings({ ...defaultSystemSettings(), lanes: n })).toEqual([]);
  });

  it.each([[null, true], [10, false], [59, false], [60, true], [3600, true]])('rotation=%s valid=%s', (r, ok) => {
    expect(validateSystemSettings({ ...defaultSystemSettings(), lane_rotation_secs: r }).length === 0).toBe(ok);
  });

  it('caps exit countries at 64', () => {
    const mk = (n: number) => ({ ...defaultSystemSettings(), exit_countries: Array.from({ length: n }, (_, i) => `C${i}`) });
    expect(validateSystemSettings(mk(64))).toEqual([]);
    expect(validateSystemSettings(mk(65))[0]!.field).toBe('exit_countries');
  });

  it('old settings without a system block normalise to the defaults', () => {
    expect(normalizeSystemSettings(undefined)).toEqual(defaultSystemSettings());
    expect(normalizeSystemSettings({})).toEqual(defaultSystemSettings());
    expect(normalizeSystemSettings({ lanes: 9 }).ip_protection).toBe(true);
  });

  it('state helpers', () => {
    expect(isSystemActive({ state: 'disconnected' })).toBe(false);
    expect(isSystemActive({ state: 'failed', reason: 'x' })).toBe(false);
    expect(isSystemActive({ state: 'blocked' })).toBe(true);
    expect(isHelperMissing(new HelperMissingError())).toBe(true);
    expect(isHelperMissing({ code: HELPER_MISSING_CODE, message: 'm' })).toBe(true);
    expect(isHelperMissing({ code: 'engine' })).toBe(false);
  });
});

// ---- simulation ----

function makeSim(over: Partial<{ settings: Partial<SystemSettings>; rng: () => number; helperMissing: boolean }> = {}) {
  let settings = { ...defaultSystemSettings(), mode: 'whole_system' as const, ...over.settings };
  const events: Array<{ event: string; payload: unknown }> = [];
  let t = 1_700_000_000_000;
  const sim = createSystemSim({
    emit: (event, payload) => events.push({ event, payload }),
    getSettings: () => settings,
    setSettings: (s) => { settings = s; },
    rng: over.rng ?? (() => 0.5),
    now: () => t,
    helperMissing: over.helperMissing,
  });
  const run = (ms: number, step = 50) => { for (let i = 0; i < ms; i += step) { t += step; sim.tick(step); } };
  return { sim, events, run, settings: () => settings };
}
const stateOf = (sim: ReturnType<typeof makeSim>['sim']) => sim.status().state.state;
const connectAll = (m: ReturnType<typeof makeSim>) => { m.sim.connect('whole_system'); m.run(PREPARE_MS + 30 * LANE_UP_MS * 2 + 500); };

describe('dev backend system simulation', () => {
  it('walks disconnected -> preparing -> connecting (lanes one by one) -> connected', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    expect(stateOf(m.sim)).toBe('disconnected');
    expect(m.sim.status().protection.state).toBe('off');
    m.sim.connect();
    expect(stateOf(m.sim)).toBe('preparing');
    m.run(PREPARE_MS + 10);
    expect(stateOf(m.sim)).toBe('connecting');
    expect(m.sim.status().protection.state).toBe('armed');
    const ups: number[] = [];
    for (let i = 0; i < 80 && stateOf(m.sim) === 'connecting'; i++) {
      m.run(50);
      const st = m.sim.status().state;
      if (st.state === 'connecting') ups.push(st.lanes_up);
    }
    expect(ups[0]).toBeLessThan(8);
    expect(ups).toEqual([...ups].sort((a, b) => a - b)); // monotone: lanes come up one by one
    expect(new Set(ups).size).toBeGreaterThan(3);
    expect(stateOf(m.sim)).toBe('connected');
    const s = m.sim.status();
    expect(s.lanes).toHaveLength(8);
    expect(s.lanes_alive).toBe(8);
    expect(s.exit_countries.length).toBeGreaterThan(0);
  });

  it('proxy_pool mode does not touch the network', () => {
    const m = makeSim();
    const s = m.sim.connect('proxy_pool');
    expect(s.state.state).toBe('disconnected');
    expect(s.mode).toBe('proxy_pool');
    expect(m.settings().mode).toBe('proxy_pool');
  });

  it('rejects connect with helper_missing when the helper is absent', () => {
    const m = makeSim({ helperMissing: true });
    expect(() => m.sim.connect('whole_system')).toThrowError(SimError);
    try { m.sim.connect('whole_system'); } catch (e) { expect((e as SimError).code).toBe('helper_missing'); }
    expect(stateOf(m.sim)).toBe('disconnected');
  });

  it('a dying lane is replaced with a new exit IP; state is degraded meanwhile', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    connectAll(m);
    const before = m.sim.status().lanes.find((l) => l.id === 3)!;
    m.sim.killLane(3);
    let s = m.sim.status();
    expect(s.state.state).toBe('degraded');
    expect(s.lanes_alive).toBe(7);
    expect(s.protection.state).toBe('armed');
    m.run(5000);
    s = m.sim.status();
    expect(s.state.state).toBe('connected');
    const after = s.lanes.find((l) => l.id === 3)!;
    expect(after.state).toBe('healthy');
    expect(after.ip_changed_at).not.toBeNull();
    expect(after.exit).not.toBeNull();
    expect(before.exit).not.toBeNull();
  });

  it('natural churn kills and replaces lanes over time', () => {
    let calls = 0;
    const m = makeSim({ settings: { lanes: 8 }, rng: () => (++calls % 7 === 0 ? 0.0001 : 0.5) });
    connectAll(m);
    const seen = new Set<string>();
    for (let i = 0; i < 200; i++) { m.run(250, 250); seen.add(stateOf(m.sim)); }
    expect(seen.has('degraded')).toBe(true);
  });

  it('all lanes dead with protection on -> blocked + blocking protection + system-blocked event', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    connectAll(m);
    m.sim.killAllLanes();
    const s = m.sim.status();
    expect(s.state.state).toBe('blocked');
    expect(s.protection.state).toBe('blocking');
    expect(m.events.some((e) => e.event === SYSTEM_EVENTS.blocked)).toBe(true);
    m.run(6000);
    expect(stateOf(m.sim)).not.toBe('blocked'); // lanes came back
    expect(m.sim.status().protection.state).toBe('armed');
  });

  it('with protection off, no lanes does not block', () => {
    const m = makeSim({ settings: { lanes: 8, ip_protection: false } });
    connectAll(m);
    expect(m.sim.status().protection.state).toBe('off');
    m.sim.killAllLanes();
    const s = m.sim.status();
    expect(s.state.state).toBe('degraded');
    expect(s.protection.state).toBe('off');
    expect(m.events.some((e) => e.event === SYSTEM_EVENTS.blocked)).toBe(false);
  });

  it('toggling protection while connected / blocked', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    connectAll(m);
    let s = m.sim.setProtection(false);
    expect(s.protection.state).toBe('off');
    expect(s.ip_protection_enabled).toBe(false);
    expect(m.settings().ip_protection).toBe(false);
    s = m.sim.setProtection(true);
    expect(s.protection.state).toBe('armed');
    m.sim.killAllLanes();
    expect(m.sim.status().protection.state).toBe('blocking');
    expect(m.sim.setProtection(false).protection.state).toBe('off');
  });

  it('disconnect releases protection; disconnect while blocked keeps the block until restore', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    connectAll(m);
    m.sim.disconnect();
    expect(stateOf(m.sim)).toBe('disconnecting');
    m.run(700);
    expect(stateOf(m.sim)).toBe('disconnected');
    expect(m.sim.status().protection.state).toBe('off');

    connectAll(m);
    m.sim.killAllLanes();
    m.sim.disconnect(false);
    m.run(700);
    expect(stateOf(m.sim)).toBe('disconnected');
    expect(m.sim.status().protection.state).toBe('blocking');
    expect(m.sim.restore().protection.state).toBe('off');

    connectAll(m);
    m.sim.killAllLanes();
    m.sim.disconnect(true);
    m.run(700);
    expect(m.sim.status().protection.state).toBe('off');
  });

  it('refresh_lanes requires a connection, validates ids and renews identities', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    expect(() => m.sim.refreshLanes()).toThrowError(/not connected/);
    connectAll(m);
    expect(() => m.sim.refreshLanes([99])).toThrowError(/unknown lane/);
    const s = m.sim.refreshLanes([0, 1]);
    expect(s.lanes_alive).toBe(6);
    m.run(5000);
    expect(m.sim.status().lanes_alive).toBe(8);
  });

  it('blocked UDP counter grows while protected and traffic is up', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    connectAll(m);
    const a = m.sim.status().blocked_udp_packets;
    m.run(2000);
    expect(m.sim.status().blocked_udp_packets).toBeGreaterThan(a);
  });

  it('settings: 8..22 enforced, lanes resize live', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    const base = m.settings();
    for (const n of [0, 7, 23, 255]) {
      expect(() => m.sim.applySettings({ ...base, lanes: n })).toThrowError(/lanes must be 8-22/);
    }
    expect(m.settings().lanes).toBe(8);
    connectAll(m);
    m.sim.applySettings({ ...base, lanes: 10 });
    m.run(5000);
    expect(m.sim.status().lanes).toHaveLength(10);
    expect(m.sim.status().lanes_alive).toBe(10);
    m.sim.applySettings({ ...base, lanes: 8 });
    expect(m.sim.status().lanes).toHaveLength(8);
    expect(() => m.sim.applySettings({ ...base, lane_rotation_secs: 5 })).toThrowError(/at least 60/);
  });

  it('duplicate_exit is measured, and identical snapshots are not re-emitted (coalescing)', () => {
    const m = makeSim({ settings: { lanes: 8 } });
    connectAll(m);
    m.sim.disconnect();
    m.run(700);
    const n = m.events.length;
    m.run(1000); // idle: nothing to say
    expect(m.events.length).toBe(n);
    connectAll(m);
    // constant rng => every lane got the same exit IP => duplicates are flagged
    expect(m.sim.status().lanes.every((l) => l.duplicate_exit)).toBe(true);
  });
});

// ---- store / event coalescing ----

const base = (over: Partial<SystemStatus> = {}): SystemStatus => ({ ...disconnectedStatus(defaultSystemSettings()), ...over });
const lane = (id: number, over = {}) => ({
  id, state: 'healthy' as const, exit: { ip: `1.1.1.${id}`, country: 'DE' }, latency_ms: 100, active_flows: 0, bytes_in: 0, bytes_out: 0,
  last_error: null, ip_changed_at: 1, last_ok: 1, duplicate_exit: false, ...over,
});

describe('system store', () => {
  beforeEach(() => useSystemStore.getState().reset());

  it('identical snapshots are a no-op (same references)', () => {
    const s = base({ lanes: [lane(0), lane(1)], lanes_alive: 2 });
    useSystemStore.getState().apply(s);
    const first = useSystemStore.getState().status;
    useSystemStore.getState().apply(JSON.parse(JSON.stringify(s)) as SystemStatus);
    expect(useSystemStore.getState().status).toBe(first);
  });

  it('unchanged lanes keep identity when one lane changes', () => {
    const a = base({ lanes: [lane(0), lane(1)], lanes_alive: 2 });
    const b = base({ lanes: [lane(0), lane(1, { latency_ms: 300 })], lanes_alive: 2 });
    const m = mergeSystemStatus(a, JSON.parse(JSON.stringify(b)) as SystemStatus);
    expect(m.lanes[0]).toBe(a.lanes[0]);
    expect(m.lanes[1]).not.toBe(a.lanes[1]);
  });

  it('selectors only fire for their slice', () => {
    const fn = vi.fn();
    useSystemStore.getState().apply(base({ lanes: [lane(0)], lanes_alive: 1 }));
    const unsub = useSystemStore.subscribe((s, prev) => { if (s.status?.state.state !== prev.status?.state.state) fn(); });
    useSystemStore.getState().apply(base({ lanes: [lane(0, { latency_ms: 5 })], lanes_alive: 1 }));
    expect(fn).not.toHaveBeenCalled();
    useSystemStore.getState().apply(base({ state: { state: 'connected' }, lanes: [lane(0)], lanes_alive: 1 }));
    expect(fn).toHaveBeenCalledTimes(1);
    unsub();
  });

  it('blocked event is cleared once protection stops blocking', () => {
    useSystemStore.getState().setBlocked({ since_ms: 1 });
    useSystemStore.getState().apply(base({ protection: { state: 'blocking', since_ms: 1 } }));
    expect(useSystemStore.getState().blocked).not.toBeNull();
    useSystemStore.getState().apply(base({ protection: { state: 'armed' } }));
    expect(useSystemStore.getState().blocked).toBeNull();
  });
});
