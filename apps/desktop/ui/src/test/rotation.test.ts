import { describe, expect, it } from 'vitest';
import { duplicateCount, intervalInvalid, modeOf, policyEq, rotationFrom, summarizeRotation } from '@/lib/rotation';
import { connectHost, needsAuth, poolLine, poolText } from '@/lib/pool';
import { mergeStatuses, statusEqual } from '@/store/proxyStore';
import { cfg, st } from './fixtures';

describe('rotation helpers', () => {
  it('maps policies to modes and back', () => {
    expect(modeOf(null)).toBe('default');
    expect(modeOf({ interval_secs: null, sticky: false })).toBe('default');
    expect(modeOf({ interval_secs: 60, sticky: false })).toBe('interval');
    expect(modeOf({ interval_secs: null, sticky: true })).toBe('sticky');
    expect(rotationFrom('default', 60)).toBeNull();
    expect(rotationFrom('interval', 45)).toEqual({ interval_secs: 45, sticky: false });
    expect(rotationFrom('sticky', 45)).toEqual({ interval_secs: null, sticky: true });
    expect(policyEq(null, { interval_secs: null, sticky: false })).toBe(true);
    expect(policyEq({ interval_secs: 30, sticky: false }, null)).toBe(false);
  });

  it('enforces the core interval bounds (30 s .. 7 days) only in interval mode', () => {
    expect(intervalInvalid('interval', 29)).toBe(true);
    expect(intervalInvalid('interval', 30)).toBe(false);
    expect(intervalInvalid('interval', 7 * 24 * 3600)).toBe(false);
    expect(intervalInvalid('interval', 7 * 24 * 3600 + 1)).toBe(true);
    expect(intervalInvalid('interval', Number.NaN)).toBe(true);
    expect(intervalInvalid('sticky', Number.NaN)).toBe(false);
  });

  it('counts duplicates and summarises a batch honestly', () => {
    expect(duplicateCount([st('1', { exit_unique: false }), st('2', { exit_unique: true }), st('3')])).toBe(1);
    const s = summarizeRotation([
      { ok: true, pending: false, unique: true, error: null },
      { ok: true, pending: false, unique: false, error: null },
      { ok: false, pending: false, unique: false, error: 'could not obtain a unique exit IP' },
      { ok: false, pending: true, unique: null, error: null },
    ]);
    expect(s).toEqual({ ok: 2, failed: 1, pending: 1, duplicate: 1, firstError: 'could not obtain a unique exit IP' });
  });

  it('exit uniqueness and change time propagate through status deltas', () => {
    const a = st('1', { exit_unique: true });
    const b = st('1', { exit_unique: false });
    expect(statusEqual(a, b)).toBe(false);
    expect(statusEqual(a, st('1', { exit_unique: true, ip_changed_at: 5 }))).toBe(false);
    const next = mergeStatuses({ '1': a }, { '1': cfg('1') }, [b]);
    expect(next['1']!.exit_unique).toBe(false);
  });
});

describe('pool export', () => {
  const a = cfg('1', { name: 'b', listen_port: 9051 });
  const b = cfg('2', { name: 'a', listen_port: 9050 });
  const http = cfg('3', { listen_port: 9052, protocol: 'http_connect' });

  it('writes one socks5 URL per endpoint, ordered by port', () => {
    expect(poolText([a, b], 'url')).toBe('socks5://127.0.0.1:9050\nsocks5://127.0.0.1:9051\n');
  });
  it('writes host:port lines and http URLs for HTTP CONNECT endpoints', () => {
    expect(poolText([a, b], 'hostport')).toBe('127.0.0.1:9050\n127.0.0.1:9051\n');
    expect(poolLine(http, 'url')).toBe('http://127.0.0.1:9052');
  });
  it('connects wildcard binds via loopback and brackets IPv6', () => {
    expect(connectHost('0.0.0.0')).toBe('127.0.0.1');
    expect(connectHost('::')).toBe('[::1]');
    expect(connectHost('::1')).toBe('[::1]');
    expect(poolLine(cfg('4', { listen_ip: '::1', listen_port: 9060 }), 'hostport')).toBe('[::1]:9060');
  });
  it('is empty for no endpoints and counts endpoints needing credentials', () => {
    expect(poolText([], 'url')).toBe('');
    expect(needsAuth([a, cfg('5', { auth: { username: 'u', secret_ref: 'r' } })])).toBe(1);
  });
});
