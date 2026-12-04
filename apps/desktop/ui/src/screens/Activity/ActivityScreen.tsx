import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDownToLine, ClipboardCopy, Copy, Download, FileText, Pause, Play, ScrollText, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { api } from '@/api/client';
import type { ActivityEvent, AppError, LogLevel } from '@/api/types';
import { Badge, Button, EmptyState, ErrorState, IconButton, SearchInput, Select, cn } from '@/components/ui';
import { TextExportDialog } from '@/components/shared/TextExportDialog';
import { useActivityStore } from '@/store/activityStore';
import { useProxyStore } from '@/store/proxyStore';
import { toast } from '@/store/toastStore';
import { KNOWN_COMPONENTS, diagnosticsFileName, eventKey, eventToText, formatTimestamp, mergeEvents, redact } from '@/lib/activity';
import type { ActivityFilter } from '@/lib/activity';
import { logFileName } from './logFile';
import { copyText } from '@/lib/download';
import { useDebounced } from '@/lib/useDebounced';

const ROW_H = 28;
const levelText: Record<LogLevel, string> = { debug: 'text-fg-subtle', info: 'text-info', warn: 'text-warn', error: 'text-danger' };
const ALL = '__all';

function clock(ts: number) {
  return formatTimestamp(ts).slice(11);
}

export function ActivityScreen() {
  const { t } = useTranslation();
  const [search, setSearch] = useState('');
  const [level, setLevel] = useState<ActivityFilter['level']>('');
  const [component, setComponent] = useState('');
  const [paused, setPaused] = useState(false);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [exporting, setExporting] = useState<{ text: string; name: string; title: string; hint: string } | null>(null);
  const [exportBusy, setExportBusy] = useState(false);
  const debounced = useDebounced(search);
  const proxyConfigs = useProxyStore((s) => s.configs);
  const live = useActivityStore((s) => s.events);

  const filter = useMemo<ActivityFilter>(() => ({ level, component, search: debounced }), [level, component, debounced]);

  const history = useQuery<ActivityEvent[], AppError>({
    queryKey: ['activity', filter.level, filter.component, filter.search],
    queryFn: () =>
      api.activityQuery({
        ...(filter.level ? { level: filter.level } : {}),
        ...(filter.component ? { component: filter.component } : {}),
        ...(filter.search.trim() ? { search: filter.search.trim() } : {}),
        limit: 2000,
      }),
    retry: false,
    staleTime: 0,
  });

  const events = useMemo(() => mergeEvents([history.data ?? [], live], filter), [history.data, live, filter]);
  const components = useMemo(() => {
    const s = new Set(KNOWN_COMPONENTS);
    for (const e of live) s.add(e.component);
    for (const e of history.data ?? []) s.add(e.component);
    return [...s].sort();
  }, [live, history.data]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const virt = useVirtualizer({ count: events.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_H, overscan: 14 });

  // Follow the tail unless paused.
  const lastLen = useRef(0);
  const pausedAtLen = useRef(0);
  useEffect(() => {
    if (!paused && events.length > 0) virt.scrollToIndex(events.length - 1, { align: 'end' });
    lastLen.current = events.length;
  }, [events.length, paused, virt]);
  useEffect(() => {
    if (paused) pausedAtLen.current = lastLen.current;
  }, [paused]);
  const newWhilePaused = paused ? Math.max(0, events.length - pausedAtLen.current) : 0;

  const onScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < ROW_H;
    setPaused(!atBottom);
  }, []);

  const nameOf = (e: ActivityEvent) => (e.proxy ? proxyConfigs[e.proxy]?.name : undefined);
  const selIndex = selectedKey ? events.findIndex((e) => eventKey(e) === selectedKey) : -1;
  const selected = selIndex >= 0 ? events[selIndex]! : null;

  const copyEvent = async (e: ActivityEvent) => ((await copyText(eventToText(e, nameOf(e)))) ? toast.success(t('activity.copied')) : toast.error(t('common.copyFailed')));

  const move = (idx: number) => {
    const i = Math.max(0, Math.min(events.length - 1, idx));
    const e = events[i];
    if (!e) return;
    setSelectedKey(eventKey(e));
    virt.scrollToIndex(i, { align: 'auto' });
  };
  const onKeyDown = (ev: React.KeyboardEvent) => {
    const page = Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 300) / ROW_H) - 1);
    const cur = selIndex < 0 ? events.length : selIndex;
    switch (ev.key) {
      case 'ArrowDown': ev.preventDefault(); move(selIndex < 0 ? 0 : cur + 1); break;
      case 'ArrowUp': ev.preventDefault(); move(cur - 1); break;
      case 'PageDown': ev.preventDefault(); move(cur + page); break;
      case 'PageUp': ev.preventDefault(); move(cur - page); break;
      case 'Home': ev.preventDefault(); move(0); break;
      case 'End': ev.preventDefault(); move(events.length - 1); break;
      case 'Escape': if (selected) { ev.stopPropagation(); setSelectedKey(null); } break;
      case 'Enter': if (selected) { ev.preventDefault(); void copyEvent(selected); } break;
      case 'c': case 'C': if ((ev.metaKey || ev.ctrlKey) && selected) { ev.preventDefault(); void copyEvent(selected); } break;
    }
  };

  const visibleText = () => events.map((e) => eventToText(e, nameOf(e))).join('\n') + '\n';
  const copyVisible = async () => {
    if (events.length === 0) return toast.info(t('activity.nothingToCopy'));
    return (await copyText(visibleText())) ? toast.success(t('activity.copiedVisible', { count: events.length })) : toast.error(t('common.copyFailed'));
  };
  const exportLog = () => {
    if (events.length === 0) return toast.info(t('activity.nothingToCopy'));
    setExporting({ text: visibleText(), name: logFileName(), title: t('activity.exportLogTitle'), hint: t('activity.exportLogHint') });
  };

  const exportDiagnostics = async () => {
    setExportBusy(true);
    try {
      const raw = await api.exportDiagnostics();
      setExporting({ text: redact(raw), name: diagnosticsFileName(), title: t('activity.exportTitle'), hint: t('activity.exportHint') });
    } catch (e) {
      toast.error(t('activity.exportFailed'), (e as AppError).message);
    } finally {
      setExportBusy(false);
    }
  };

  const levelOptions = [
    { value: ALL, label: t('activity.levels.all') },
    { value: 'info', label: t('activity.levels.info') },
    { value: 'warn', label: t('activity.levels.warn') },
    { value: 'error', label: t('activity.levels.error') },
  ];
  const compOptions = [{ value: ALL, label: t('activity.allComponents') }, ...components.map((c) => ({ value: c, label: c, text: c }))];
  const filtered = !!(level || component || debounced.trim());
  const showError = history.isError && events.length === 0;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2">
        <SearchInput className="max-w-[230px]" value={search} onChange={setSearch} placeholder={t('activity.search')} clearLabel={t('common.clear')} />
        <Select label={t('activity.levelFilter')} className="w-[160px]" value={level || ALL} onChange={(v) => setLevel(v === ALL ? '' : (v as LogLevel))} options={levelOptions} />
        <Select label={t('activity.componentFilter')} className="w-[140px]" value={component || ALL} onChange={(v) => setComponent(v === ALL ? '' : v)} options={compOptions} />
        <span className="tnum ml-auto text-sm whitespace-nowrap text-fg-muted">{t('activity.count', { count: events.length })}</span>
        <Button size="sm" aria-pressed={paused} onClick={() => setPaused((p) => !p)}>
          {paused ? <Play size={12} aria-hidden /> : <Pause size={12} aria-hidden />}
          {paused ? t('activity.resume') : t('activity.pause')}
          {newWhilePaused > 0 && <Badge tone="info" className="tnum">+{newWhilePaused}</Badge>}
        </Button>
        <Button size="sm" disabled={events.length === 0} onClick={() => void copyVisible()}>
          <ClipboardCopy size={12} aria-hidden /> {t('activity.copyVisible')}
        </Button>
        <Button size="sm" disabled={events.length === 0} onClick={exportLog}>
          <FileText size={12} aria-hidden /> {t('activity.exportLog')}
        </Button>
        <Button size="sm" loading={exportBusy} onClick={() => void exportDiagnostics()}>
          <Download size={12} aria-hidden /> {t('activity.export')}
        </Button>
      </div>

      {showError ? (
        <ErrorState title={t('activity.loadFailed')} error={history.error} onRetry={() => void history.refetch()} />
      ) : events.length === 0 ? (
        <EmptyState
          icon={<ScrollText size={24} aria-hidden />}
          title={history.isLoading ? t('common.loading') : filtered ? t('activity.noMatch.title') : t('activity.empty.title')}
          body={history.isLoading ? undefined : filtered ? t('activity.noMatch.body') : t('activity.empty.body')}
          action={filtered ? <Button onClick={() => { setSearch(''); setLevel(''); setComponent(''); }}>{t('proxies.noMatch.cta')}</Button> : undefined}
        />
      ) : (
        <div className="relative min-h-0 flex-1">
          <div
            ref={scrollRef}
            role="listbox"
            tabIndex={0}
            aria-label={t('activity.logLabel')}
            aria-activedescendant={selected ? `ev-${selIndex}` : undefined}
            onKeyDown={onKeyDown}
            onScroll={onScroll}
            className="h-full overflow-y-auto outline-offset-[-2px]"
          >
            <div style={{ height: virt.getTotalSize(), position: 'relative' }}>
              {virt.getVirtualItems().map((v) => {
                const e = events[v.index]!;
                const key = eventKey(e);
                const isSel = key === selectedKey;
                return (
                  <div
                    key={key}
                    id={`ev-${v.index}`}
                    role="option"
                    aria-selected={isSel}
                    aria-posinset={v.index + 1}
                    aria-setsize={events.length}
                    onClick={() => setSelectedKey(key)}
                    style={{ position: 'absolute', top: 0, left: 0, right: 0, height: ROW_H, transform: `translateY(${v.start}px)` }}
                    className={cn('group flex items-center gap-2.5 border-b border-line/60 px-3 text-sm', isSel ? 'bg-selected' : 'hover:bg-hover active:bg-pressed')}
                  >
                    <span className="mono w-[92px] shrink-0 text-xs text-fg-subtle">{clock(e.ts_ms)}</span>
                    <span className={cn('w-10 shrink-0 text-xs font-medium uppercase', levelText[e.level])}>{t(`activity.level.${e.level}`)}</span>
                    <span className="w-16 shrink-0 truncate text-xs text-fg-subtle uppercase" title={e.component}>{e.component}</span>
                    {nameOf(e) && !e.message.includes(nameOf(e)!) && <span className="max-w-[140px] shrink-0 truncate text-fg-muted" title={nameOf(e)}>{nameOf(e)}</span>}
                    <span className="selectable min-w-0 flex-1 truncate" title={redact(e.message)}>{redact(e.message)}</span>
                  </div>
                );
              })}
            </div>
          </div>
          {paused && (
            <Button size="sm" variant="primary" className="absolute right-4 bottom-3 shadow-pop" onClick={() => { setPaused(false); virt.scrollToIndex(events.length - 1, { align: 'end' }); }}>
              <ArrowDownToLine size={12} aria-hidden /> {t('activity.jumpToLatest')}
            </Button>
          )}
        </div>
      )}

      {selected && (
        <aside aria-label={t('activity.detail')} className="shrink-0 border-t border-line bg-surface px-3 py-2">
          <div className="flex items-center gap-2 text-xs text-fg-subtle">
            <span className="mono">{formatTimestamp(selected.ts_ms)}</span>
            <span className={cn('font-medium uppercase', levelText[selected.level])}>{t(`activity.level.${selected.level}`)}</span>
            <span className="uppercase">{selected.component}</span>
            {nameOf(selected) && <span className="text-fg-muted">{nameOf(selected)}</span>}
            <span className="flex-1" />
            <Button size="sm" onClick={() => void copyEvent(selected)}><Copy size={12} aria-hidden /> {t('activity.copyEvent')}</Button>
            <IconButton size="sm" label={t('common.close')} shortcut="Esc" icon={<X size={13} />} onClick={() => setSelectedKey(null)} />
          </div>
          <p className="selectable mono mt-1 max-h-24 overflow-y-auto text-xs leading-5 break-words whitespace-pre-wrap">{redact(selected.message)}</p>
        </aside>
      )}

      {exporting && (
        <TextExportDialog title={exporting.title} description={exporting.hint} text={exporting.text} fileName={exporting.name} onClose={() => setExporting(null)} />
      )}
    </div>
  );
}
