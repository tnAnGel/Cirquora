import { useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { Shuffle } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useQueryClient } from '@tanstack/react-query';
import { api } from '@/api/client';
import { qk, useGroups, useSettings } from '@/api/hooks';
import type { GeoPolicy, GroupConfig, Protocol, ProxyConfig, RotationPolicy } from '@/api/types';
import { withAutoRecover } from '@/lib/geo';
import { Button, Field, Input, NumberInput, Segmented, Select } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { toast } from '@/store/toastStore';
import { BATCH_DEFAULT_PREFIX, BATCH_MAX, batchNames, batchRoom, planPorts, runBatch, validateCount, validatePrefix } from '@/lib/batch';
import type { BatchResult } from '@/lib/batch';
import { groupNameTaken } from '@/lib/groups';
import { validateName } from '@/lib/validation';
import type { ValidationKey } from '@/lib/validation';

type GroupMode = 'none' | 'existing' | 'new';

/** Settings shared with the single-proxy form and applied to every created endpoint. */
export interface BatchShared {
  protocol: Protocol;
  geo: GeoPolicy | null;
  autoStart: boolean;
  uniqueExit: boolean;
  autoRecover: boolean;
  rotation: RotationPolicy | null;
  geoInvalid: boolean;
  rotationInvalid: boolean;
}

type Phase = { kind: 'form' } | { kind: 'running'; done: number; total: number; stopping: boolean } | { kind: 'result'; result: BatchResult; busy: boolean };

/** "Create a group of N proxies": form fields, sequential creation with progress/cancel, honest partial-failure result. */
export function useBatchCreate({ active, defaultGroup, onClose }: { active: boolean; defaultGroup: string | null; onClose: () => void }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const groupsQ = useGroups();
  const settingsQ = useSettings();
  const configs = useProxyStore((s) => s.configs);
  const existingCount = useProxyStore((s) => s.order.length);

  const [count, setCount] = useState(10);
  const [prefix, setPrefix] = useState(BATCH_DEFAULT_PREFIX);
  const [startPort, setStartPort] = useState('');
  const [groupMode, setGroupMode] = useState<GroupMode>(defaultGroup ? 'existing' : 'none');
  const [groupId, setGroupId] = useState<string>(defaultGroup ?? '');
  const [groupName, setGroupName] = useState('');
  const groupNameTouched = useRef(false);
  const [submitted, setSubmitted] = useState(false);
  const [suggesting, setSuggesting] = useState(false);
  const [phase, setPhase] = useState<Phase>({ kind: 'form' });
  const abort = useRef<AbortController | null>(null);

  const groups = useMemo(() => groupsQ.data ?? [], [groupsQ.data]);
  const room = batchRoom(settingsQ.data?.limits?.max_endpoints, existingCount);

  useEffect(() => {
    if (!active || startPort) return;
    let live = true;
    api.suggestPort().then((p) => live && setStartPort((s) => s || String(p))).catch(() => {});
    return () => {
      live = false;
    };
  }, [active, startPort]);

  useEffect(() => {
    if (!groupId && groups.length && groupMode === 'existing') setGroupId(groups[0]!.id);
  }, [groups, groupId, groupMode]);

  const known = useMemo(() => Object.values(configs), [configs]);
  const countErr = validateCount(count, room);
  const nForPlan = countErr ? 1 : count;
  const plan = useMemo(() => planPorts(startPort, nForPlan, known), [startPort, nForPlan, known]);
  const prefixErr = validatePrefix(prefix, Number.isInteger(count) && count > 0 ? count : 1);
  const effGroupName = groupNameTouched.current ? groupName : prefix.trim();
  const groupNameErr =
    groupMode === 'new' ? (validateName(effGroupName) ?? (groupNameTaken(effGroupName, groups) ? 'groupNameTaken' : null)) : null;
  const groupPickErr = groupMode === 'existing' && !groupId;
  const invalid = !!countErr || !!prefixErr || !!plan.error || !!groupNameErr || groupPickErr;
  const show = <T,>(e: T | null): T | null => (submitted ? e : null);
  const vmsg = (k: ValidationKey | null) => (k ? t(`validation.${k}`) : null);

  const suggest = async () => {
    setSuggesting(true);
    try {
      setStartPort(String(await api.suggestPort()));
    } catch (e) {
      toast.error(t('dialog.saveFailed'), (e as { message?: string }).message);
    } finally {
      setSuggesting(false);
    }
  };

  const refresh = () =>
    Promise.all([qc.invalidateQueries({ queryKey: qk.proxies }), qc.invalidateQueries({ queryKey: qk.groups }), qc.invalidateQueries({ queryKey: qk.overview })]);

  const finish = async (ids: string[]) => {
    await refresh();
    useUiStore.getState().setSelection(ids, ids.length === 1 ? ids[0]! : null);
  };

  const start = async (s: BatchShared) => {
    setSubmitted(true);
    if (invalid || s.geoInvalid || s.rotationInvalid) return;
    const names = batchNames(prefix, count);
    const items: ProxyConfig[] = plan.ports.map((port, i) => ({
      id: crypto.randomUUID(),
      name: names[i]!,
      group: groupMode === 'existing' ? groupId : null,
      listen_ip: '127.0.0.1',
      listen_port: port,
      protocol: s.protocol,
      overrides: { geo: s.geo, recovery: withAutoRecover(null, groupMode === 'existing' ? (groups.find((g) => g.id === groupId) ?? null) : null, s.autoRecover) },
      allow_external: false,
      auth: null,
      auto_start: s.autoStart,
      unique_exit: s.uniqueExit,
      rotation: s.rotation,
    }));
    const newGroup: GroupConfig | null = groupMode === 'new' ? { id: crypto.randomUUID(), name: effGroupName.trim(), defaults: {} } : null;
    const ac = new AbortController();
    abort.current = ac;
    setPhase({ kind: 'running', done: 0, total: items.length, stopping: false });
    const result = await runBatch(
      items,
      { createProxy: api.createProxy, upsertGroup: api.upsertGroup },
      { signal: ac.signal, newGroup, onProgress: (done, total) => setPhase((p) => (p.kind === 'running' ? { ...p, done, total } : p)) },
    );
    abort.current = null;
    if (result.created.length === result.total && !result.failure && !result.cancelled) {
      await finish(result.created);
      toast.success(t('dialog.batch.createdAll', { count: result.created.length }));
      onClose();
      return;
    }
    await refresh();
    setPhase({ kind: 'result', result, busy: false });
  };

  const stop = () => {
    abort.current?.abort();
    setPhase((p) => (p.kind === 'running' ? { ...p, stopping: true } : p));
  };

  const keep = async () => {
    if (phase.kind !== 'result') return;
    await finish(phase.result.created);
    onClose();
  };

  const deleteCreated = async () => {
    if (phase.kind !== 'result') return;
    const { result } = phase;
    setPhase({ kind: 'result', result, busy: true });
    try {
      if (result.created.length) await api.deleteProxies(result.created);
      if (result.newGroup) await api.deleteGroup(result.newGroup.id).catch(() => {});
      await refresh();
      toast.success(t('dialog.batch.deleted', { count: result.created.length }));
      onClose();
    } catch (e) {
      toast.error(t('dialog.batch.deleteFailed'), (e as { message?: string }).message);
      setPhase({ kind: 'result', result, busy: false });
    }
  };

  const rangeText = plan.ports.length
    ? `${t('dialog.batch.range', { from: plan.ports[0], to: plan.ports[plan.ports.length - 1] })}${plan.skipped ? ` · ${t('dialog.batch.skipped', { count: plan.skipped })}` : ''}`
    : null;
  const portErr = show(plan.error);

  const fields: ReactNode = (
    <div className="flex flex-col gap-3.5">
      <div className="grid grid-cols-[160px_1fr] items-start gap-3 max-sm:grid-cols-1">
        <Field
          label={t('dialog.batch.count')}
          error={show(countErr) ? t(countErr === 'countLimit' ? 'dialog.batch.countLimit' : 'dialog.batch.countInvalid', { max: BATCH_MAX, room }) : null}
          hint={t('dialog.batch.countHint', { max: BATCH_MAX, room })}
        >
          {(p) => <NumberInput {...p} value={count} onChange={setCount} className="w-full" />}
        </Field>
        <Field
          label={t('dialog.batch.prefix')}
          error={vmsg(show(prefixErr))}
          hint={t('dialog.batch.prefixHint', { first: `${prefix.trim()} 1`, second: `${prefix.trim()} 2` })}
        >
          {(p) => <Input {...p} autoFocus value={prefix} maxLength={60} onChange={(e) => setPrefix(e.target.value)} />}
        </Field>
      </div>
      <Field
        label={t('dialog.batch.startPort')}
        error={portErr ? (portErr === 'portsOverflow' ? t('dialog.batch.portsOverflow') : vmsg(portErr)) : null}
        hint={!portErr && rangeText ? rangeText : undefined}
      >
        {(p) => (
          <div className="flex gap-1.5">
            <Input {...p} mono inputMode="numeric" className="shrink-0" style={{ width: 88 }} value={startPort} onChange={(e) => setStartPort(e.target.value.replace(/\D/g, '').slice(0, 5))} />
            <Button loading={suggesting} onClick={() => void suggest()} className="shrink-0">
              <Shuffle size={13} aria-hidden /> {t('dialog.suggestPort')}
            </Button>
          </div>
        )}
      </Field>
      <div className="flex flex-col gap-1.5">
        <span className="text-sm font-medium text-fg-muted">{t('dialog.batch.groupLabel')}</span>
        <Segmented<GroupMode>
          fullWidth
          label={t('dialog.batch.groupLabel')}
          value={groupMode}
          onChange={setGroupMode}
          options={[
            { value: 'none', label: t('dialog.batch.groupNone') },
            { value: 'existing', label: t('dialog.batch.groupExisting') },
            { value: 'new', label: t('dialog.batch.groupNew') },
          ]}
        />
        {groupMode === 'existing' &&
          (groups.length ? (
            <Select label={t('dialog.batch.groupPick')} className="w-full" value={groupId} onChange={setGroupId} options={groups.map((g) => ({ value: g.id, label: g.name, text: g.name }))} />
          ) : (
            <p className="text-xs text-fg-subtle">{t('groups.empty.title')}</p>
          ))}
        {groupMode === 'new' && (
          <Field label={t('dialog.batch.groupName')} error={vmsg(show(groupNameErr))}>
            {(p) => (
              <Input
                {...p}
                value={effGroupName}
                maxLength={60}
                onChange={(e) => {
                  groupNameTouched.current = true;
                  setGroupName(e.target.value);
                }}
              />
            )}
          </Field>
        )}
      </div>
      <p className="text-xs text-fg-subtle">{t('dialog.batch.loopbackNote')}</p>
    </div>
  );

  let progress: ReactNode = null;
  if (phase.kind === 'running') {
    const pct = phase.total ? Math.round((phase.done / phase.total) * 100) : 0;
    progress = (
      <div className="flex flex-col gap-3 py-2" role="status">
        <div className="tnum text-base">{t('dialog.batch.progress', { done: phase.done, total: phase.total })}</div>
        <div role="progressbar" aria-valuemin={0} aria-valuemax={phase.total} aria-valuenow={phase.done} aria-label={t('dialog.batch.progress', { done: phase.done, total: phase.total })} className="h-1.5 overflow-hidden rounded-full bg-surface-2">
          <div className="h-full bg-accent transition-[width]" style={{ width: `${pct}%` }} />
        </div>
        {phase.stopping && <p className="text-xs text-fg-subtle">{t('dialog.batch.stopping')}</p>}
      </div>
    );
  } else if (phase.kind === 'result') {
    const r = phase.result;
    const reason = r.failure
      ? r.failure.index < 0
        ? t('dialog.batch.groupFailed', { name: r.failure.name, reason: r.failure.error })
        : t('dialog.batch.failedAt', { name: r.failure.name, reason: r.failure.error })
      : t('dialog.batch.cancelled', { remaining: r.total - r.created.length });
    progress = (
      <div role="alert" className="flex flex-col gap-1.5 rounded-md bg-warn-soft px-3 py-2.5 text-sm">
        <div className="font-medium">{t('dialog.batch.partial', { done: r.created.length, total: r.total })}</div>
        <div className="selectable text-fg-muted">{reason}</div>
      </div>
    );
  }

  const footer: ReactNode =
    phase.kind === 'running' ? (
      <Button onClick={stop} disabled={phase.stopping}>{t('dialog.batch.stop')}</Button>
    ) : phase.kind === 'result' ? (
      <>
        {phase.result.created.length > 0 && (
          <Button variant="danger" loading={phase.busy} onClick={() => void deleteCreated()}>{t('dialog.batch.deleteCreated')}</Button>
        )}
        <Button variant="primary" disabled={phase.busy} onClick={() => void (phase.result.created.length ? keep() : onClose())}>
          {phase.result.created.length ? t('dialog.batch.keep') : t('common.close')}
        </Button>
      </>
    ) : null;

  return { fields, progress, footer, phase: phase.kind, start, stop, count, submitLabel: t('dialog.batch.create', { count: Number.isInteger(count) && count > 0 ? count : '…' }) };
}
