import { useCallback, useEffect, useMemo, useRef } from 'react';
import type { KeyboardEvent, MouseEvent, RefObject } from 'react';
import { getCoreRowModel, useReactTable } from '@tanstack/react-table';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, ArrowUp } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { cn } from '@/components/ui';
import type { RowRef } from '@/lib/filters';
import { useUiStore } from '@/store/uiStore';
import type { SortKey } from '@/store/uiStore';
import { toast } from '@/store/toastStore';
import { useAppStore } from '@/store/appStore';
import { AUTO_HIDE_ORDER, COLUMN_META, columns, OPTIONAL_COLUMNS } from './columns';
import { useElementWidth } from '@/lib/useElementWidth';
import type { ColumnId } from './columns';
import { ProxyRowView } from './ProxyRowView';
import type { RowHandlers } from './ProxyRowView';

export const ROW_HEIGHT = 36;

export interface TableActions {
  start: (ids: string[]) => void;
  stop: (ids: string[], opts?: { confirm?: boolean; all?: boolean }) => void;
  restart: (ids: string[]) => void;
  rotate: (ids: string[]) => void;
  exportPool: (scope: 'selected' | 'all') => void;
  remove: (ids: string[], name?: string) => void;
  edit: (id: string) => void;
}

async function copyText(text: string, ok: string, fail: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast.success(ok);
  } catch {
    toast.error(fail);
  }
}

export function ProxyTable({
  rows,
  groupName,
  actions,
  rowsRef,
}: {
  rows: RowRef[];
  groupName: (id: string | null) => string;
  actions: TableActions;
  rowsRef: RefObject<RowRef[]>;
}) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const columnPrefs = useUiStore((s) => s.columns);
  const sort = useUiStore((s) => s.sort);
  const setSort = useUiStore((s) => s.setSort);
  const selected = useUiStore((s) => s.selected);
  const activeId = useUiStore((s) => s.activeId);
  const scrollRef = useRef<HTMLDivElement>(null);

  const width = useElementWidth(scrollRef);
  const visibility = useMemo(() => {
    const v: Record<string, boolean> = {};
    for (const c of OPTIONAL_COLUMNS) v[c] = columnPrefs[c];
    // Responsive: drop low-priority columns until the rest fit (width 0 = not measured yet).
    if (width > 0) {
      const on = (id: ColumnId) => id === 'select' || id === 'actions' || v[id] !== false;
      const need = () => (Object.keys(COLUMN_META) as ColumnId[]).filter(on).reduce((a, id) => a + COLUMN_META[id].min, 16);
      for (const id of AUTO_HIDE_ORDER) {
        if (need() <= width) break;
        v[id] = false;
      }
    }
    return v;
  }, [columnPrefs, width]);

  // TanStack Table owns the column model (visibility) and the row model; sorting is applied upstream
  // (null-last, numeric-aware) so it is `manual`.
  const table = useReactTable({
    data: rows,
    columns,
    state: { columnVisibility: visibility },
    getRowId: (r) => r.id,
    getCoreRowModel: getCoreRowModel(),
    manualSorting: true,
  });
  const visibleIds = table.getVisibleLeafColumns().map((c) => c.id as ColumnId);
  const idsKey = visibleIds.join(',');
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const visible = useMemo(() => visibleIds, [idsKey]);
  const template = useMemo(() => visible.map((id) => COLUMN_META[id].track).join(' '), [visible]);
  const minWidth = useMemo(() => visible.reduce((a, id) => a + COLUMN_META[id].min, 16), [visible]);
  const tableRows = table.getRowModel().rows;

  const virt = useVirtualizer({
    count: tableRows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 14,
  });

  const selectedCount = Object.keys(selected).length;

  // Keep the active row in view when moved by keyboard / inspector.
  useEffect(() => {
    if (!activeId) return;
    const i = rowsRef.current.findIndex((r) => r.id === activeId);
    if (i >= 0) virt.scrollToIndex(i, { align: 'auto' });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeId]);

  const handlers = useMemo<RowHandlers>(() => {
    const ui = () => useUiStore.getState();
    const idx = (id: string) => rowsRef.current.findIndex((r) => r.id === id);
    const bulkIds = () => Object.keys(ui().selected);
    return {
      onClick: (id: string, e: MouseEvent) => {
        const s = ui();
        if (e.shiftKey && s.anchorId) {
          const a = idx(s.anchorId);
          const b = idx(id);
          if (a >= 0 && b >= 0) {
            const [lo, hi] = a < b ? [a, b] : [b, a];
            s.setSelection(rowsRef.current.slice(lo, hi + 1).map((r) => r.id), id);
            return;
          }
        }
        if (e.metaKey || e.ctrlKey) {
          s.toggleSelected(id);
          const n = Object.keys(ui().selected);
          s.setActive(n.length === 1 ? n[0]! : n.length === 0 ? null : id);
          s.setAnchor(id);
          return;
        }
        s.setSelection([id], id);
        s.setAnchor(id);
      },
      onToggleCheck: (id) => {
        const s = ui();
        s.toggleSelected(id);
        const n = Object.keys(ui().selected);
        s.setActive(n.length === 1 ? n[0]! : n.length === 0 ? null : s.activeId);
        s.setAnchor(id);
      },
      onContext: (id) => {
        const s = ui();
        if (!s.selected[id]) {
          s.setSelection([id], id);
          s.setAnchor(id);
        }
      },
      onStart: (id) => actions.start([id]),
      onStop: (id) => actions.stop([id]),
      onRestart: (id) => actions.restart([id]),
      onRotate: (id) => actions.rotate([id]),
      onEdit: (id) => actions.edit(id),
      onDelete: (id) => actions.remove([id], rowsRef.current.find((r) => r.id === id)?.config.name),
      onCopy: (text) => void copyText(text, t('proxies.endpointCopied'), t('common.copyFailed')),
      onBulk: (op) => {
        const ids = bulkIds();
        if (op === 'start') actions.start(ids);
        else if (op === 'stop') actions.stop(ids, { confirm: ids.length > 1 });
        else if (op === 'restart') actions.restart(ids);
        else if (op === 'rotate') actions.rotate(ids);
        else if (op === 'export') actions.exportPool('selected');
        else actions.remove(ids);
      },
    };
  }, [actions, rowsRef, t]);

  const onKeyDown = useCallback(
    (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (['INPUT', 'BUTTON'].includes(target.tagName) && e.key !== 'Escape' && e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
      const ui = useUiStore.getState();
      const list = rowsRef.current;
      if (list.length === 0) return;
      const cur = ui.activeId ? list.findIndex((r) => r.id === ui.activeId) : -1;
      const go = (i: number) => {
        const r = list[Math.max(0, Math.min(list.length - 1, i))]!;
        if (e.shiftKey && ui.anchorId) {
          const a = list.findIndex((x) => x.id === ui.anchorId);
          const b = list.indexOf(r);
          const [lo, hi] = a < b ? [a, b] : [b, a];
          ui.setSelection(list.slice(lo, hi + 1).map((x) => x.id), r.id);
        } else {
          ui.setSelection([r.id], r.id);
          ui.setAnchor(r.id);
        }
      };
      switch (e.key) {
        case 'ArrowDown': e.preventDefault(); go(cur + 1); break;
        case 'ArrowUp': e.preventDefault(); go(cur < 0 ? 0 : cur - 1); break;
        case 'Home': e.preventDefault(); go(0); break;
        case 'End': e.preventDefault(); go(list.length - 1); break;
        case 'PageDown': e.preventDefault(); go(cur + 10); break;
        case 'PageUp': e.preventDefault(); go(cur - 10); break;
        case ' ':
          if (ui.activeId) { e.preventDefault(); handlers.onToggleCheck(ui.activeId); }
          break;
        case 'Enter':
          if (ui.activeId) { e.preventDefault(); actions.edit(ui.activeId); }
          break;
        case 'Delete':
        case 'Backspace': {
          const ids = Object.keys(ui.selected);
          const del = ids.length ? ids : ui.activeId ? [ui.activeId] : [];
          if (del.length) { e.preventDefault(); actions.remove(del, list.find((r) => r.id === del[0])?.config.name); }
          break;
        }
        case 'a':
          if (e.metaKey || e.ctrlKey) { e.preventDefault(); ui.setSelection(list.map((r) => r.id)); }
          break;
        case 'Escape':
          if (selectedCount > 0 || ui.activeId) { e.stopPropagation(); ui.clearSelection(); }
          break;
      }
    },
    [actions, handlers, rowsRef, selectedCount],
  );

  const allSelected = tableRows.length > 0 && tableRows.every((r) => selected[r.id]);
  const someSelected = !allSelected && tableRows.some((r) => selected[r.id]);

  return (
    <div
      ref={scrollRef}
      role="grid"
      aria-label={t('proxies.tableLabel')}
      aria-rowcount={tableRows.length + 1}
      aria-multiselectable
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
          {visible.map((id) => {
            const m = COLUMN_META[id];
            const label = id === 'select' ? '' : t(`proxies.col.${id}`);
            if (id === 'select') {
              return (
                <div key={id} role="columnheader" className="flex items-center px-1.5">
                  <input
                    type="checkbox"
                    aria-label={t('proxies.selectAll')}
                    checked={allSelected}
                    ref={(el) => { if (el) el.indeterminate = someSelected; }}
                    onChange={() => {
                      const ui = useUiStore.getState();
                      if (allSelected) ui.setSelection([]);
                      else ui.setSelection(rowsRef.current.map((r) => r.id));
                    }}
                    className="cq-check"
                  />
                </div>
              );
            }
            const sortable = m.sort;
            const isSorted = sortable && sort.key === sortable;
            return (
              <div
                key={id}
                role="columnheader"
                aria-sort={isSorted ? (sort.dir === 'asc' ? 'ascending' : 'descending') : undefined}
                className={cn('flex min-w-0 items-center px-1.5', m.align === 'right' && 'justify-end')}
              >
                {sortable ? (
                  <button
                    type="button"
                    title={t('proxies.sortBy', { col: label })}
                    onClick={() => setSort(sortable as SortKey)}
                    className={cn('inline-flex items-center gap-1 rounded-sm uppercase hover:text-fg', isSorted && 'text-fg')}
                  >
                    {label}
                    {isSorted && (sort.dir === 'asc' ? <ArrowUp size={11} aria-hidden /> : <ArrowDown size={11} aria-hidden />)}
                  </button>
                ) : (
                  <span className={id === 'actions' ? 'sr-only' : ''}>{label}</span>
                )}
              </div>
            );
          })}
        </div>

        <div role="rowgroup" style={{ height: virt.getTotalSize(), position: 'relative' }}>
          {virt.getVirtualItems().map((v) => {
            const row = tableRows[v.index]!;
            const r = row.original;
            return (
              <ProxyRowView
                key={r.id}
                row={r}
                index={v.index}
                top={v.start}
                height={ROW_HEIGHT}
                selected={!!selected[r.id]}
                active={activeId === r.id}
                multi={selectedCount > 1}
                columns={visible}
                template={template}
                minWidth={minWidth}
                groupName={groupName(r.config.group)}
                lang={lang}
                handlers={handlers}
              />
            );
          })}
        </div>
      </div>
    </div>
  );
}
