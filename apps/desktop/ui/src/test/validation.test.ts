import { describe, expect, it } from 'vitest';
import { findPortConflict, hasErrors, isIPv4, isIPv6, validateDraft, validateName, validatePort } from '@/lib/validation';
import type { ProxyDraft } from '@/lib/validation';
import { latencyTone, formatBytes, formatUptime, formatEndpoint } from '@/lib/format';
import { cfg } from './fixtures';

const draft = (o: Partial<ProxyDraft> = {}): ProxyDraft => ({
  name: 'Alpha', port: '9050', listenIp: '127.0.0.1', allowExternal: false, authUser: '', authSecret: '', externalAck: false, allow: [], exclude: [], ...o,
});

describe('validation mirrors the Rust core', () => {
  it('name rules', () => {
    expect(validateName('')).toBe('nameRequired');
    expect(validateName('   ')).toBe('nameRequired');
    expect(validateName('a'.repeat(65))).toBe('nameTooLong');
    expect(validateName('a\nb')).toBe('nameControl');
    expect(validateName('Dev – NL')).toBeNull();
  });
  it('port rules (1024-65535, no privileged)', () => {
    expect(validatePort('abc')).toBe('portInvalid');
    expect(validatePort('0')).toBe('portInvalid');
    expect(validatePort('70000')).toBe('portInvalid');
    expect(validatePort('80')).toBe('portPrivileged');
    expect(validatePort('1024')).toBeNull();
    expect(validatePort(65535)).toBeNull();
  });
  it('ip parsing', () => {
    expect(isIPv4('127.0.0.1')).toBe(true);
    expect(isIPv4('256.0.0.1')).toBe(false);
    expect(isIPv6('::1')).toBe(true);
    expect(isIPv6('fe80::1')).toBe(true);
    expect(isIPv6('zz::1')).toBe(false);
  });
  it('port conflict: same ip+port or any wildcard', () => {
    const others = [cfg('1', { listen_port: 9050, name: 'One' }), cfg('2', { listen_ip: '0.0.0.0', listen_port: 9060, name: 'Wild' })];
    expect(findPortConflict({ id: 'x', listen_ip: '127.0.0.1', listen_port: 9050 }, others)).toBe('One');
    expect(findPortConflict({ id: 'x', listen_ip: '127.0.0.2', listen_port: 9050 }, others)).toBeNull();
    expect(findPortConflict({ id: 'x', listen_ip: '127.0.0.1', listen_port: 9060 }, others)).toBe('Wild');
    expect(findPortConflict({ id: '1', listen_ip: '127.0.0.1', listen_port: 9050 }, others)).toBeNull(); // editing itself
  });
  it('a valid loopback draft has no errors', () => {
    expect(hasErrors(validateDraft(draft(), 'new', []))).toBe(false);
  });
  it('external access needs auth and an explicit acknowledgement', () => {
    const e = validateDraft(draft({ allowExternal: true, listenIp: '0.0.0.0' }), 'new', []);
    expect(e.auth).toBe('externalNeedsAuth');
    expect(e.ack).toBe('ackRequired');
    const ok = validateDraft(draft({ allowExternal: true, listenIp: '0.0.0.0', authUser: 'u', authSecret: 's', externalAck: true }), 'new', []);
    expect(hasErrors(ok)).toBe(false);
  });
  it('rejects a non-loopback address without opt-in and overlapping geo lists', () => {
    expect(validateDraft(draft({ listenIp: '10.0.0.1' }), 'n', []).listenIp).toBe('externalNeedsOptIn');
    expect(validateDraft(draft({ allow: ['NL'], exclude: ['NL'] }), 'n', []).geo).toBe('geoOverlap');
  });
  it('reports the conflicting proxy name', () => {
    const e = validateDraft(draft(), 'n', [cfg('1', { listen_port: 9050, name: 'One' })]);
    expect(e.port).toBe('portInUse');
    expect(e.portConflictWith).toBe('One');
  });
});

describe('format helpers', () => {
  it('latency tone is meaning-only', () => {
    expect(latencyTone(null)).toBe('none');
    expect(latencyTone(80)).toBe('good');
    expect(latencyTone(350)).toBe('good');
    expect(latencyTone(351)).toBe('fair');
    expect(latencyTone(800)).toBe('fair');
    expect(latencyTone(801)).toBe('poor');
    expect(latencyTone(1400)).toBe('poor');
  });
  it('formats bytes, uptime, endpoints', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatUptime(0)).toBe('–');
    expect(formatUptime(3700)).toBe('1h 1m');
    expect(formatEndpoint('::1', 9050)).toBe('[::1]:9050');
  });
});
