import { describe, expect, it } from 'vitest';
import { assignToGroup, groupNameTaken, groupTone, summarizeGroups } from '@/lib/groups';
import { cfg, st } from './fixtures';

const groups = [
  { id: 'g1', name: 'Dev', defaults: {} },
  { id: 'g2', name: 'Privacy', defaults: {} },
];

describe('group summaries', () => {
  const configs = { a: cfg('1', { group: 'g1' }), b: cfg('2', { group: 'g1' }), c: cfg('3', { group: 'g2' }), d: cfg('4') };
  const statuses = { a: st('a'), b: st('b', { state: 'failed' }), c: st('c', { state: 'stopped' }), d: st('d') };
  const r = summarizeGroups(groups, ['a', 'b', 'c', 'd'], configs, statuses);

  it('counts running and problem endpoints per group, plus the ungrouped bucket', () => {
    expect(r.groups[0]).toMatchObject({ id: 'g1', total: 2, running: 1, problem: 1 });
    expect(r.groups[1]).toMatchObject({ id: 'g2', total: 1, running: 0, problem: 0 });
    expect(r.ungrouped).toMatchObject({ total: 1, running: 1 });
  });
  it('treats members of a deleted group as ungrouped', () => {
    const x = summarizeGroups([groups[1]!], ['a'], { a: cfg('1', { group: 'gone' }) }, { a: st('a') });
    expect(x.ungrouped.total).toBe(1);
  });
  it('derives a meaningful tone', () => {
    expect(groupTone(r.groups[0]!)).toBe('warn');
    expect(groupTone(r.groups[1]!)).toBe('idle');
    expect(groupTone({ id: 'x', name: 'x', total: 2, running: 2, problem: 0 })).toBe('ok');
  });
});

describe('group assignment and names', () => {
  it('only re-assigns proxies whose group changes; null ungroups', () => {
    const list = [cfg('1', { group: 'g1' }), cfg('2'), cfg('3', { group: 'g2' })];
    expect(assignToGroup(list, ['1', '2'], 'g1').map((c) => c.id)).toEqual(['2']);
    const out = assignToGroup(list, ['3'], null);
    expect(out[0]!.group).toBeNull();
    expect(list[2]!.group).toBe('g2');
  });
  it('detects duplicate names case-insensitively, except for the group being renamed', () => {
    expect(groupNameTaken(' dev ', groups)).toBe(true);
    expect(groupNameTaken('Dev', groups, 'g1')).toBe(false);
    expect(groupNameTaken('Other', groups)).toBe(false);
  });
});
