import { useEffect, useMemo, useRef, useState } from 'react';
import { Play, SearchX } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useEngine, useEngineActions, useGroups, useProxiesQuery } from '@/api/hooks';
import { Button, EmptyState, ErrorState, Progress } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { toast } from '@/store/toastStore';
import { useProxyActions } from '@/lib/useProxyActions';
import { useEngineView } from '@/lib/useLiveStatus';
import { isEditable } from '@/lib/useGlobalShortcuts';
import type { ProxyConfig } from '@/api/types';
import { useProxyRows } from './useProxyRows';
import { ProxyToolbar } from './ProxyToolbar';
import { ProxyTable } from './ProxyTable';
import type { TableActions } from './ProxyTable';
import { MultiInspector, ProxyInspector } from './ProxyInspector';
import { ProxyDialog } from './ProxyDialog';
import { PoolExportDialog } from './PoolExportDialog';
import { FirstRun } from './FirstRun';
import { HowToStrip } from './HowToStrip';

function EngineBanner() {
  const { t } = useTranslation();
  const engine = useEngineView();
  const engineQ = useEngine();
  const { start } = useEngineActions();
  if (engine.ready || engine.state === 'loading') return null;
  const msg =
    engine.state === 'failed'
      ? t('proxies.engineFailed', { reason: engine.error ?? '' })
      : engine.state === 'bootstrapping'
        ? t('proxies.engineBoot')
        : engine.state === 'unavailable'
          ? t('app.noBackendHint')
          : t('proxies.engineStopped');
  const canStart = engine.state === 'stopped' || engine.state === 'failed';
  const boot = engineQ.data?.state === 'bootstrapping' ? engineQ.data : null;
  return (
    <div role="status" className="flex items-center gap-3 border-b border-line bg-warn-soft px-3 py-1.5 text-sm">
      <span className="min-w-0 flex-1 truncate text-fg" title={msg}>
        {msg}
        {boot ? ` ${boot.percent}%` : ''}
      </span>
      {boot && <Progress value={boot.percent} label={t('engine.bootstrapping', { percent: boot.percent })} className="max-w-40 shrink-0" />}
      {canStart && (
        <Button size="sm" variant="primary" loading={start.isPending} onClick={() => start.mutate(undefined, { onError: (e) => toast.error(t('engine.startFailed'), e.message) })}>
          <Play size={12} aria-hidden /> {t('engine.start')}
        </Button>
      )}
    </div>
  );
}

function Skeleton() {
  return (
    <div aria-busy className="flex flex-col">
      {Array.from({ length: 8 }, (_, i) => (
        <div key={i} className="flex h-9 items-center gap-4 border-b border-line px-4">
          <span className="cq-pulse h-2 w-2 rounded-full bg-idle" />
          <span className="cq-pulse h-2.5 w-28 rounded-sm bg-surface-2" />
          <span className="cq-pulse h-2.5 w-20 rounded-sm bg-surface-2" />
          <span className="cq-pulse ml-auto h-2.5 w-14 rounded-sm bg-surface-2" />
        </div>
      ))}
    </div>
  );
}

export function ProxiesScreen() {
  const { t } = useTranslation();
  const query = useProxiesQuery();
  const loaded = useProxyStore((s) => s.loaded);
  const { all, rows, groupName, groups, countries } = useProxyRows();
  const proxyActions = useProxyActions();
  const selectedCount = useUiStore((s) => Object.keys(s.selected).length);
  const activeId = useUiStore((s) => s.activeId);
  const clearSelection = useUiStore((s) => s.clearSelection);
  const clearFilters = useUiStore((s) => s.clearFilters);
  const newProxyOpen = useUiStore((s) => s.newProxyOpen);
  const setNewProxyOpen = useUiStore((s) => s.setNewProxyOpen);
  const groupFilter = useUiStore((s) => s.filters.group);
  const poolExport = useUiStore((s) => s.poolExport);
  const setPoolExport = useUiStore((s) => s.setPoolExport);

  const newBatchOpen = useUiStore((s) => s.newBatchOpen);
  const setNewBatchOpen = useUiStore((s) => s.setNewBatchOpen);
  const [dialog, setDialog] = useState<{ editing: ProxyConfig | null; multiple?: boolean } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const rowsRef = useRef(rows);
  useEffect(() => {
    rowsRef.current = rows;
  }, [rows]);

  useEffect(() => {
    if (newProxyOpen) {
      setDialog({ editing: null });
      setNewProxyOpen(false);
    }
  }, [newProxyOpen, setNewProxyOpen]);

  useEffect(() => {
    if (newBatchOpen) {
      setDialog({ editing: null, multiple: true });
      setNewBatchOpen(false);
    }
  }, [newBatchOpen, setNewBatchOpen]);

  // Screen-level shortcuts: "/" focuses search, Escape closes the inspector.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === '/' && !isEditable(e.target) && !e.metaKey && !e.ctrlKey) {
        e.preventDefault();
        searchRef.current?.focus();
      } else if (e.key === 'Escape' && !isEditable(e.target) && !document.querySelector('[role="dialog"],[role="menu"]')) {
        if (useUiStore.getState().activeId || selectedCount > 0) clearSelection();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [clearSelection, selectedCount]);

  // A persisted group filter can outlive its group: drop it so the table is not silently empty.
  const groupsData = useGroups().data;
  useEffect(() => {
    if (!groupsData || !groupFilter || groupFilter === '__none') return;
    if (!groupsData.some((g) => g.id === groupFilter)) useUiStore.getState().setFilters({ group: '' });
  }, [groupsData, groupFilter]);

  // Drop selection entries that no longer exist (deleted elsewhere).
  const order = useProxyStore((s) => s.order);
  useEffect(() => {
    const ui = useUiStore.getState();
    const known = new Set(order);
    const keep = Object.keys(ui.selected).filter((i) => known.has(i));
    if (keep.length !== Object.keys(ui.selected).length || (ui.activeId && !known.has(ui.activeId))) {
      ui.setSelection(keep, ui.activeId && known.has(ui.activeId) ? ui.activeId : null);
    }
  }, [order]);

  const actions = useMemo<TableActions>(
    () => ({
      start: (ids) => void proxyActions.start(ids),
      stop: (ids, o) => proxyActions.stop(ids, o),
      restart: (ids) => void proxyActions.restart(ids),
      rotate: (ids) => void proxyActions.rotate(ids),
      exportPool: setPoolExport,
      remove: proxyActions.remove,
      edit: (id) => setDialog({ editing: useProxyStore.getState().configs[id] ?? null }),
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [proxyActions.start, proxyActions.stop, proxyActions.restart, proxyActions.rotate, proxyActions.remove, setPoolExport],
  );

  const selectedIds = () => Object.keys(useUiStore.getState().selected);
  const bulk = {
    start: () => void proxyActions.start(selectedIds()),
    stop: () => proxyActions.stop(selectedIds(), { confirm: selectedIds().length > 1 }),
    restart: () => void proxyActions.restart(selectedIds()),
    rotate: () => void proxyActions.rotate(selectedIds()),
    rotateAll: () => void proxyActions.rotate('all'),
    exportPool: () => setPoolExport(selectedIds().length > 0 ? 'selected' : 'all'),
    remove: () => proxyActions.remove(selectedIds()),
    startAll: () => void proxyActions.startAll(),
    stopAll: () => proxyActions.stopAll(),
  };

  let body;
  if (query.isError && !loaded) {
    body = <ErrorState title={t('proxies.loadFailed')} error={query.error as never} onRetry={() => void query.refetch()} />;
  } else if (!loaded) {
    body = <Skeleton />;
  } else if (all.length === 0) {
    body = (
      <FirstRun onCreatePool={() => setDialog({ editing: null, multiple: true })} onCreateOne={() => setDialog({ editing: null })} />
    );
  } else if (rows.length === 0) {
    body = (
      <EmptyState
        icon={<SearchX size={26} aria-hidden />}
        title={t('proxies.noMatch.title')}
        body={t('proxies.noMatch.body')}
        action={<Button onClick={clearFilters}>{t('proxies.noMatch.cta')}</Button>}
      />
    );
  } else {
    body = <ProxyTable rows={rows} groupName={groupName} actions={actions} rowsRef={rowsRef} />;
  }

  const showInspector = loaded && (selectedCount > 1 || !!activeId);

  return (
    <div className="flex h-full min-w-0">
      <div className="flex min-w-0 flex-1 flex-col">
        <EngineBanner />
        <ProxyToolbar
          ref={searchRef}
          groups={groups}
          countries={countries}
          selectedCount={selectedCount}
          bulk={bulk}
          onNew={() => setDialog({ editing: null })}
          onNewGroup={() => setDialog({ editing: null, multiple: true })}
        />
        {body}
        {loaded && all.length > 0 && <HowToStrip onExport={() => setPoolExport('all')} />}
        {loaded && all.length > 0 && (
          <div className="tnum flex h-7 shrink-0 items-center gap-3 border-t border-line px-3 text-xs text-fg-subtle">
            <span>{rows.length === all.length ? t('proxies.count', { count: all.length }) : t('proxies.countFiltered', { shown: rows.length, total: all.length })}</span>
            {selectedCount > 0 && (
              <span className="flex items-center gap-1.5 text-accent-text">
                {t('proxies.selected', { count: selectedCount })}
                <button type="button" onClick={clearSelection} className="underline decoration-dotted underline-offset-2 hover:text-fg">
                  {t('proxies.clearSelection')}
                </button>
              </span>
            )}
            <span className="ml-auto hidden lg:inline">{t('proxies.shortcutHint')}</span>
          </div>
        )}
      </div>
      {showInspector &&
        (selectedCount > 1 ? (
          <MultiInspector count={selectedCount} onClose={clearSelection}>{null}</MultiInspector>
        ) : (
          activeId && <ProxyInspector key={activeId} id={activeId} groups={groups} actions={actions} onClose={clearSelection} />
        ))}
      {poolExport && (
        <PoolExportDialog
          ids={poolExport === 'selected' ? selectedIds() : order}
          onClose={() => setPoolExport(null)}
        />
      )}
      {dialog && (
        <ProxyDialog
          editing={dialog.editing}
          initialMode={dialog.multiple ? 'multiple' : 'single'}
          defaultGroup={groupFilter && groupFilter !== '__none' ? groupFilter : null}
          onClose={() => setDialog(null)}
        />
      )}
    </div>
  );
}
