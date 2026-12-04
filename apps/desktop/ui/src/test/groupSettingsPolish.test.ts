import { describe, expect, it } from 'vitest';
import { hasInherited, inheritedFrom } from '@/screens/Groups/inherit';
import { isUnavailable } from '@/screens/Settings/UpdatesBlock';
import { cfg } from './fixtures';

describe('inherited group defaults', () => {
  const g = { id: 'g1', name: 'Dev', defaults: { geo: { allow: ['DE'], exclude: [], strict: false }, rotation: { interval_secs: 60, sticky: false }, recovery: null } };
  it('reports geo and rotation inherited when the endpoint has no own values', () => {
    const i = inheritedFrom(cfg('1', { group: 'g1' }), g);
    expect(i).toMatchObject({ geo: true, recovery: false, rotation: { interval_secs: 60 } });
    expect(hasInherited(i)).toBe(true);
  });
  it('does not report overridden values', () => {
    const i = inheritedFrom(cfg('1', { group: 'g1', overrides: { geo: { allow: ['FR'], exclude: [], strict: false } }, rotation: { interval_secs: null, sticky: true } }), g);
    expect(i.geo).toBe(false);
    expect(i.rotation).toBeNull();
  });
  it('reports nothing for a group without defaults', () => {
    expect(hasInherited(inheritedFrom(cfg('1'), { id: 'g', name: 'x', defaults: {} }))).toBe(false);
  });
});

describe('updates availability', () => {
  it('recognises the dev-build error code', () => {
    expect(isUnavailable({ code: 'update_unavailable' })).toBe(true);
    expect(isUnavailable(new Error('x'))).toBe(false);
  });
});
