import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { Country, GeoPolicy, GroupConfig, RecoverySettings } from '@/api/types';
import { useUpsertGroup } from '@/api/hooks';
import { Button, NumberInput, Toggle } from '@/components/ui';
import { GeoPolicyEditor } from '@/components/geo/GeoPolicyEditor';
import { RotationFields } from '@/components/rotation/RotationFields';
import { intervalInvalid, modeOf, policyEq, rotationFrom } from '@/lib/rotation';
import type { RotationMode } from '@/lib/rotation';
import { DEFAULT_RECOVERY, emptyPolicy, policyEquals, policyOverlap, withGroupGeo, withGroupRecovery } from '@/lib/geo';
import { toast } from '@/store/toastStore';

export function recoveryErrors(r: RecoverySettings | null): { maxAttempts: boolean; base: boolean; max: boolean } {
  if (!r) return { maxAttempts: false, base: false, max: false };
  const int = (n: number) => Number.isInteger(n);
  return {
    maxAttempts: !int(r.max_attempts) || r.max_attempts < 1 || r.max_attempts > 100,
    base: !int(r.base_backoff_ms) || r.base_backoff_ms < 100 || r.base_backoff_ms > 3_600_000,
    max: !int(r.max_backoff_ms) || r.max_backoff_ms < r.base_backoff_ms || r.max_backoff_ms > 3_600_000,
  };
}

const recEq = (a: RecoverySettings | null | undefined, b: RecoverySettings | null | undefined) =>
  !a || !b ? !a === !b : a.enabled === b.enabled && a.max_attempts === b.max_attempts && a.base_backoff_ms === b.base_backoff_ms && a.max_backoff_ms === b.max_backoff_ms && a.auto_recover === b.auto_recover;

/** Group-level defaults that member endpoints inherit. Local draft with explicit Save / Revert. */
export function GroupConfigForm({ group, countries, overrides }: { group: GroupConfig; countries: Country[] | undefined; overrides: { geo: number; recovery: number } }) {
  const { t } = useTranslation();
  const upsert = useUpsertGroup();
  const [geo, setGeo] = useState<GeoPolicy>(group.defaults.geo ?? emptyPolicy());
  const [recovery, setRecovery] = useState<RecoverySettings | null>(group.defaults.recovery ?? null);

  const [uniq, setUniq] = useState<boolean | null>(group.defaults.unique_exit ?? null);
  const [rotMode, setRotMode] = useState<RotationMode>(modeOf(group.defaults.rotation));
  const [rotSecs, setRotSecs] = useState<number>(group.defaults.rotation?.interval_secs ?? 60);
  const rotation = rotationFrom(rotMode, rotSecs);

  const dirty =
    !policyEquals(geo, group.defaults.geo) ||
    !recEq(recovery, group.defaults.recovery) ||
    uniq !== (group.defaults.unique_exit ?? null) ||
    !policyEq(rotation, group.defaults.rotation);
  const rErr = recoveryErrors(recovery);
  const invalid = policyOverlap(geo).length > 0 || rErr.maxAttempts || rErr.base || rErr.max || intervalInvalid(rotMode, rotSecs);

  const save = async () => {
    let next = withGroupGeo(group, geo);
    next = withGroupRecovery(next, recovery);
    next = { ...next, defaults: { ...next.defaults, rotation, unique_exit: uniq } };
    try {
      await upsert.mutateAsync(next);
      toast.success(t('groups.config.saved'));
    } catch (e) {
      toast.error(t('groups.config.saveFailed'), (e as { message?: string }).message);
    }
  };
  const revert = () => {
    setGeo(group.defaults.geo ?? emptyPolicy());
    setRecovery(group.defaults.recovery ?? null);
    setUniq(group.defaults.unique_exit ?? null);
    setRotMode(modeOf(group.defaults.rotation));
    setRotSecs(group.defaults.rotation?.interval_secs ?? 60);
  };

  const rec = recovery;
  const patchRec = (p: Partial<RecoverySettings>) => setRecovery((r) => ({ ...(r ?? DEFAULT_RECOVERY), ...p }));
  const labels = useMemo(() => ({ attempts: t('groups.config.maxAttempts'), base: t('groups.config.baseBackoff'), max: t('groups.config.maxBackoff') }), [t]);

  return (
    <section aria-label={t('groups.config.title')} className="border-t border-line">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 px-4 pt-3">
        <div className="min-w-[200px] flex-1">
          <h3 className="text-base font-semibold">{t('groups.config.title')}</h3>
          <p className="text-xs text-fg-subtle">{t('groups.config.hint')}</p>
        </div>
        <div className="flex items-center gap-2">
          {dirty && <span className="text-xs text-warn">{t('settings.unsaved')}</span>}
          <Button size="sm" disabled={!dirty} onClick={revert}>{t('groups.config.revert')}</Button>
          <Button size="sm" variant="primary" disabled={!dirty || invalid} loading={upsert.isPending} onClick={() => void save()}>{t('common.save')}</Button>
        </div>
      </div>

      <div className="grid gap-x-8 gap-y-4 px-4 py-3 xl:grid-cols-2">
        <div className="flex min-w-0 flex-col gap-2">
          <h4 className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('groups.config.geo')}</h4>
          <GeoPolicyEditor idPrefix={`g-${group.id}`} value={geo} onChange={setGeo} countries={countries} />
          {overrides.geo > 0 && <p className="text-xs text-fg-subtle">{t('groups.config.geoOverridden', { count: overrides.geo })}</p>}
        </div>

        <div className="flex min-w-0 flex-col gap-2">
          <h4 className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('groups.config.recovery')}</h4>
          <div className="flex items-start justify-between gap-3">
            <div>
              <label htmlFor={`rec-set-${group.id}`} className="text-base">{t('groups.config.setRecovery')}</label>
              <p className="text-xs text-fg-subtle">{rec ? t('groups.config.recoveryHint') : t('groups.config.recoveryInherited')}</p>
            </div>
            <Toggle id={`rec-set-${group.id}`} label={t('groups.config.setRecovery')} checked={!!rec} onChange={(v) => setRecovery(v ? { ...DEFAULT_RECOVERY } : null)} />
          </div>
          {rec && (
            <div className="flex flex-col gap-2 rounded-md border border-line p-3">
              <div className="flex items-center justify-between gap-3">
                <label htmlFor={`rec-en-${group.id}`} className="text-base">{t('groups.config.enabled')}</label>
                <Toggle id={`rec-en-${group.id}`} label={t('groups.config.enabled')} checked={rec.enabled} onChange={(enabled) => patchRec({ enabled })} />
              </div>
              <div className="flex items-start justify-between gap-3">
                <div>
                  <label htmlFor={`rec-auto-${group.id}`} className="text-base">{t('groups.config.autoRecover')}</label>
                  <p className="text-xs text-fg-subtle">{t('groups.config.autoRecoverHint')}</p>
                </div>
                <Toggle id={`rec-auto-${group.id}`} label={t('groups.config.autoRecover')} checked={rec.auto_recover} onChange={(auto_recover) => patchRec({ auto_recover })} />
              </div>
              <NumRow id={`rec-a-${group.id}`} label={labels.attempts} value={rec.max_attempts} invalid={rErr.maxAttempts} onChange={(n) => patchRec({ max_attempts: n })} hint="1–100" disabled={!rec.enabled} />
              <NumRow id={`rec-b-${group.id}`} label={labels.base} value={rec.base_backoff_ms} invalid={rErr.base} unit={t('groups.config.ms')} onChange={(n) => patchRec({ base_backoff_ms: n })} hint="≥ 100" disabled={!rec.enabled} />
              <NumRow id={`rec-m-${group.id}`} label={labels.max} value={rec.max_backoff_ms} invalid={rErr.max} unit={t('groups.config.ms')} onChange={(n) => patchRec({ max_backoff_ms: n })} hint={t('groups.config.maxBackoffHint')} disabled={!rec.enabled} />
              {(rErr.maxAttempts || rErr.base || rErr.max) && <p role="alert" className="text-xs text-danger">{t('groups.config.recoveryInvalid')}</p>}
              {overrides.recovery > 0 && <p className="text-xs text-fg-subtle">{t('groups.config.recoveryOverridden', { count: overrides.recovery })}</p>}
            </div>
          )}
        </div>

        <div className="flex min-w-0 flex-col gap-2 xl:col-span-2">
          <h4 className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('rotation.section')}</h4>
          <p className="text-xs text-fg-subtle">{t('groups.config.rotationHint')}</p>
          <RotationFields
            idPrefix={`g-${group.id}`}
            unique={uniq ?? true}
            onUnique={setUniq}
            mode={rotMode}
            onMode={setRotMode}
            secs={rotSecs}
            onSecs={setRotSecs}
            defaultLabel={t('rotation.defaultGroup')}
          />
          {uniq !== null && (
            <button type="button" onClick={() => setUniq(null)} className="self-start text-xs text-fg-subtle underline decoration-dotted underline-offset-2 hover:text-fg active:text-accent-text">
              {t('groups.config.uniqueClear')}
            </button>
          )}
        </div>
      </div>
    </section>
  );
}

function NumRow({ id, label, value, onChange, unit, invalid, hint, disabled }: { id: string; label: string; value: number; onChange: (n: number) => void; unit?: string; invalid?: boolean; hint?: string; disabled?: boolean }) {
  return (
    <div className="flex items-center justify-between gap-3">
      <label htmlFor={id} className="text-sm text-fg-muted">
        {label} {hint && <span className="text-xs text-fg-subtle">({hint})</span>}
      </label>
      <NumberInput id={id} value={value} onChange={onChange} unit={unit} invalid={invalid} disabled={disabled} className="w-[132px]" />
    </div>
  );
}
