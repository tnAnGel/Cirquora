import { useMemo, useState } from 'react';
import { AlertTriangle, ArrowDown, ArrowUp, Check, Globe, ListChecks, Pencil, Plus, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useCountries, useDeleteGeoProfile, useGeoProfiles, useGroups } from '@/api/hooks';
import type { GeoPolicy, GeoProfile } from '@/api/types';
import { Badge, Button, CountryBadge, EmptyState, ErrorState, IconButton, SearchInput, Select, cn } from '@/components/ui';
import { useAppStore } from '@/store/appStore';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { askConfirm } from '@/store/confirmStore';
import { toast } from '@/store/toastStore';
import { buildCountryRows, exitCounts, filterCountryRows, sortCountryRows } from '@/lib/geo';
import type { AvailFilter, CountrySort, CountrySortKey } from '@/lib/geo';
import { useGeoipView } from '@/lib/geoip';
import { capacityHint, poolCapacity } from './capacity';
import { ApplyDialog, ProfileDialog } from './GeoProfileDialogs';

function PolicySummary({ p }: { p: GeoPolicy }) {
  const { t } = useTranslation();
  return (
    <span className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-fg-muted">
      {p.allow.length > 0 && <span><span className="text-fg-subtle">{t('geo.allow')}</span> <span className="mono">{p.allow.join(' ')}</span></span>}
      {p.exclude.length > 0 && <span><span className="text-fg-subtle">{t('geo.exclude')}</span> <span className="mono">{p.exclude.join(' ')}</span></span>}
      {p.strict && <Badge tone="warn">{t('geo.strictShort')}</Badge>}
    </span>
  );
}

function CapacityCell({ code, name, available, endpoints, exitIps }: { code: string; name: string; available: boolean; endpoints: number; exitIps?: number | null }) {
  const { t } = useTranslation();
  const h = capacityHint(available, endpoints, code, exitIps);
  const tip = h.max === 0 ? t('locations.capacityNone') : h.over ? `${t('locations.capacityOver')}. ${t('locations.capacityTip', { name, max: h.max, used: h.used })}` : t('locations.capacityTip', { name, max: h.max, used: h.used });
  const pct = h.max === 0 ? 0 : Math.min(100, Math.round((h.used / h.max) * 100));
  return (
    <span role="cell" className="w-[132px] shrink-0 max-[620px]:hidden" title={tip}>
      {h.max === 0 ? (
        <span className="text-xs text-fg-subtle">{t('locations.capacityNone')}</span>
      ) : (
        <span className="flex items-center gap-2" aria-label={tip}>
          <span className="h-1.5 w-12 shrink-0 overflow-hidden rounded-full bg-surface-2" aria-hidden>
            <span className={cn('block h-full rounded-full', h.over ? 'bg-warn' : 'bg-accent')} style={{ width: `${pct}%` }} />
          </span>
          <span className={cn('tnum text-xs whitespace-nowrap', h.over ? 'text-warn' : 'text-fg-muted')}>{t('locations.capacityValue', { used: h.used, max: h.max })}</span>
          <span className="sr-only">{t('locations.capacityEstimate')}</span>
        </span>
      )}
    </span>
  );
}

function SortHeader({ k, sort, onSort, children, className }: { k: CountrySortKey; sort: CountrySort; onSort: (k: CountrySortKey) => void; children: string; className?: string }) {
  const active = sort.key === k;
  return (
    <div role="columnheader" aria-sort={active ? (sort.dir === 'asc' ? 'ascending' : 'descending') : 'none'} className={className}>
      <button type="button" onClick={() => onSort(k)} className={cn('inline-flex items-center gap-1 rounded-sm text-xs font-medium tracking-wide uppercase hover:text-fg', active ? 'text-fg' : 'text-fg-subtle')}>
        {children}
        {active && (sort.dir === 'asc' ? <ArrowUp size={11} aria-hidden /> : <ArrowDown size={11} aria-hidden />)}
      </button>
    </div>
  );
}

export function LocationsScreen() {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const countriesQ = useCountries();
  const geoNotice = useGeoipView().notice;
  const profilesQ = useGeoProfiles();
  const groupsQ = useGroups();
  const delProfile = useDeleteGeoProfile();
  const statuses = useProxyStore((s) => s.statuses);
  const configsMap = useProxyStore((s) => s.configs);
  const order = useProxyStore((s) => s.order);
  const selectedMap = useUiStore((s) => s.selected);
  const setFilters = useUiStore((s) => s.setFilters);
  const setScreen = useUiStore((s) => s.setScreen);

  const [q, setQ] = useState('');
  const [avail, setAvail] = useState<AvailFilter>('all');
  const [sort, setSort] = useState<CountrySort>({ key: 'name', dir: 'asc' });
  const [picked, setPicked] = useState<Record<string, true>>({});
  const [profileDialog, setProfileDialog] = useState<{ editing: GeoProfile | null; initial?: GeoPolicy } | null>(null);
  const [applying, setApplying] = useState<GeoProfile | null>(null);

  const countries = countriesQ.data;
  const counts = useMemo(() => exitCounts(Object.values(statuses)), [statuses]);
  const rows = useMemo(() => buildCountryRows(countries ?? [], counts, lang), [countries, counts, lang]);
  const english = useMemo(() => new Map((countries ?? []).map((c) => [c.code, c.name])), [countries]);
  const shown = useMemo(() => sortCountryRows(filterCountryRows(rows, q, avail, english), sort), [rows, q, avail, sort, english]);
  const availableCount = rows.filter((r) => r.available).length;
  const profiles = useMemo(() => profilesQ.data ?? [], [profilesQ.data]);
  const groups = useMemo(() => groupsQ.data ?? [], [groupsQ.data]);
  const allConfigs = useMemo(() => order.map((id) => configsMap[id]).filter((c): c is NonNullable<typeof c> => !!c), [order, configsMap]);
  const selectedIds = useMemo(() => Object.keys(selectedMap).filter((id) => configsMap[id]), [selectedMap, configsMap]);

  const pickedCodes = Object.keys(picked);
  const allShownPicked = shown.length > 0 && shown.every((r) => picked[r.code]);
  const onSort = (key: CountrySortKey) => setSort((s) => (s.key === key ? { key, dir: s.dir === 'asc' ? 'desc' : 'asc' } : { key, dir: key === 'endpoints' ? 'desc' : 'asc' }));
  const togglePick = (code: string) =>
    setPicked((p) => {
      const n = { ...p };
      if (n[code]) delete n[code];
      else n[code] = true;
      return n;
    });
  const toggleAll = () =>
    setPicked((p) => {
      const n = { ...p };
      for (const r of shown) {
        if (allShownPicked) delete n[r.code];
        else n[r.code] = true;
      }
      return n;
    });

  const removeProfile = (p: GeoProfile) =>
    askConfirm({
      title: t('locations.profiles.deleteTitle', { name: p.name }),
      body: t('locations.profiles.deleteBody'),
      confirmLabel: t('common.delete'),
      destructive: true,
      run: async () => {
        try {
          await delProfile.mutateAsync(p.id);
          toast.success(t('locations.profiles.deleted'));
        } catch (e) {
          toast.error(t('locations.profiles.deleteFailed'), (e as { message?: string }).message);
        }
      },
    });

  const showInProxies = (code: string) => {
    setFilters({ country: code, status: 'all', search: '', group: '' });
    setScreen('proxies');
  };

  const unknown = countriesQ.isError;
  const noneAvailable = !unknown && !!countries && countries.length > 0 && availableCount === 0;
  const emptyList = !unknown && !!countries && countries.length === 0;

  const availOptions = [
    { value: 'all', label: t('locations.filter.all') },
    { value: 'available', label: t('locations.filter.available') },
    { value: 'unavailable', label: t('locations.filter.unavailable') },
    { value: 'in_use', label: t('locations.filter.inUse') },
  ];

  return (
    <div className="flex h-full min-h-0 max-[900px]:flex-col max-[900px]:overflow-y-auto">
      <section aria-label={t('locations.countries')} className="flex min-w-0 flex-1 flex-col max-[900px]:min-h-[420px]">
        <div className="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2">
          <SearchInput value={q} onChange={setQ} placeholder={t('locations.search')} clearLabel={t('common.clear')} />
          <Select label={t('locations.filter.label')} icon={<ListChecks size={13} />} className="w-[160px]" value={avail} onChange={(v) => setAvail(v as AvailFilter)} options={availOptions} />
          <span className="tnum ml-auto text-sm text-fg-muted" aria-live="polite">
            {rows.length > 0 ? t('locations.count', { shown: shown.length, total: rows.length, available: availableCount }) : ''}
          </span>
        </div>

        {geoNotice && (
          <div role="status" data-testid="geoip-banner" className={cn('flex items-center gap-2.5 border-b border-line px-3 py-2 text-sm', geoNotice.tone === 'warn' ? 'bg-warn-soft' : 'bg-info-soft')}>
            <span className="min-w-0 flex-1">
              <span className="font-medium">{geoNotice.label}</span>
              <span className="text-fg-muted"> {geoNotice.tone === 'warn' ? t('geoip.unavailableHint') : t('geoip.automaticHint')}</span>
              {geoNotice.detail && <span className="selectable mono mt-0.5 block text-xs text-fg-subtle">{geoNotice.detail}</span>}
            </span>
          </div>
        )}
        {unknown && (
          <div role="alert" className="flex items-start gap-2.5 border-b border-line bg-warn-soft px-3 py-2 text-sm">
            <AlertTriangle size={15} className="mt-0.5 shrink-0 text-warn" aria-hidden />
            <div className="min-w-0 flex-1">
              <div className="font-medium">{t('locations.unknown.title')}</div>
              <div className="text-fg-muted">{t('locations.unknown.body')}</div>
              {countriesQ.error && <div className="selectable mono mt-0.5 text-xs text-fg-subtle">{(countriesQ.error as { message?: string }).message}</div>}
            </div>
            <Button size="sm" onClick={() => void countriesQ.refetch()}>{t('common.retry')}</Button>
          </div>
        )}
        {noneAvailable && (
          <div role="alert" className="flex items-start gap-2.5 border-b border-line bg-warn-soft px-3 py-2 text-sm">
            <AlertTriangle size={15} className="mt-0.5 shrink-0 text-warn" aria-hidden />
            <div>
              <div className="font-medium">{t('locations.noneAvailable.title')}</div>
              <div className="text-fg-muted">{t('locations.noneAvailable.body')}</div>
            </div>
          </div>
        )}

        {pickedCodes.length > 0 && (
          <div className="flex items-center gap-2 border-b border-line bg-accent-soft px-3 py-1.5 text-sm" role="status">
            <span className="tnum">{t('proxies.selected', { count: pickedCodes.length })}</span>
            <Button size="sm" onClick={() => setProfileDialog({ editing: null, initial: { allow: pickedCodes, exclude: [], strict: false } })}>{t('locations.fromSelection.allow')}</Button>
            <Button size="sm" onClick={() => setProfileDialog({ editing: null, initial: { allow: [], exclude: pickedCodes, strict: false } })}>{t('locations.fromSelection.exclude')}</Button>
            <Button size="sm" variant="ghost" onClick={() => setPicked({})}>{t('proxies.clearSelection')}</Button>
          </div>
        )}

        {countriesQ.isLoading ? (
          <div aria-busy className="flex flex-col">{Array.from({ length: 8 }, (_, i) => <div key={i} className="flex h-9 items-center gap-4 border-b border-line px-4"><span className="cq-pulse h-2.5 w-40 rounded-sm bg-surface-2" /></div>)}</div>
        ) : unknown ? (
          <EmptyState icon={<Globe size={24} aria-hidden />} title={t('locations.unknown.empty')} body={t('locations.unknown.emptyBody')} />
        ) : emptyList ? (
          <EmptyState icon={<Globe size={24} aria-hidden />} title={t('locations.emptyList.title')} body={t('locations.emptyList.body')} />
        ) : shown.length === 0 ? (
          <EmptyState icon={<Globe size={24} aria-hidden />} title={t('locations.noMatch.title')} body={t('locations.noMatch.body')} action={<Button onClick={() => { setQ(''); setAvail('all'); }}>{t('proxies.noMatch.cta')}</Button>} />
        ) : (
          <div role="table" aria-label={t('locations.countries')} aria-rowcount={shown.length + 1} className="flex min-h-0 flex-1 flex-col">
            <div role="row" className="flex h-8 shrink-0 items-center gap-3 border-b border-line bg-surface px-3">
              <span role="columnheader" className="flex w-4 justify-center">
                <input type="checkbox" className="cq-check" aria-label={t('locations.selectAll')} checked={allShownPicked} onChange={toggleAll} />
              </span>
              <SortHeader k="name" sort={sort} onSort={onSort} className="min-w-0 flex-1">{t('locations.col.country')}</SortHeader>
              <SortHeader k="availability" sort={sort} onSort={onSort} className="w-[130px] shrink-0">{t('locations.col.exits')}</SortHeader>
              <SortHeader k="endpoints" sort={sort} onSort={onSort} className="w-[84px] shrink-0 text-right">{t('locations.col.endpoints')}</SortHeader>
              <span role="columnheader" title={t('locations.capacityEstimate')} className="w-[132px] shrink-0 text-xs font-medium tracking-wide whitespace-nowrap text-fg-subtle uppercase max-[620px]:hidden">{t('locations.col.capacity')}</span>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto">
              {shown.map((r, i) => (
                <div key={r.code} role="row" aria-rowindex={i + 2} className={cn('flex h-9 items-center gap-3 border-b border-line px-3 hover:bg-hover', picked[r.code] && 'bg-selected hover:bg-selected')}>
                  <span role="cell" className="flex w-4 justify-center">
                    <input type="checkbox" className="cq-check" aria-label={t('locations.selectCountry', { name: r.name })} checked={!!picked[r.code]} onChange={() => togglePick(r.code)} />
                  </span>
                  <span role="cell" className="flex min-w-0 flex-1 items-center gap-2.5">
                    <CountryBadge code={r.code} />
                    <span className="truncate" title={r.name}>{r.name}</span>
                  </span>
                  <span role="cell" className="w-[130px] shrink-0">
                    {r.available ? (
                      <Badge tone="ok"><Check size={11} aria-hidden />{t('locations.available')}</Badge>
                    ) : (
                      <Badge tone="warn">{t('locations.noExits')}</Badge>
                    )}
                  </span>
                  <span role="cell" className="w-[84px] shrink-0 text-right">
                    {r.endpoints > 0 ? (
                      <button type="button" onClick={() => showInProxies(r.code)} aria-label={t('locations.showInProxies', { count: r.endpoints, name: r.name })} className="tnum rounded-sm px-1.5 py-0.5 text-accent-text transition-colors hover:bg-hover hover:underline active:bg-pressed">{r.endpoints}</button>
                    ) : (
                      <span className="tnum text-fg-subtle">0</span>
                    )}
                  </span>
                  <CapacityCell code={r.code} name={r.name} available={r.available} endpoints={r.endpoints} exitIps={r.exit_ips} />
                </div>
              ))}
            </div>
          </div>
        )}
        {!unknown && availableCount > 0 && (
          <p className="border-t border-line px-3 py-1.5 text-xs text-fg-subtle">{t('locations.poolEstimate', { max: poolCapacity(rows), count: availableCount })}</p>
        )}
      </section>

      <aside aria-label={t('locations.profiles.title')} className="flex w-[320px] shrink-0 flex-col border-l border-line bg-surface max-[1000px]:w-[280px] max-[900px]:max-h-[360px] max-[900px]:w-full max-[900px]:border-t max-[900px]:border-l-0">
        <header className="flex h-10 shrink-0 items-center justify-between gap-2 border-b border-line pr-2 pl-3">
          <h2 className="text-base font-semibold">{t('locations.profiles.title')}</h2>
          <IconButton label={t('locations.profiles.new')} icon={<Plus size={15} />} onClick={() => setProfileDialog({ editing: null })} />
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto">
          {profilesQ.isError ? (
            <ErrorState title={t('locations.profiles.loadFailed')} error={profilesQ.error as never} onRetry={() => void profilesQ.refetch()} />
          ) : profiles.length === 0 && !profilesQ.isLoading ? (
            <EmptyState title={t('locations.profiles.empty.title')} body={t('locations.profiles.empty.body')} action={<Button onClick={() => setProfileDialog({ editing: null })}><Plus size={13} aria-hidden /> {t('locations.profiles.new')}</Button>} />
          ) : (
            <ul className="divide-y divide-line">
              {profiles.map((p) => (
                <li key={p.id} className="flex flex-col gap-1.5 px-3 py-2.5">
                  <div className="flex items-center gap-1">
                    <span className="min-w-0 flex-1 truncate font-medium">{p.name}</span>
                    <IconButton size="sm" label={`${t('common.edit')}: ${p.name}`} icon={<Pencil size={13} />} onClick={() => setProfileDialog({ editing: p })} />
                    <IconButton size="sm" label={`${t('common.delete')}: ${p.name}`} icon={<Trash2 size={13} />} tone="danger" onClick={() => removeProfile(p)} />
                  </div>
                  <PolicySummary p={p.policy} />
                  <div>
                    <Button size="sm" onClick={() => setApplying(p)}>{t('locations.profiles.apply')}</Button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>
        <p className="border-t border-line px-3 py-2 text-xs text-fg-subtle">{t('locations.profiles.hint')}</p>
      </aside>

      {profileDialog && (
        <ProfileDialog editing={profileDialog.editing} initial={profileDialog.initial} profiles={profiles} countries={countries} onClose={() => { setProfileDialog(null); setPicked({}); }} />
      )}
      {applying && <ApplyDialog profile={applying} groups={groups} configs={allConfigs} selectedIds={selectedIds} countries={countries} onClose={() => setApplying(null)} />}
    </div>
  );
}
