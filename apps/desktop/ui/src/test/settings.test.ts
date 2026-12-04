import { describe, expect, it } from 'vitest';
import { DEFAULT_SETTINGS, isSettingsDirty, resetToDefaults, validateSettings } from '@/lib/settings';
import type { AppSettings } from '@/api/types';

const base = (): AppSettings => ({ ...DEFAULT_SETTINGS, limits: { ...DEFAULT_SETTINGS.limits } });

describe('settings dirty state', () => {
  it('is clean for equal values and while nothing is loaded', () => {
    expect(isSettingsDirty(base(), base())).toBe(false);
    expect(isSettingsDirty(null, base())).toBe(false);
    expect(isSettingsDirty(base(), undefined)).toBe(false);
  });

  it('detects a changed scalar and a changed limit', () => {
    expect(isSettingsDirty({ ...base(), notifications: false }, base())).toBe(true);
    const d = base();
    d.limits.max_endpoints = 5;
    expect(isSettingsDirty(d, base())).toBe(true);
  });

  it('ignores theme and language, which apply live', () => {
    expect(isSettingsDirty({ ...base(), theme: 'dark', language: 'ru' }, base())).toBe(false);
  });

  it('reverts to clean when a change is undone', () => {
    const d = { ...base(), engine: 'c_tor' as const };
    expect(isSettingsDirty(d, base())).toBe(true);
    expect(isSettingsDirty({ ...d, engine: 'arti' }, base())).toBe(false);
  });
});

describe('settings validation', () => {
  it('accepts defaults', () => expect(validateSettings(base())).toEqual({}));

  it('rejects out-of-range and non-integer values with the allowed range', () => {
    const s = base();
    s.health_interval_secs = 2;
    s.api_port = 80;
    s.limits.max_endpoints = NaN;
    s.limits.event_queue_capacity = 4;
    const e = validateSettings(s);
    expect(e.health_interval_secs).toEqual({ min: 5, max: 3600 });
    expect(e.api_port).toEqual({ min: 1024, max: 65535 });
    expect(e['limits.max_endpoints']).toBeDefined();
    expect(e['limits.event_queue_capacity']).toBeDefined();
    expect(e['limits.max_parallel_starts']).toBeUndefined();
  });
});

describe('reset to defaults', () => {
  it('restores every persisted field but keeps appearance', () => {
    const cur = { ...base(), theme: 'light' as const, language: 'ru', health_interval_secs: 10, api_enabled: true };
    cur.limits.max_endpoints = 7;
    const r = resetToDefaults(cur);
    expect(r.health_interval_secs).toBe(60);
    expect(r.api_enabled).toBe(false);
    expect(r.limits.max_endpoints).toBe(1000);
    expect(r.theme).toBe('light');
    expect(r.language).toBe('ru');
    expect(cur.limits.max_endpoints).toBe(7);
  });
});
