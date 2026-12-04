import { useEffect, useMemo, useState } from 'react';
import { Boxes, Plus } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useCountries, useDeleteGroup, useGroups } from '@/api/hooks';
import { Button, ContextMenu, EmptyState, ErrorState, IconButton, StatusDot, cn } from '@/components/ui';
import type { MenuEntry } from '@/components/ui';
import { askConfirm } from '@/store/confirmStore';
import { toast } from '@/store/toastStore';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { groupTone, summarizeGroups } from '@/lib/groups';
import type { GroupSummary } from '@/lib/groups';
import type { GroupConfig } from '@/api/types';
import { GroupDetail, UngroupedDetail } from './GroupDetail';
import { GroupNameDialog } from './GroupDialogs';

const UNGROUPED = '__ungrouped';

function Row({ s, selected, onSelect, entries }: { s: GroupSummary; selected: boolean; onSelect: () => void; entries?: MenuEntry[] }) {
  const { t } = useTranslation();
  const btn = (
    <button
      type="button"
      aria-current={selected ? 'true' : undefined}
      onClick={onSelect}
      className={cn('relative flex h-10 w-full items-center gap-2.5 px-3 text-left hover:bg-hover active:bg-pressed', selected && 'bg-selected hover:bg-selected')}
    >
      {selected && <span aria-hidden className="absolute top-2 bottom-2 left-0 w-[2px] rounded-full bg-accent" />}
      <StatusDot tone={groupTone(s)} />
      <span className="min-w-0 flex-1 truncate">{s.name}</span>
      {s.problem > 0 && <span aria-label={t('statusbar.problems', { count: s.problem })} className="mono rounded-full bg-danger-soft px-1.5 text-xs text-danger">{s.problem}</span>}
      <span className="tnum w-12 shrink-0 text-right text-sm text-fg-muted">{s.running}/{s.total}</span>
    </button>
  );
  return <li>{entries ? <ContextMenu entries={entries}>{btn}</ContextMenu> : btn}</li>;
}

export function GroupsScreen() {
  const { t } = useTranslation();
  const groupsQ = useGroups();
  const countriesQ = useCountries();
  const del = useDeleteGroup();
  const order = useProxyStore((s) => s.order);
  const configs = useProxyStore((s) => s.configs);
  const statuses = useProxyStore((s) => s.statuses);
  const selected = useUiStore((s) => s.groupSelection);
  const setSelected = useUiStore((s) => s.setGroupSelection);
  const [dialog, setDialog] = useState<{ editing: GroupConfig | null } | null>(null);

  const groups = useMemo(() => groupsQ.data ?? [], [groupsQ.data]);
  const sum = useMemo(() => summarizeGroups(groups, order, configs, statuses), [groups, order, configs, statuses]);

  // Keep the selection valid: first group by default; fall back when the selected one disappears.
  useEffect(() => {
    if (!groupsQ.data) return;
    if (selected === UNGROUPED) return;
    if (!selected || !groups.some((g) => g.id === selected)) setSelected(groups[0]?.id ?? null);
  }, [groupsQ.data, groups, selected, setSelected]);

  if (groupsQ.isError) return <ErrorState title={t('groups.loadFailed')} error={groupsQ.error} onRetry={() => void groupsQ.refetch()} />;

  const current = groups.find((g) => g.id === selected) ?? null;
  const countries = countriesQ.data;

  const remove = (g: GroupConfig) => {
    const members = sum.groups.find((x) => x.id === g.id)?.total ?? 0;
    askConfirm({
      title: t('groups.deleteTitle', { name: g.name }),
      body: members > 0 ? t('groups.deleteBodyMembers', { count: members }) : t('groups.deleteBody'),
      confirmLabel: t('common.delete'),
      destructive: true,
      run: async () => {
        try {
          await del.mutateAsync(g.id);
          toast.success(t('groups.deleted'));
        } catch (e) {
          toast.error(t('groups.deleteFailed'), (e as { message?: string }).message);
        }
      },
    });
  };

  const rowMenu = (g: GroupConfig): MenuEntry[] => [
    { label: t('groups.rename'), onSelect: () => setDialog({ editing: g }) },
    { label: t('groups.delete'), danger: true, onSelect: () => remove(g) },
  ];

  return (
    <div className="flex h-full min-h-0">
      <div className="flex w-[236px] shrink-0 flex-col max-[800px]:w-[200px] border-r border-line bg-surface">
        <div className="flex h-10 shrink-0 items-center justify-between gap-2 border-b border-line pr-2 pl-3">
          <span className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('groups.count', { count: groups.length })}</span>
          <IconButton label={t('groups.new')} icon={<Plus size={15} />} onClick={() => setDialog({ editing: null })} />
        </div>
        {groupsQ.isLoading ? (
          <div aria-busy className="flex flex-col">{Array.from({ length: 4 }, (_, i) => <div key={i} className="flex h-10 items-center border-b border-line px-3"><span className="cq-pulse h-2.5 w-28 rounded-sm bg-surface-2" /></div>)}</div>
        ) : (
          <nav aria-label={t('groups.list')} className="min-h-0 flex-1 overflow-y-auto">
            <ul className="divide-y divide-line">
              {groups.map((g) => (
                <Row key={g.id} s={sum.groups.find((x) => x.id === g.id)!} selected={selected === g.id} onSelect={() => setSelected(g.id)} entries={rowMenu(g)} />
              ))}
              <Row s={{ ...sum.ungrouped, name: t('groups.ungrouped') }} selected={selected === UNGROUPED} onSelect={() => setSelected(UNGROUPED)} />
            </ul>
          </nav>
        )}
      </div>

      {groupsQ.isLoading ? null : current ? (
        <GroupDetail
          key={current.id}
          group={current}
          summary={sum.groups.find((x) => x.id === current.id)!}
          groups={groups}
          countries={countries}
          onRename={() => setDialog({ editing: current })}
          onDelete={() => remove(current)}
        />
      ) : selected === UNGROUPED ? (
        <UngroupedDetail groups={groups} summary={sum.ungrouped} />
      ) : (
        <div className="flex flex-1 items-center justify-center">
          <EmptyState
            icon={<Boxes size={26} aria-hidden />}
            title={t('groups.empty.title')}
            body={t('groups.empty.body')}
            action={<Button variant="primary" onClick={() => setDialog({ editing: null })}><Plus size={13} aria-hidden /> {t('groups.empty.cta')}</Button>}
          />
        </div>
      )}

      {dialog && (
        <GroupNameDialog
          editing={dialog.editing}
          groups={groups}
          onClose={() => setDialog(null)}
          onDone={(g) => {
            setDialog(null);
            setSelected(g.id);
          }}
        />
      )}
    </div>
  );
}
