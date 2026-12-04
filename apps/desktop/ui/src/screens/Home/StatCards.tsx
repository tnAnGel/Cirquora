import type { ReactNode } from 'react';
import { Flag, Gauge, Layers } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { CountryBadge, cn } from '@/components/ui';
import { countryName, latencyTone } from '@/lib/format';
import { latencyClass } from './model';

export interface StatData {
  /** Live / total in the current mode (lanes in system mode, running proxies in pool mode). */
  alive: number;
  total: number;
  countries: string[];
  latencyMs: number | null;
  /** Nothing measured yet (disconnected): show dashes, not zeros that look like data. */
  idle: boolean;
}

function Card({ icon, label, children, sub }: { icon: ReactNode; label: string; children: ReactNode; sub?: ReactNode }) {
  return (
    <div className="flex min-w-0 items-start gap-3 rounded-lg border border-line bg-surface p-3.5">
      <span aria-hidden className="flex h-9 w-9 shrink-0 items-center justify-center rounded-md bg-accent-soft text-accent-text">
        {icon}
      </span>
      <div className="min-w-0 flex-1">
        <div className="text-sm text-fg-muted">{label}</div>
        <div className="mt-0.5 text-[22px] leading-7 font-semibold tracking-tight">{children}</div>
        {sub && <div className="mt-0.5 text-sm text-fg-muted">{sub}</div>}
      </div>
    </div>
  );
}

const MAX_BADGES = 6;
const TIER_KEY = { good: 'home.latencyGood', fair: 'home.latencyFair', poor: 'home.latencyPoor', none: '' } as const;

export function StatCards({ data, pool }: { data: StatData; pool: boolean }) {
  const { t, i18n } = useTranslation();
  const tier = latencyTone(data.latencyMs);
  const shown = data.countries.slice(0, MAX_BADGES);
  const names = data.countries.map((c) => countryName(c, i18n.language));
  return (
    <section aria-label={t('home.stats')} className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-3">
      <Card icon={<Layers size={17} />} label={t(pool ? 'home.proxies' : 'home.lanes')} sub={data.idle ? undefined : t('home.ofTotal', { total: data.total })}>
        <span className="tnum" data-testid="stat-alive">
          {data.idle ? '–' : data.alive}
        </span>
      </Card>
      <Card
        icon={<Flag size={17} />}
        label={t('home.countries')}
        sub={data.countries.length > 0 ? <span className="block truncate" title={names.join(', ')}>{names.join(', ')}</span> : undefined}
      >
        {data.countries.length === 0 ? (
          <span className="text-fg-subtle">–</span>
        ) : (
          <span className="flex flex-wrap items-center gap-1" data-testid="stat-countries">
            {shown.map((c, i) => (
              <span key={c} title={names[i]}>
                <CountryBadge code={c} />
                <span className="sr-only">{names[i]}</span>
              </span>
            ))}
            {data.countries.length > shown.length && <span className="text-sm font-normal text-fg-muted">+{data.countries.length - shown.length}</span>}
          </span>
        )}
      </Card>
      <Card icon={<Gauge size={17} />} label={t('home.latency')} sub={tier !== 'none' ? t(TIER_KEY[tier]) : undefined}>
        <span className={cn('tnum', latencyClass(data.latencyMs))} data-testid="stat-latency" data-tone={tier}>
          {data.latencyMs == null ? '–' : `${data.latencyMs} ms`}
        </span>
      </Card>
    </section>
  );
}
