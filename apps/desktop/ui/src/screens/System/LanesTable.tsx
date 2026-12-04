import { memo, useEffect, useMemo, useRef } from 'react';
import type { KeyboardEvent } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { RefreshCw } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Badge, Button, CountryBadge, LatencyPill, StatusDot, cn } from '@/components/ui';
import { countryName, formatAgo, formatBytes } from '@/lib/format';
import { stateTone } from '@/lib/status';
import { useElementWidth } from '@/lib/useElementWidth';
import type { LaneStatus } from './data';

export const LANE_ROW_HEIGHT = 36;

type ColId = 'id' | 'state' | 'exit' | 'country' | 'latency' | 'flows' | 'traffic' | 'ok' | 'changed' | 'error' | 'action';
const COLS: Record<ColId, { track: string; min: number; align?: 'right' }> = {
  id: { track: '40px', min: 40 },
  state: { track: '136px', min: 136 },
  exit: { track: 'minmax(140px,1.1fr)', min: 140 },
  country: { track: '108px', min: 108 },
  latency: { track: '84px', min: 84 },
  flows: { track: '76px', min: 76, align: 'right' },
  traffic: { track: '172px', min: 172, align: 'right' },
  ok: { track: '72px', min: 72, align: 'right' },
  changed: { track: '84px', min: 84, align: 'right' },
  error: { track: 'minmax(130px,1.4fr)', min: 130 },
  action: { track: '92px', min: 92, align: 'right' },
};
const ORDER: ColId[] = ['id', 'state', 'exit', 'country', 'latency', 'flows', 'traffic', 'ok', 'changed', 'error', 'action'];
/** Dropped first when the table is narrow (the inspector always shows everything). */
const AUTO_HIDE: ColId[] = ['changed', 'ok', 'traffic', 'error', 'flows', 'country'];

export const rowId = (id: number) => `lane-row-${id}`;

interface RowProps {
  lane: LaneStatus;
  index: number;
  top: number;
  active: boolean;
  columns: ColId[];
  template: string;
  minWidth: number;
  lang: string;
  pending: boolean;
  onSelect: (id: number) => void;
  onRefresh: (id: number) => void;
}

const LaneRow = memo(function LaneRow({ lane: l, index, top, active, columns, template, minWidth, lang, pending, onSelect, onRefresh }: RowProps) {
  const { t } = useTranslation();
  const show = (c: ColId) => columns.includes(c);
  const cell = (c: ColId, node: React.ReactNode) =>
    show(c) ? (
      <div role="gridcell" className={cn('flex min-w-0 items-center px-1.5', COLS[c].align === 'right' && 'justify-end')}>
        {node}
      </div>
    ) : null;
  const ip = l.exit?.ip ?? null;
  const cc = l.exit?.country ?? null;
  return (
    <div
      role="row"
      id={rowId(l.id)}
      aria-rowindex={index + 2}
      aria-selected={active}
      data-lane={l.id}
      onClick={() => onSelect(l.id)}
      style={{ position: 'absolute', top: 0, left: 0, width: '100%', height: LANE_ROW_HEIGHT, transform: `translateY(${top}px)`, gridTemplateColumns: template, minWidth }}
      className={cn(
        'grid cursor-default items-center border-b border-line px-2 text-base',
        active ? 'bg-selected shadow-[inset_2px_0_0_var(--c-accent)]' : 'hover:bg-hover active:bg-pressed',
      )}
    >
      {cell('id', <span className="mono text-fg-muted">{l.id}</span>)}
      {cell(
        'state',
        <span className="inline-flex min-w-0 items-center gap-1.5">
          <StatusDot tone={stateTone(l.state)} pulse={l.state === 'bootstrapping' || l.state === 'starting' || l.state === 'recovering'} />
          <span className="truncate">{t(`health.${l.state}`)}</span>
        </span>,
      )}
      {cell(
        'exit',
        <span className="flex min-w-0 items-center gap-1.5">
          {ip ? <span className="mono selectable truncate">{ip}</span> : <span className="text-fg-subtle">–</span>}
          {l.duplicate_exit && (
            <Badge tone="warn" className="shrink-0 px-1" title={t('system.lanes.dupHint')}>
              {t('system.lanes.dup')}
            </Badge>
          )}
        </span>,
      )}
      {cell(
        'country',
        cc ? (
          <span className="flex min-w-0 items-center gap-1.5">
            <CountryBadge code={cc} />
            <span className="truncate text-fg-muted">{countryName(cc, lang)}</span>
          </span>
        ) : (
          <span className="text-fg-subtle">–</span>
        ),
      )}
      {cell('latency', <LatencyPill ms={l.latency_ms} />)}
      {cell('flows', <span className="mono">{l.active_flows}</span>)}
      {cell(
        'traffic',
        <span className="mono truncate text-sm text-fg-muted" title={t('system.lanes.trafficTip', { down: formatBytes(l.bytes_in), up: formatBytes(l.bytes_out) })}>
          ↓ {formatBytes(l.bytes_in)} ↑ {formatBytes(l.bytes_out)}
        </span>,
      )}
      {cell('ok', <span className="mono text-sm text-fg-muted">{l.last_ok != null ? formatAgo(l.last_ok) : '–'}</span>)}
      {cell('changed', <span className="mono text-sm text-fg-muted">{l.ip_changed_at != null ? formatAgo(l.ip_changed_at) : '–'}</span>)}
      {cell('error', l.last_error ? <span className="selectable truncate text-sm text-danger" title={l.last_error}>{l.last_error}</span> : <span className="text-fg-subtle">–</span>)}
      {cell(
        'action',
        <Button
          size="sm"
          variant="ghost"
          tabIndex={active ? 0 : -1}
          loading={pending}
          aria-label={t('system.lanes.newIpFor', { id: l.id })}
          onClick={(e) => {
            e.stopPropagation();
            onRefresh(l.id);
          }}
          className="px-2"
        >
          {!pending && <RefreshCw size={12} aria-hidden />}
          {t('system.lanes.newIp')}
        </Button>,
      )}
    </div>
  );
});

/** Virtualised, keyboard-operable lane table (ARIA grid with aria-activedescendant; Enter/click opens the inspector). */
export function LanesTable({
  lanes,
  activeId,
  onSelect,
  onClose,
  onRefresh,
  pendingIds,
  lang,
}: {
  lanes: LaneStatus[];
  activeId: number | null;
  onSelect: (id: number) => void;
  onClose: () => void;
  onRefresh: (id: number) => void;
  pendingIds: ReadonlySet<number>;
  lang: string;
}) {
  const { t } = useTranslation();
  const scrollRef = useRef<HTMLDivElement>(null);
  const width = useElementWidth(scrollRef);

  const columns = useMemo(() => {
    const on = new Set<ColId>(ORDER);
    const need = () => ORDER.filter((c) => on.has(c)).reduce((a, c) => a + COLS[c].min, 16);
    if (width > 0) for (const c of AUTO_HIDE) if (need() > width) on.delete(c);
    return ORDER.filter((c) => on.has(c));
  }, [width]);
  const template = useMemo(() => columns.map((c) => COLS[c].track).join(' '), [columns]);
  const minWidth = useMemo(() => columns.reduce((a, c) => a + COLS[c].min, 16), [columns]);

  const virt = useVirtualizer({ count: lanes.length, getScrollElement: () => scrollRef.current, estimateSize: () => LANE_ROW_HEIGHT, overscan: 8 });

  useEffect(() => {
    if (activeId == null) return;
    const i = lanes.findIndex((l) => l.id === activeId);
    if (i >= 0) virt.scrollToIndex(i, { align: 'auto' });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeId]);

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget) return;
    if (lanes.length === 0) return;
    const cur = activeId == null ? -1 : lanes.findIndex((l) => l.id === activeId);
    const go = (i: number) => {
      e.preventDefault();
      onSelect(lanes[Math.max(0, Math.min(lanes.length - 1, i))]!.id);
    };
    switch (e.key) {
      case 'ArrowDown': go(cur + 1); break;
      case 'ArrowUp': go(cur < 0 ? 0 : cur - 1); break;
      case 'Home': go(0); break;
      case 'End': go(lanes.length - 1); break;
      case 'PageDown': go(cur + 10); break;
      case 'PageUp': go(cur - 10); break;
      case 'Enter': if (cur < 0) go(0); break;
      case 'Escape': if (activeId != null) { e.stopPropagation(); onClose(); } break;
    }
  };

  return (
    <div
      ref={scrollRef}
      role="grid"
      aria-label={t('system.lanes.tableLabel')}
      aria-rowcount={lanes.length + 1}
      aria-activedescendant={activeId != null && lanes.some((l) => l.id === activeId) ? rowId(activeId) : undefined}
      tabIndex={0}
      onKeyDown={onKeyDown}
      className="relative min-h-0 flex-1 overflow-auto outline-offset-[-2px]"
    >
      <div style={{ minWidth, width: '100%' }}>
        <div
          role="row"
          aria-rowindex={1}
          style={{ gridTemplateColumns: template, minWidth }}
          className="sticky top-0 z-10 grid h-8 items-center border-b border-line bg-app px-2 text-xs font-medium tracking-wide text-fg-subtle uppercase"
        >
          {columns.map((c) => (
            <div key={c} role="columnheader" className={cn('flex min-w-0 items-center px-1.5', COLS[c].align === 'right' && 'justify-end')}>
              <span className={c === 'action' ? 'sr-only' : 'truncate'}>{t(`system.lanes.col.${c}`)}</span>
            </div>
          ))}
        </div>
        <div role="rowgroup" style={{ height: virt.getTotalSize(), position: 'relative' }}>
          {virt.getVirtualItems().map((v) => {
            const l = lanes[v.index]!;
            return (
              <LaneRow
                key={l.id}
                lane={l}
                index={v.index}
                top={v.start}
                active={activeId === l.id}
                columns={columns}
                template={template}
                minWidth={minWidth}
                lang={lang}
                pending={pendingIds.has(l.id)}
                onSelect={onSelect}
                onRefresh={onRefresh}
              />
            );
          })}
        </div>
      </div>
    </div>
  );
}
