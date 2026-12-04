import { useTranslation } from 'react-i18next';
import { NumberInput, Segmented, Toggle } from '@/components/ui';
import { MAX_ROTATION_SECS, MIN_ROTATION_SECS, intervalInvalid } from '@/lib/rotation';
import type { RotationMode } from '@/lib/rotation';

/**
 * Exit-IP controls shared by the proxy dialog and the group defaults:
 * best-effort unique exit, and how the IP changes over time (on demand / every N seconds / sticky).
 * `unique` may be `null` in the group form (= "no group default").
 */
export function RotationFields({
  idPrefix,
  unique,
  onUnique,
  mode,
  onMode,
  secs,
  onSecs,
  defaultLabel,
}: {
  idPrefix: string;
  unique: boolean;
  onUnique: (v: boolean) => void;
  mode: RotationMode;
  onMode: (m: RotationMode) => void;
  secs: number;
  onSecs: (n: number) => void;
  /** Label of the `default` rotation option (inherit vs. on demand). */
  defaultLabel: string;
}) {
  const { t } = useTranslation();
  const bad = intervalInvalid(mode, secs);
  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-start justify-between gap-3">
        <div>
          <label htmlFor={`${idPrefix}-unique`} className="text-base">{t('rotation.unique')}</label>
          <p className="text-xs text-fg-subtle">{t('rotation.uniqueHint')}</p>
        </div>
        <Toggle id={`${idPrefix}-unique`} label={t('rotation.unique')} checked={unique} onChange={onUnique} />
      </div>
      <div className="flex flex-col gap-1.5">
        <span className="text-sm font-medium text-fg-muted">{t('rotation.title')}</span>
        <div className="flex flex-wrap items-center gap-2">
          <Segmented<RotationMode>
            label={t('rotation.title')}
            value={mode}
            onChange={onMode}
            options={[
              { value: 'default', label: defaultLabel },
              { value: 'interval', label: t('rotation.interval') },
              { value: 'sticky', label: t('rotation.sticky') },
            ]}
          />
          {mode === 'interval' && (
            <NumberInput id={`${idPrefix}-secs`} aria-label={t('rotation.intervalLabel')} value={secs} onChange={onSecs} unit="s" invalid={bad} className="w-[112px]" />
          )}
        </div>
        {mode === 'interval' && (
          <p className={bad ? 'text-xs text-danger' : 'text-xs text-fg-subtle'} role={bad ? 'alert' : undefined}>
            {bad ? t('rotation.intervalInvalid', { min: MIN_ROTATION_SECS, max: MAX_ROTATION_SECS }) : t('rotation.intervalHint', { min: MIN_ROTATION_SECS })}
          </p>
        )}
        {mode === 'sticky' && <p className="text-xs text-fg-subtle">{t('rotation.stickyHint')}</p>}
      </div>
    </div>
  );
}
