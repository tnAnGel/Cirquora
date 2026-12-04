import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, Copy, Download } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useQuery } from '@tanstack/react-query';
import { flattenPages, statsApi, statsKeys, useStatsExitIps } from '@/api/stats';
import type { ExitIpStat, ExitSort } from '@/api/stats';
import { Badge, Button, CountryBadge, EmptyState, ErrorState, IconButton, InspectorPanel, InspectorSection, KV, SearchInput, cn } from '@/components/ui';
import { copyText } from '@/lib/download';
import { countryName } from '@/lib/format';
import { useDebounced } from '@/lib/useDebounced';
import { useElementWidth } from '@/lib/useElementWidth';
import { toast } from '@/store/toastStore';
import { fmtBytes, fmtDateTime, fmtDuration, fmtInt, fmtShortDate } from './format';
import { exitBytes } from './model';
import { useExportDownload } from './useExportDownload';

const ROW_H = 40;

type ColId = 'ip' | 'country' | 'network' | 'first' | 'last' | 'used' | 'held' | 'traffic' | 'conns';
interface Col {
  id: ColId;
  w: string;
  sort?: ExitSort;
  align?: 'right';
}

/** Which columns fit: the table adapts to its own width (1200 / 900 / 700 px windows). */
export function columnsFor(width: number): Col[] {
  const all: Col[] = [
    { id: 'ip', w: '172px' },
    { id: 'country', w: '132px' },
    { id: 'network', w: 'minmax(120px,1fr)' },
    { id: 'first', w: '88px' },
    { id: 'last', w: '88px', sort: 'last_seen' },
    { id: 'used', w: '64px', sort: 'times_used', align: 'right' },
    { id: 'held', w: '78px', sort: 'seconds_used', align: 'right' },
    { id: 'traffic', w: '150px', sort: 'traffic', align: 'right' },
    { id: 'conns', w: '72px', align: 'right' },
  ];
  const hide: ColId[] = width >= 980 ? [] : width >= 760 ? ['first', 'conns'] : width > 0 ? ['first', 'conns', 'last', 'held', 'network'] : [];
  return all.filter((c) => !hide.includes(c.id));
}

function SortHeader({ col, label, active, onSort }: { col: Col; label: string; active: boolean; onSort: (s: ExitSort) => void }) {
  const { t } = useTranslation();
  return (
    <div role="columnheader" aria-sort={active ? 'descending' : col.sort ? 'none' : undefined} className={cn('min-w-0', col.align === 'right' && 'text-right')}>
      {col.sort ? (
        <button
          type="button"
          onClick={() => onSort(col.sort!)}
          title={t('stats.table.sortBy', { col: label })}
          className={cn('inline-flex items-center gap-1 rounded-sm text-xs font-medium tracking-wide uppercase hover:text-fg active:text-fg', active ? 'text-fg' : 'text-fg-subtle')}
        >
          {label}
          {active && <ArrowDown size={11} aria-hidden />}
        </button>
      ) : (
        <span className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{label}</span>
      )}
    </div>
  );
}

interface RowProps {
  row: ExitIpStat;
  cols: Col[];
  index: number;
  lang: string;
  selected: boolean;
  top: boolean;
  y: number;
  onSelect: (ip: string) => void;
  onCopy: (ip: string) => void;
}

const ExitRow = memo(function ExitRow({ row, cols, index, lang, selected, top, y, onSelect, onCopy }: RowProps) {
  const { t } = useTranslation();
  const cell = (c: Col) => {
    switch (c.id) {
      case 'ip':
        return (
          <div role="cell" key={c.id} className="flex min-w-0 items-center gap-1">
            <button type="button" className="mono selectable min-w-0 truncate rounded-sm text-left text-base hover:text-accent-text hover:underline" aria-label={t('stats.table.openRow', { ip: row.ip })} title={row.ip}>
              {row.ip}
            </button>
            {top && <Badge tone="ok" title={t('stats.table.topHint')}>{t('stats.table.top')}</Badge>}
            <IconButton
              label={t('stats.table.copyIp', { ip: row.ip })}
              icon={<Copy size={13} />}
              size="sm"
              onClick={(e) => {
                e.stopPropagation();
                onCopy(row.ip);
              }}
              className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
            />
          </div>
        );
      case 'country':
        return (
          <div role="cell" key={c.id} className="flex min-w-0 items-center gap-1.5">
            {row.country ? (
              <>
                <CountryBadge code={row.country} />
                <span className="truncate text-sm text-fg-muted">{countryName(row.country, lang)}</span>
              </>
            ) : (
              <span className="text-fg-subtle">{t('stats.table.unknownCountry')}</span>
            )}
          </div>
        );
      case 'network':
        return (
          <div role="cell" key={c.id} className="min-w-0 truncate text-sm" title={row.asn_org ?? undefined}>
            {row.asn != null ? (
              <>
                <span className="mono text-fg-muted">AS{row.asn}</span> <span className="text-fg-muted">{row.asn_org ?? ''}</span>
              </>
            ) : (
              <span className="text-fg-subtle">{t('stats.table.unknownAsn')}</span>
            )}
          </div>
        );
      case 'first':
        return <div role="cell" key={c.id} className="text-sm text-fg-muted">{fmtShortDate(row.first_seen, lang)}</div>;
      case 'last':
        return <div role="cell" key={c.id} className="text-sm text-fg-muted">{fmtShortDate(row.last_seen, lang)}</div>;
      case 'used':
        return <div role="cell" key={c.id} className="tnum mono text-right text-sm">{fmtInt(row.times_used, lang)}</div>;
      case 'held':
        return <div role="cell" key={c.id} className="tnum mono text-right text-sm">{fmtDuration(row.seconds_used, lang)}</div>;
      case 'traffic':
        return (
          <div role="cell" key={c.id} className="tnum mono text-right text-sm leading-tight" title={`${t('stats.in')} ${fmtBytes(row.bytes_in, lang)}, ${t('stats.out')} ${fmtBytes(row.bytes_out, lang)}`}>
            <div>{fmtBytes(exitBytes(row), lang)}</div>
            <div className="text-xs text-fg-subtle"><span aria-hidden>↓</span><span className="sr-only">{t('stats.in')}</span> {fmtBytes(row.bytes_in, lang)} <span aria-hidden>↑</span><span className="sr-only">{t('stats.out')}</span> {fmtBytes(row.bytes_out, lang)}</div>
          </div>
        );
      case 'conns':
        return <div role="cell" key={c.id} className="tnum mono text-right text-sm text-fg-muted">{fmtInt(row.connections, lang)}</div>;
    }
  };
  return (
    <div
      role="row"
      aria-rowindex={index + 2}
      aria-current={selected || undefined}
      onClick={() => onSelect(row.ip)}
      className={cn('group absolute inset-x-0 top-0 grid cursor-pointer items-center gap-3 border-b border-line px-4 hover:bg-hover/60 active:bg-pressed/60', selected && 'bg-selected shadow-[inset_2px_0_0_var(--c-accent)]')}
      style={{ height: ROW_H, transform: `translateY(${y}px)`, gridTemplateColumns: cols.map((c) => c.w).join(' ') }}
    >
      {cols.map(cell)}
    </div>
  );
});

export function ExitDetail({ row, lang, top, onClose, onCopy }: { row: ExitIpStat; lang: string; top: boolean; onClose: () => void; onCopy: (ip: string) => void }) {
  const { t } = useTranslation();
  const none = t('common.unknown');
  const total = exitBytes(row);
  return (
    <InspectorPanel
      title={<span className="mono selectable">{row.ip}</span>}
      subtitle={top ? <Badge tone="ok">{t('stats.table.top')}</Badge> : undefined}
      onClose={onClose}
      footer={
        <Button onClick={() => onCopy(row.ip)}>
          <Copy size={13} aria-hidden />
          {t('stats.table.copyIpShort')}
        </Button>
      }
    >
      <InspectorSection title={t('stats.detail.where')}>
        <dl>
          <KV k={t('stats.table.country')}>{row.country ? <span className="inline-flex items-center gap-1.5"><CountryBadge code={row.country} />{countryName(row.country, lang)}</span> : none}</KV>
          <KV k={t('stats.detail.city')}>{row.city ?? none}</KV>
          <KV k={t('stats.detail.asn')} mono>{row.asn != null ? `AS${row.asn}` : none}</KV>
          <KV k={t('stats.detail.org')}>{row.asn_org ?? none}</KV>
        </dl>
      </InspectorSection>
      <InspectorSection title={t('stats.detail.usage')}>
        <dl>
          <KV k={t('stats.table.used')} mono>{fmtInt(row.times_used, lang)}</KV>
          <KV k={t('stats.table.held')} mono>{fmtDuration(row.seconds_used, lang)}</KV>
          <KV k={t('stats.table.connections')} mono>{fmtInt(row.connections, lang)}</KV>
          <KV k={t('stats.in')} mono>{fmtBytes(row.bytes_in, lang)}</KV>
          <KV k={t('stats.out')} mono>{fmtBytes(row.bytes_out, lang)}</KV>
          <KV k={t('stats.detail.total')} mono>{fmtBytes(total, lang)}</KV>
        </dl>
        <p className="mt-1 text-xs text-fg-subtle">{t('stats.attribution')}</p>
      </InspectorSection>
      <InspectorSection title={t('stats.detail.history')}>
        <dl>
          <KV k={t('stats.table.first')}>{fmtDateTime(row.first_seen, lang)}</KV>
          <KV k={t('stats.table.last')}>{fmtDateTime(row.last_seen, lang)}</KV>
        </dl>
      </InspectorSection>
    </InspectorPanel>
  );
}

/** Ids of the three most used exits (by times used), from a tiny dedicated query so the badge is correct under any sort. */
function useTopUsed(): Set<string> {
  const q = useQuery({ queryKey: [...statsKeys.all, 'most-used'], queryFn: () => statsApi.exitIps({ sort: 'times_used', limit: 3, offset: 0, search: '' }), staleTime: 30_000, retry: false });
  return useMemo(() => new Set((q.data ?? []).filter((r) => r.times_used > 0).map((r) => r.ip)), [q.data]);
}

export function ExitTable({ lang, total }: { lang: string; total: number }) {
  const { t } = useTranslation();
  const { run: runExport, busy } = useExportDownload();
  const [sort, setSort] = useState<ExitSort>('traffic');
  const [search, setSearch] = useState('');
  const debounced = useDebounced(search, 250);
  const q = useStatsExitIps(sort, debounced.trim());
  const rows = useMemo(() => flattenPages(q.data), [q.data]);
  const topUsed = useTopUsed();
  const [selectedIp, setSelectedIp] = useState<string | null>(null);
  const selected = selectedIp ? (rows.find((r) => r.ip === selectedIp) ?? null) : null;

  const scrollRef = useRef<HTMLDivElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const width = useElementWidth(wrapRef);
  const cols = useMemo(() => columnsFor(width), [width]);
  const virt = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_H, overscan: 8 });
  const items = virt.getVirtualItems();

  const lastIndex = items.length ? items[items.length - 1]!.index : -1;
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = q;
  useEffect(() => {
    if (lastIndex >= rows.length - 15 && hasNextPage && !isFetchingNextPage) void fetchNextPage();
  }, [lastIndex, rows.length, hasNextPage, isFetchingNextPage, fetchNextPage]);

  const onCopy = useCallback(
    (ip: string) => {
      void copyText(ip).then((ok) => (ok ? toast.success(t('common.copied'), ip) : toast.error(t('common.copyFailed'))));
    },
    [t],
  );
  const onSelect = useCallback((ip: string) => setSelectedIp((cur) => (cur === ip ? null : ip)), []);
  useEffect(() => {
    if (!selectedIp) return;
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setSelectedIp(null);
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [selectedIp]);

  const searching = debounced.trim() !== '';
  const labelFor = (id: ColId) => t(`stats.table.${id === 'network' ? 'network' : id === 'conns' ? 'connections' : id}` as 'stats.table.ip');
  const inner = (() => {
    if (q.isError && rows.length === 0) return <ErrorState title={t('stats.table.loadFailed')} error={q.error} onRetry={() => void q.refetch()} />;
    if (q.isPending) return <div aria-busy className="flex flex-col">{Array.from({ length: 6 }, (_, i) => <div key={i} className="flex h-10 items-center gap-4 border-b border-line px-4"><span className="cq-pulse h-2.5 w-40 rounded-sm bg-surface-2" /><span className="cq-pulse h-2.5 w-24 rounded-sm bg-surface-2" /></div>)}</div>;
    if (rows.length === 0) {
      return searching ? (
        <EmptyState title={t('stats.table.noMatch')} body={t('stats.table.noMatchBody', { q: debounced.trim() })} action={<Button onClick={() => setSearch('')}>{t('common.clear')}</Button>} />
      ) : (
        <EmptyState title={t('stats.table.empty')} body={t('stats.table.emptyBody')} />
      );
    }
    return null;
  })();

  return (
    <section aria-labelledby="stats-table-h" className="relative rounded-lg border border-line bg-surface">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
        <div className="mr-auto min-w-0">
          <h3 id="stats-table-h" className="text-lg font-semibold">{t('stats.table.title')}</h3>
          <p className="text-sm text-fg-muted">{t('stats.table.desc')}</p>
        </div>
        <SearchInput value={search} onChange={setSearch} placeholder={t('stats.table.search')} clearLabel={t('common.clear')} />
        <Button onClick={() => runExport('csv')} loading={busy === 'csv'} disabled={total === 0 || busy !== null}>
          {busy !== 'csv' && <Download size={13} aria-hidden />}
          {t('stats.export.csv')}
        </Button>
      </div>
      <div className="flex min-w-0">
        <div ref={wrapRef} className="min-w-0 flex-1">
          {inner ?? (
            <div
              ref={scrollRef}
              role="table"
              tabIndex={0}
              aria-label={t('stats.table.title')}
              aria-rowcount={rows.length + 1}
              aria-colcount={cols.length}
              className="relative overflow-y-auto"
              style={{ maxHeight: 480, height: Math.min(480, rows.length * ROW_H + 37) }}
            >
              <div role="rowgroup" className="sticky top-0 z-10 bg-surface">
                <div role="row" aria-rowindex={1} className="grid items-center gap-3 border-b border-line bg-surface-2 px-4 py-2" style={{ gridTemplateColumns: cols.map((c) => c.w).join(' ') }}>
                  {cols.map((c) => (
                    <SortHeader key={c.id} col={c} label={labelFor(c.id)} active={c.sort === sort} onSort={setSort} />
                  ))}
                </div>
              </div>
              <div role="rowgroup" style={{ height: virt.getTotalSize(), position: 'relative' }}>
                {items.map((vi) => {
                  const r = rows[vi.index];
                  if (!r) return null;
                  return <ExitRow key={r.ip} row={r} cols={cols} index={vi.index} lang={lang} selected={r.ip === selectedIp} top={topUsed.has(r.ip)} y={vi.start} onSelect={onSelect} onCopy={onCopy} />;
                })}
              </div>
            </div>
          )}
          <div className="flex flex-wrap items-center gap-x-3 border-t border-line px-4 py-2 text-xs text-fg-subtle" aria-live="polite">
            <span>{searching ? t('stats.table.shownSearch', { shown: fmtInt(rows.length, lang) }) : t('stats.table.shown', { shown: fmtInt(rows.length, lang), total: fmtInt(total, lang) })}</span>
            {isFetchingNextPage && <span>{t('common.loading')}</span>}
            {q.isError && rows.length > 0 && <span role="alert" className="text-danger">{t('stats.table.refreshFailed')}</span>}
            <span className="ml-auto">{t('stats.table.footnote')}</span>
          </div>
        </div>
        {selected && (
          <div className="h-[520px] shrink-0 max-[900px]:absolute max-[900px]:right-0 max-[900px]:z-20 max-[900px]:shadow-[-8px_0_24px_rgb(0_0_0/0.25)]">
            <ExitDetail row={selected} lang={lang} top={topUsed.has(selected.ip)} onClose={() => setSelectedIp(null)} onCopy={onCopy} />
          </div>
        )}
      </div>
    </section>
  );
}

