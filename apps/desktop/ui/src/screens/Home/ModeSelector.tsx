import { Monitor, Layers } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { cn } from '@/components/ui';
import type { ConnectMode } from './sys';

const OPTIONS = [
  { value: 'whole_system', key: 'whole', Icon: Monitor },
  { value: 'proxy_pool', key: 'pool', Icon: Layers },
] as const;

/** Two radio cards. Native radio inputs: arrow keys, grouping and screen-reader semantics come for free. */
export function ModeSelector({ value, onChange, locked }: { value: ConnectMode; onChange: (m: ConnectMode) => void; locked: boolean }) {
  const { t } = useTranslation();
  return (
    <fieldset disabled={locked} className="min-w-0">
      <legend className="mb-2 text-sm font-medium text-fg-muted">{t('home.mode.label')}</legend>
      <div className="grid grid-cols-[repeat(auto-fit,minmax(240px,1fr))] gap-2">
        {OPTIONS.map(({ value: v, key, Icon }) => (
          <label
            key={v}
            className={cn(
              'relative flex cursor-pointer gap-2.5 rounded-lg border bg-surface p-3 transition-colors',
              'has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-1 has-[:focus-visible]:outline-(--focus-ring)',
              value === v ? 'border-accent-line bg-accent-soft' : 'border-line hover:bg-hover',
              locked && 'cursor-default opacity-70 hover:bg-surface',
            )}
          >
            <input type="radio" name="home-mode" value={v} checked={value === v} onChange={() => onChange(v)} className="peer sr-only" />
            <Icon size={16} aria-hidden className={cn('mt-0.5 shrink-0', value === v ? 'text-accent-text' : 'text-fg-muted')} />
            <span className="min-w-0">
              <span className="block text-base font-medium">{t(`home.mode.${key}.name`)}</span>
              <span className="mt-0.5 block text-sm text-fg-muted">{t(`home.mode.${key}.desc`)}</span>
            </span>
          </label>
        ))}
      </div>
      {locked && <p className="mt-1.5 text-sm text-fg-subtle">{t('home.mode.locked')}</p>}
    </fieldset>
  );
}
