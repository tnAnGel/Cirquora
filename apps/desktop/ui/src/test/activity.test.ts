import { describe, expect, it } from 'vitest';
import type { ActivityEvent } from '@/api/types';
import { eventToText, matchesActivity, mergeEvents, redact } from '@/lib/activity';

const ev = (ts_ms: number, level: ActivityEvent['level'], component: string, message: string, proxy: string | null = null): ActivityEvent => ({ ts_ms, level, component, proxy, message });
const none = { level: '' as const, component: '', search: '' };

describe('activity filtering', () => {
  const list = [ev(1, 'debug', 'health', 'probe ok'), ev(2, 'info', 'engine', 'Engine ready'), ev(3, 'warn', 'health', 'slow probe'), ev(4, 'error', 'proxy', 'circuit failed', 'p1')];

  it('level is a minimum level', () => {
    expect(list.filter((e) => matchesActivity(e, { ...none, level: 'warn' })).map((e) => e.ts_ms)).toEqual([3, 4]);
    expect(list.filter((e) => matchesActivity(e, { ...none, level: 'info' })).length).toBe(3);
  });
  it('filters by component and case-insensitive search across message, component and proxy', () => {
    expect(list.filter((e) => matchesActivity(e, { ...none, component: 'health' })).length).toBe(2);
    expect(list.filter((e) => matchesActivity(e, { ...none, search: 'ENGINE' })).length).toBe(1);
    expect(list.filter((e) => matchesActivity(e, { ...none, search: 'p1' })).length).toBe(1);
  });
  it('merges history and live events, de-duplicates and sorts oldest first', () => {
    const merged = mergeEvents([[list[3]!, list[0]!], [list[3]!, list[1]!]], none);
    expect(merged.map((e) => e.ts_ms)).toEqual([1, 2, 4]);
  });
  it('applies the filter to live events too and respects the cap', () => {
    expect(mergeEvents([list], { ...none, level: 'error' }).length).toBe(1);
    expect(mergeEvents([list], none, 2).map((e) => e.ts_ms)).toEqual([3, 4]);
  });
});

describe('sensitive data never reaches the screen or clipboard', () => {
  it.each([
    ['listener password=hunter2 rejected', 'hunter2'],
    ['auth token: abcdef123456 used', 'abcdef123456'],
    ['header Authorization: Bearer abcdefghijklmnop', 'abcdefghijklmnop'],
    ['connect socks5://user:s3cret@127.0.0.1:9050', 's3cret'],
    ['api_key="k-123-456"', 'k-123-456'],
  ])('redacts %s', (text, secret) => {
    const out = redact(text);
    expect(out).not.toContain(secret);
    expect(out).toContain('[redacted]');
  });

  it('leaves ordinary text alone', () => {
    expect(redact('Proxy #4 is healthy (exit NL)')).toBe('Proxy #4 is healthy (exit NL)');
  });

  it('copy text is redacted and carries level, component and proxy', () => {
    const t = eventToText(ev(Date.UTC(2026, 0, 2, 3, 4, 5), 'warn', 'api', 'bad password=x1', 'p9'), 'Edge');
    expect(t).toContain('WARN');
    expect(t).toContain('[api]');
    expect(t).toContain('(Edge)');
    expect(t).not.toContain('x1');
  });
});
