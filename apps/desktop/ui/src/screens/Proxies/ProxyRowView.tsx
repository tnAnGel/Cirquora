import { memo } from 'react';
import type { MouseEvent } from 'react';
import { Check, Copy, FileText, MoreHorizontal, Pencil, Play, RefreshCw, RotateCw, Square, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Badge, ContextMenu, CountryBadge, DropdownMenu, IconButton, LatencyPill, StatusDot, cn } from '@/components/ui';
import type { MenuEntry } from '@/components/ui';
import { formatAgo, formatBytes, formatEndpoint, formatUptime, countryName } from '@/lib/format';
import { canStart, canStop, isServing, isTransitional, stateTone } from '@/lib/status';
import type { RowRef } from '@/lib/filters';
import { useProxyStore } from '@/store/proxyStore';
import { RetryHint } from '@/components/shared/RetryHint';
import { COLUMN_META } from './columns';
import type { ColumnId } from './columns';

export interface RowHandlers {
  onClick: (id: string, e: MouseEvent) => void;
  onToggleCheck: (id: string) => void;
  onContext: (id: string) => void;
  onStart: (id: string) => void;
  onStop: (id: string) => void;
  onRestart: (id: string) => void;
  onRotate: (id: string) => void;
  onEdit: (id: string) => void;
  onDelete: (id: string) => void;
  onCopy: (text: string) => void;
  onBulk: (op: 'start' | 'stop' | 'restart' | 'rotate' | 'export' | 'delete') => void;
}

interface Props {
  row: RowRef;
  index: number;
  top: number;
  height: number;
  selected: boolean;
  active: boolean;
  multi: boolean;
  columns: ColumnId[];
  template: string;
  minWidth: number;
  groupName: string;
  lang: string;
  handlers: RowHandlers;
}

/**
 * Measured exit-IP uniqueness within the pool. Colour carries meaning only: a duplicate is
 * flagged (warn), a unique exit is a quiet check, unknown shows nothing.
 */
export function ExitUniqueMark({ unique }: { unique: boolean | null | undefined }) {
  const { t } = useTranslation();
  if (unique === false) {
    return (
      <Badge tone="warn" className="shrink-0 px-1" title={t('proxies.unique.dupHint')}>
        {t('proxies.unique.dup')}
      </Badge>
    );
  }
  if (unique === true) {
    return (
      <span className="inline-flex shrink-0 text-fg-subtle" title={t('proxies.unique.uniqueHint')}>
        <Check size={13} aria-hidden />
        <span className="sr-only">{t('proxies.unique.unique')}</span>
      </span>
    );
  }
  return null;
}

function ProxyRowViewImpl({ row, index, top, height, selected, active, multi, columns, template, minWidth, groupName, lang, handlers: h }: Props) {
  const { t } = useTranslation();
  const c = row.config;
  const s = useProxyStore((st) => st.statuses[row.id]);
  if (!s) return null;
  const endpoint = formatEndpoint(c.listen_ip, c.listen_port);
  const running = canStop(s.state);
  const serving = isServing(s.state);
  const tone = stateTone(s.state);
  // Measured duplicate exit IP within the pool: highlight the whole row so it is findable at a glance.
  const dup = serving && s.exit_unique === false;

  const entries = (): MenuEntry[] => {
    if (selected && multi) {
      return [
        { label: t('proxies.startSelected'), icon: <Play size={13} />, onSelect: () => h.onBulk('start') },
        { label: t('proxies.stopSelected'), icon: <Square size={13} />, onSelect: () => h.onBulk('stop') },
        { label: t('proxies.restartSelected'), icon: <RotateCw size={13} />, onSelect: () => h.onBulk('restart') },
        { label: t('proxies.rotateSelected'), icon: <RefreshCw size={13} />, onSelect: () => h.onBulk('rotate') },
        { label: t('proxies.exportSelected'), icon: <FileText size={13} />, onSelect: () => h.onBulk('export') },
        { kind: 'separator' },
        { label: t('proxies.deleteSelected'), icon: <Trash2 size={13} />, danger: true, onSelect: () => h.onBulk('delete') },
      ];
    }
    return [
      canStart(s.state)
        ? { label: t('proxies.start'), icon: <Play size={13} />, onSelect: () => h.onStart(row.id) }
        : { label: t('proxies.stop'), icon: <Square size={13} />, disabled: !running, onSelect: () => h.onStop(row.id) },
      { label: t('proxies.restart'), icon: <RotateCw size={13} />, onSelect: () => h.onRestart(row.id) },
      { label: t('proxies.rotate.action'), icon: <RefreshCw size={13} />, disabled: !serving, onSelect: () => h.onRotate(row.id) },
      { kind: 'separator' },
      { label: t('proxies.copyEndpoint'), icon: <Copy size={13} />, onSelect: () => h.onCopy(endpoint) },
      ...(s.exit?.ip ? [{ label: t('proxies.copyExitIp'), icon: <Copy size={13} />, onSelect: () => h.onCopy(s.exit!.ip!) } as MenuEntry] : []),
      { kind: 'separator' },
      { label: t('proxies.edit'), icon: <Pencil size={13} />, shortcut: '↵', onSelect: () => h.onEdit(row.id) },
      { label: t('proxies.delete'), icon: <Trash2 size={13} />, danger: true, onSelect: () => h.onDelete(row.id) },
    ];
  };

  const cell = (id: ColumnId) => {
    switch (id) {
      case 'select':
        return (
          <input
            type="checkbox"
            checked={selected}
            aria-label={t('proxies.selectRow', { name: c.name })}
            onChange={() => h.onToggleCheck(row.id)}
            onClick={(e) => e.stopPropagation()}
            className="cq-check"
          />
        );
      case 'status':
        return (
          <span className="flex items-center gap-2">
            <StatusDot tone={tone} pulse={isTransitional(s.state)} />
            <span className={cn('truncate', tone === 'danger' && 'text-danger', tone === 'warn' && 'text-warn', tone === 'idle' && 'text-fg-subtle')}>
              {t(`health.${s.state}`)}
            </span>
            {s.state === 'failed' && s.next_retry_at != null && <RetryHint at={s.next_retry_at} className="truncate text-xs text-fg-subtle" />}
          </span>
        );
      case 'name':
        return (
          <span className="min-w-0">
            <span className="block truncate font-medium" title={c.name}>{c.name}</span>
          </span>
        );
      case 'group':
        return groupName ? <span className="truncate text-fg-muted" title={groupName}>{groupName}</span> : <span className="text-fg-subtle">–</span>;
      case 'country':
        return s.exit?.country ? (
          <span className="@container flex w-full min-w-0 items-center gap-2" title={countryName(s.exit.country, lang)}>
            <CountryBadge code={s.exit.country} />
            <span className="min-w-0 flex-1 truncate text-fg-muted @max-[70px]:hidden">{countryName(s.exit.country, lang)}</span>
          </span>
        ) : (
          <span className="text-fg-subtle">–</span>
        );
      case 'endpoint':
        return (
          <span className="flex min-w-0 items-center gap-1.5">
            <span className="mono selectable truncate" title={endpoint}>{endpoint}</span>
            {c.allow_external && <Badge tone="warn" className="px-1">ext</Badge>}
          </span>
        );
      case 'exit_ip':
        return s.exit?.ip ? (
          <span className="flex min-w-0 items-center gap-1.5">
            <span className="mono selectable truncate text-fg-muted" title={s.exit.ip}>{s.exit.ip}</span>
            <ExitUniqueMark unique={s.exit_unique} />
          </span>
        ) : (
          <span className="text-fg-subtle">–</span>
        );
      case 'latency':
        return <LatencyPill ms={s.latency_ms} />;
      case 'uptime':
        return <span className="mono text-fg-muted">{formatUptime(s.uptime_secs)}</span>;
      case 'protocol':
        return <span className="mono text-xs text-fg-muted">{t(`proxies.protocol.${c.protocol}`)}</span>;
      case 'connections':
        return <span className="mono text-fg-muted">{s.active_connections}</span>;
      case 'traffic':
        return (
          <span className="mono truncate text-xs text-fg-muted">
            {formatBytes(s.bytes_in)} / {formatBytes(s.bytes_out)}
          </span>
        );
      case 'last_check':
        return <span className="mono text-xs text-fg-muted">{s.last_check ? formatAgo(s.last_check) : '–'}</span>;
      case 'actions':
        return (
          <span className="flex items-center justify-end gap-0.5">
            {canStart(s.state) ? (
              <IconButton size="sm" tone="accent" label={t('proxies.start')} icon={<Play size={13} />} onClick={(e) => { e.stopPropagation(); h.onStart(row.id); }} />
            ) : (
              <IconButton size="sm" label={t('proxies.stop')} icon={<Square size={12} />} disabled={!running} onClick={(e) => { e.stopPropagation(); h.onStop(row.id); }} />
            )}
            <IconButton size="sm" label={t('proxies.rotate.action')} icon={<RefreshCw size={13} />} disabled={!serving} onClick={(e) => { e.stopPropagation(); h.onRotate(row.id); }} />
            <DropdownMenu
              trigger={<IconButton size="sm" label={t('common.more')} icon={<MoreHorizontal size={14} />} onClick={(e) => e.stopPropagation()} />}
              entries={entries()}
            />
          </span>
        );
      default:
        return null;
    }
  };

  return (
    <ContextMenu entries={entries}>
      <div
        role="row"
        aria-rowindex={index + 2}
        aria-selected={selected}
        data-index={index}
        data-active={active || undefined}
        data-dup={dup || undefined}
        onClick={(e) => h.onClick(row.id, e)}
        onDoubleClick={() => h.onEdit(row.id)}
        onContextMenu={() => h.onContext(row.id)}
        style={{ transform: `translateY(${top}px)`, height, gridTemplateColumns: template, minWidth }}
        className={cn(
          'group absolute top-0 left-0 grid w-full items-center border-b border-line px-2 text-base',
          selected ? 'bg-selected' : dup ? 'bg-warn-soft hover:bg-hover' : 'hover:bg-hover',
          active && 'shadow-[inset_2px_0_0_var(--c-accent)]',
        )}
      >
        {columns.map((id) => (
          <div
            key={id}
            role="gridcell"
            className={cn('flex min-w-0 items-center px-1.5', COLUMN_META[id].align === 'right' && 'justify-end')}
          >
            {cell(id)}
          </div>
        ))}
      </div>
    </ContextMenu>
  );
}

export const ProxyRowView = memo(ProxyRowViewImpl);
