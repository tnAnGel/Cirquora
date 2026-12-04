import { forwardRef, useRef } from 'react';
import { ChevronDown, Columns3, FileText, Globe, Layers, ListChecks, MoreHorizontal, Play, SlidersHorizontal, RefreshCw, RotateCw, Square, Trash2, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button, DropdownMenu, IconButton, Popover, SearchInput, Select, cn } from '@/components/ui';
import type { MenuEntry, SelectOption } from '@/components/ui';
import { useUiStore } from '@/store/uiStore';
import { useAppStore } from '@/store/appStore';
import type { OptionalColumn, StatusFilter } from '@/store/uiStore';
import { countryName } from '@/lib/format';
import type { GroupConfig } from '@/api/types';
import { OPTIONAL_COLUMNS } from './columns';
import { NewProxyButton } from './NewProxyButton';
import { useElementWidth } from '@/lib/useElementWidth';
import { activeFilterCount, toolbarLayout } from '@/lib/toolbarLayout';

export interface BulkActions {
  start: () => void;
  stop: () => void;
  restart: () => void;
  rotate: () => void;
  rotateAll: () => void;
  exportPool: () => void;
  remove: () => void;
  startAll: () => void;
  stopAll: () => void;
}

export const ProxyToolbar = forwardRef<
  HTMLInputElement,
  {
    groups: GroupConfig[];
    countries: string[];
    selectedCount: number;
    bulk: BulkActions;
    onNew: () => void;
    onNewGroup: () => void;
  }
>(function ProxyToolbar({ groups, countries, selectedCount, bulk, onNew, onNewGroup }, ref) {
  const rootRef = useRef<HTMLDivElement>(null);
  const layout = toolbarLayout(useElementWidth(rootRef));
  const { t } = useTranslation();
  const filters = useUiStore((s) => s.filters);
  const setFilters = useUiStore((s) => s.setFilters);
  const columns = useUiStore((s) => s.columns);
  const setColumn = useUiStore((s) => s.setColumn);
  const lang = useAppStore((s) => s.lang);

  const statusOptions: SelectOption[] = [
    { value: 'all', label: t('proxies.allStatuses') },
    { value: 'running', label: t('proxies.running') },
    { value: 'problem', label: t('proxies.problem') },
    { value: 'stopped', label: t('proxies.stopped') },
  ];
  const countryOptions: SelectOption[] = [
    { value: '__all', label: t('proxies.allCountries') },
    ...countries.map((c) => ({ value: c, label: `${c}  ${countryName(c, lang)}`, text: countryName(c, lang) })),
  ];
  const groupOptions: SelectOption[] = [
    { value: '__all', label: t('proxies.allGroups') },
    { value: '__none', label: t('proxies.noGroup') },
    ...groups.map((g) => ({ value: g.id, label: g.name, text: g.name })),
  ];

  const bulkEntries: MenuEntry[] = [
    { label: t('proxies.startSelected'), icon: <Play size={13} />, disabled: selectedCount === 0, onSelect: bulk.start },
    { label: t('proxies.stopSelected'), icon: <Square size={13} />, disabled: selectedCount === 0, onSelect: bulk.stop },
    { label: t('proxies.restartSelected'), icon: <RotateCw size={13} />, disabled: selectedCount === 0, onSelect: bulk.restart },
    { label: t('proxies.rotateSelected'), icon: <RefreshCw size={13} />, disabled: selectedCount === 0, onSelect: bulk.rotate },
    { label: t('proxies.deleteSelected'), icon: <Trash2 size={13} />, danger: true, disabled: selectedCount === 0, onSelect: bulk.remove },
    { kind: 'separator' },
    { label: t('proxies.rotateAll'), icon: <RefreshCw size={13} />, onSelect: bulk.rotateAll },
    { label: selectedCount > 0 ? t('proxies.exportSelected') : t('proxies.exportAll'), icon: <FileText size={13} />, onSelect: bulk.exportPool },
    { kind: 'separator' },
    { label: t('proxies.startAll'), icon: <Play size={13} />, onSelect: bulk.startAll },
    { label: t('proxies.stopAll'), icon: <Square size={13} />, onSelect: bulk.stopAll },
  ];
  const columnEntries: MenuEntry[] = OPTIONAL_COLUMNS.map((c) => ({
    kind: 'checkbox' as const,
    label: t(`proxies.col.${c}`),
    checked: columns[c],
    onSelect: () => setColumn(c as OptionalColumn, !columns[c]),
  }));

  const nActive = activeFilterCount(filters);
  const filtered = !!filters.search || nActive > 0;
  const clearAll = () => setFilters({ search: '', status: 'all', country: '', group: '' });
  const { filters: tier, iconOnly } = layout;

  const filterSelects = (mode: 'full' | 'compact' | 'stack') => {
    const compact = mode === 'compact';
    const stack = mode === 'stack';
    const cls = (w: string) => (stack ? 'w-full' : compact ? undefined : w);
    return (
      <>
        <Select label={t('proxies.statusFilter')} icon={<ListChecks size={13} />} className={cls('w-[148px]')} compact={compact} active={filters.status !== 'all'} value={filters.status} onChange={(v) => setFilters({ status: v as StatusFilter })} options={statusOptions} />
        <Select label={t('proxies.countryFilter')} icon={<Globe size={13} />} className={cls('w-[152px]')} compact={compact} active={!!filters.country} value={filters.country || '__all'} onChange={(v) => setFilters({ country: v === '__all' ? '' : v })} options={countryOptions} />
        <Select label={t('proxies.groupFilter')} icon={<Layers size={13} />} className={cls('w-[148px]')} compact={compact} active={!!filters.group} value={filters.group || '__all'} onChange={(v) => setFilters({ group: v === '__all' ? '' : v })} options={groupOptions} />
      </>
    );
  };

  return (
    <div ref={rootRef} className="flex h-12 shrink-0 flex-nowrap items-center gap-2 overflow-hidden border-b border-line px-3">
      <SearchInput ref={ref} value={filters.search} onChange={(v) => setFilters({ search: v })} placeholder={t('proxies.search')} clearLabel={t('common.clear')} />
      {tier === 'popover' ? (
        <Popover
          trigger={
            <Button aria-label={t('proxies.filters')} className={cn('relative !w-8 shrink-0 !px-0', nActive > 0 && 'border-accent-line text-accent-text')}>
              <SlidersHorizontal size={14} aria-hidden />
              {nActive > 0 && <span aria-hidden className="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-accent" />}
            </Button>
          }
        >
          <div className="flex flex-col gap-2">
            <div className="text-sm font-medium text-fg-muted">{t('proxies.filters')}</div>
            {filterSelects('stack')}
            {nActive > 0 && (
              <Button size="sm" variant="ghost" onClick={clearAll}>
                <X size={12} aria-hidden /> {t('proxies.clearFilters')}
              </Button>
            )}
          </div>
        </Popover>
      ) : (
        filterSelects(tier)
      )}
      {filtered && tier !== 'popover' ? (
        <IconButton label={t('proxies.clearFilters')} icon={<X size={14} />} onClick={clearAll} />
      ) : null}

      <div className="min-w-0 flex-1" />
      <DropdownMenu
        entries={bulkEntries}
        trigger={
          iconOnly ? (
            <IconButton label={t('proxies.bulkShort')} icon={<MoreHorizontal size={15} />} className={cn('!h-8 !w-8 border border-line-strong', selectedCount > 0 && 'border-accent-line')} />
          ) : (
            <Button className={cn('shrink-0', selectedCount > 0 && 'border-accent-line')}>
              {t('proxies.bulkShort')} <ChevronDown size={12} aria-hidden />
            </Button>
          )
        }
      />
      <DropdownMenu entries={columnEntries} trigger={<IconButton label={t('proxies.columns')} icon={<Columns3 size={15} />} className="!h-8 !w-8" />} />
      <NewProxyButton onNew={onNew} onNewGroup={onNewGroup} iconOnly={iconOnly} />
    </div>
  );
});
