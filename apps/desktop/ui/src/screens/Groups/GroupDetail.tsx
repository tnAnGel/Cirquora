import { memo, useMemo, useState } from 'react';
import { ExternalLink, FileText, MoreHorizontal, Pencil, Play, Plus, RefreshCw, Square, Trash2, Unlink } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { Country, GroupConfig, ProxyConfig } from '@/api/types';
import { useUpdateProxies } from '@/api/hooks';
import { Badge, Button, CountryBadge, DropdownMenu, EmptyState, IconButton, StatusDot, Tooltip } from '@/components/ui';
import type { MenuEntry } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { toast } from '@/store/toastStore';
import { useProxyActions } from '@/lib/useProxyActions';
import { assignToGroup } from '@/lib/groups';
import type { GroupSummary } from '@/lib/groups';
import { overrideKinds } from '@/lib/geo';
import { formatEndpoint } from '@/lib/format';
import { PoolExportDialog } from '@/screens/Proxies/PoolExportDialog';
import { canStart, canStop, isTransitional, stateTone } from '@/lib/status';
import { GroupConfigForm } from './GroupConfigForm';
import { AddEndpointsDialog } from './GroupDialogs';
import { hasInherited, inheritedFrom } from './inherit';

type Actions = ReturnType<typeof useProxyActions>;

const EndpointRow = memo(function EndpointRow({
  config,
  groups,
  actions,
  onMove,
  inGroup,
  group,
}: {
  group?: GroupConfig;
  config: ProxyConfig;
  groups: GroupConfig[];
  actions: Actions;
  onMove: (id: string, target: string | null) => void;
  inGroup: boolean;
}) {
  const { t } = useTranslation();
  const status = useProxyStore((s) => s.statuses[config.id]);
  const state = status?.state ?? 'stopped';
  const kinds = overrideKinds(config);
  const country = status?.exit?.country;
  const inh = group ? inheritedFrom(config, group) : null;
  const inhParts: string[] = [];
  if (inh && hasInherited(inh)) {
    if (inh.geo) inhParts.push(t('groups.inheritsGeo'));
    if (inh.rotation) inhParts.push(inh.rotation.sticky ? t('groups.inheritsSticky') : t('groups.inheritsEvery', { secs: inh.rotation.interval_secs }));
    if (inh.recovery) inhParts.push(t('groups.inheritsRecovery'));
  }

  const entries: MenuEntry[] = [
    { kind: 'label', label: t('groups.move') },
    ...groups.map((g) => ({ label: g.name, disabled: g.id === config.group, onSelect: () => onMove(config.id, g.id) })),
    ...(inGroup ? [{ kind: 'separator' as const }, { label: t('groups.removeFrom'), icon: <Unlink size={13} />, onSelect: () => onMove(config.id, null) }] : []),
  ];

  return (
    <li className="flex min-h-10 items-center gap-3 px-4 py-1 hover:bg-hover active:bg-pressed">
      <Tooltip label={t(`health.${state}`)}>
        <span className="inline-flex"><StatusDot tone={stateTone(state)} pulse={isTransitional(state)} /><span className="sr-only">{t(`health.${state}`)}</span></span>
      </Tooltip>
      <span className="min-w-0 flex-1">
        <span className="block truncate">{config.name}</span>
        {inhParts.length > 0 && <span className="line-clamp-2 text-xs text-fg-subtle" title={`${t('groups.inherits')}: ${inhParts.join(', ')}`}>{t('groups.inherits')}: {inhParts.join(' · ')}</span>}
      </span>
      {kinds.length > 0 && (
        <Tooltip label={t('groups.overrideHint', { what: kinds.map((k) => t(k === 'geo' ? 'groups.overrideGeo' : 'groups.overrideRecovery')).join(', ') })}>
          <span><Badge tone="info">{t('groups.override')}</Badge></span>
        </Tooltip>
      )}
      <span className="mono hidden w-[130px] shrink-0 text-sm text-fg-muted sm:block">{formatEndpoint(config.listen_ip, config.listen_port)}</span>
      <span className="w-[30px] shrink-0">{country ? <CountryBadge code={country} /> : <span className="mono text-fg-subtle">–</span>}</span>
      <div className="flex shrink-0 items-center">
        {canStart(state) ? (
          <IconButton label={`${t('proxies.start')}: ${config.name}`} icon={<Play size={13} />} tone="accent" onClick={() => void actions.start([config.id])} />
        ) : (
          <IconButton label={`${t('proxies.stop')}: ${config.name}`} icon={<Square size={12} />} disabled={!canStop(state)} onClick={() => actions.stop([config.id])} />
        )}
        <DropdownMenu entries={entries} trigger={<IconButton label={`${t('common.more')}: ${config.name}`} icon={<MoreHorizontal size={14} />} />} />
      </div>
    </li>
  );
});

export function GroupDetail({
  group,
  summary,
  groups,
  countries,
  onRename,
  onDelete,
}: {
  group: GroupConfig;
  summary: GroupSummary;
  groups: GroupConfig[];
  countries: Country[] | undefined;
  onRename: () => void;
  onDelete: () => void;
}) {
  const { t } = useTranslation();
  const order = useProxyStore((s) => s.order);
  const configs = useProxyStore((s) => s.configs);
  const actions = useProxyActions();
  const update = useUpdateProxies();
  const setScreen = useUiStore((s) => s.setScreen);
  const setFilters = useUiStore((s) => s.setFilters);
  const [adding, setAdding] = useState(false);
  const [exporting, setExporting] = useState(false);
  const setNewBatchOpen = useUiStore((s) => s.setNewBatchOpen);

  const all = useMemo(() => order.map((id) => configs[id]).filter((c): c is ProxyConfig => !!c), [order, configs]);
  const members = useMemo(
    () => all.filter((c) => c.group === group.id).sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true })),
    [all, group.id],
  );
  const overrides = useMemo(
    () => ({ geo: members.filter((c) => c.overrides.geo).length, recovery: members.filter((c) => c.overrides.recovery).length }),
    [members],
  );

  const move = async (id: string, target: string | null) => {
    const res = await update.mutateAsync(assignToGroup(all, [id], target));
    if (res.failed.length) toast.error(t('groups.assignFailed', { count: 1 }), res.failed[0]!.error.message);
  };
  const ids = members.map((m) => m.id);

  return (
    <div className="flex h-full min-w-0 flex-1 flex-col overflow-y-auto">
      <header className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
        <div className="min-w-[240px] flex-1">
          <h2 className="truncate text-xl font-semibold tracking-tight">{group.name}</h2>
          <p className="tnum text-sm text-fg-muted">{t('groups.summary', { total: summary.total, running: summary.running, problem: summary.problem })}</p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <Button size="sm" disabled={ids.length === 0} onClick={() => void actions.start(ids)}><Play size={12} aria-hidden /> {t('groups.startGroup')}</Button>
          <Button size="sm" disabled={ids.length === 0} onClick={() => actions.stop(ids, { confirm: true })}><Square size={11} aria-hidden /> {t('groups.stopGroup')}</Button>
          <Tooltip label={t('groups.newIpGroup')}>
            <Button size="sm" disabled={ids.length === 0} onClick={() => void actions.rotate(ids)}><RefreshCw size={12} aria-hidden /> {t('groups.newIp')}</Button>
          </Tooltip>
          <Tooltip label={t('groups.exportPoolHint')}>
            <Button size="sm" disabled={ids.length === 0} onClick={() => setExporting(true)}><FileText size={12} aria-hidden /> {t('groups.exportPool')}</Button>
          </Tooltip>
          <IconButton
            label={t('groups.viewInProxies')}
            icon={<ExternalLink size={14} />}
            onClick={() => {
              setFilters({ group: group.id, status: 'all', search: '', country: '' });
              setScreen('proxies');
            }}
          />
          <IconButton label={t('groups.rename')} icon={<Pencil size={14} />} onClick={onRename} />
          <IconButton label={t('groups.delete')} icon={<Trash2 size={14} />} tone="danger" onClick={onDelete} />
        </div>
      </header>

      <section aria-label={t('groups.endpoints')}>
        <div className="flex flex-wrap items-center justify-between gap-2 border-y border-line bg-surface px-4 py-1.5">
          <h3 className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('groups.endpoints')}</h3>
          <div className="flex items-center gap-1.5">
            <Tooltip label={t('groups.addNHint')}>
              <Button size="sm" onClick={() => { setFilters({ group: group.id, status: 'all', search: '', country: '' }); setScreen('proxies'); setNewBatchOpen(true); }}><Plus size={12} aria-hidden /> {t('groups.addN')}</Button>
            </Tooltip>
            <Button size="sm" onClick={() => setAdding(true)}><Plus size={12} aria-hidden /> {t('groups.add')}</Button>
          </div>
        </div>
        {members.length === 0 ? (
          <EmptyState title={t('groups.noMembers.title')} body={t('groups.noMembers.body')} action={<Button onClick={() => setAdding(true)}><Plus size={13} aria-hidden /> {t('groups.add')}</Button>} />
        ) : (
          <ul className="divide-y divide-line">
            {members.map((c) => (
              <EndpointRow key={c.id} config={c} group={group} groups={groups} actions={actions} onMove={(id, g) => void move(id, g)} inGroup />
            ))}
          </ul>
        )}
      </section>

      <GroupConfigForm key={`${group.id}:${JSON.stringify(group.defaults)}`} group={group} countries={countries} overrides={overrides} />

      {exporting && <PoolExportDialog ids={ids} onClose={() => setExporting(false)} />}
      {adding && <AddEndpointsDialog group={group} groups={groups} configs={all} onClose={() => setAdding(false)} />}
    </div>
  );
}

/** Read-only view of endpoints that belong to no group, with per-row "move to group". */
export function UngroupedDetail({ groups, summary }: { groups: GroupConfig[]; summary: GroupSummary }) {
  const { t } = useTranslation();
  const order = useProxyStore((s) => s.order);
  const configs = useProxyStore((s) => s.configs);
  const actions = useProxyActions();
  const update = useUpdateProxies();
  const all = useMemo(() => order.map((id) => configs[id]).filter((c): c is ProxyConfig => !!c), [order, configs]);
  const members = useMemo(() => all.filter((c) => !c.group || !groups.some((g) => g.id === c.group)), [all, groups]);
  const move = async (id: string, target: string | null) => {
    const res = await update.mutateAsync(assignToGroup(all, [id], target));
    if (res.failed.length) toast.error(t('groups.assignFailed', { count: 1 }), res.failed[0]!.error.message);
  };
  return (
    <div className="flex h-full min-w-0 flex-1 flex-col overflow-y-auto">
      <header className="px-4 py-3">
        <h2 className="text-xl font-semibold tracking-tight">{t('groups.ungrouped')}</h2>
        <p className="tnum text-sm text-fg-muted">{t('groups.summary', { total: summary.total, running: summary.running, problem: summary.problem })}</p>
        <p className="mt-1 text-xs text-fg-subtle">{t('groups.ungroupedHint')}</p>
      </header>
      <section aria-label={t('groups.endpoints')} className="border-t border-line">
        {members.length === 0 ? (
          <EmptyState title={t('groups.ungroupedEmpty')} />
        ) : (
          <ul className="divide-y divide-line">
            {members.map((c) => (
              <EndpointRow key={c.id} config={c} groups={groups} actions={actions} onMove={(id, g) => void move(id, g)} inGroup={false} />
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
