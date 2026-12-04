import { useId, useState } from 'react';
import { ShieldCheck, ShieldOff } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Callout, ConfirmDialog, cn } from '@/components/ui';

/** "IP exposure protection" On/Off radio group. Switching OFF always asks first. */
export function ProtectionPanel({
  enabled,
  onChange,
  busy,
  active,
  poolMode,
}: {
  enabled: boolean;
  onChange: (on: boolean) => void;
  busy: boolean;
  /** A connection is running right now. */
  active: boolean;
  poolMode: boolean;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [confirm, setConfirm] = useState(false);
  const choose = (on: boolean) => {
    if (on === enabled) return;
    if (!on) setConfirm(true);
    else onChange(true);
  };
  return (
    <section aria-labelledby={`${id}-t`} className="rounded-lg border border-line bg-surface p-3.5">
      <fieldset disabled={busy} className="min-w-0">
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
          <h2 id={`${id}-t`} className="flex items-center gap-2 text-base font-semibold">
            {enabled ? <ShieldCheck size={16} className="text-ok" aria-hidden /> : <ShieldOff size={16} className="text-warn" aria-hidden />}
            {t('home.protection.title')}
          </h2>
          <div role="radiogroup" aria-labelledby={`${id}-t`} className="inline-flex rounded-md border border-control bg-surface p-0.5">
            {([true, false] as const).map((on) => (
              <label
                key={String(on)}
                className={cn(
                  'inline-flex h-7 cursor-pointer items-center rounded-[4px] px-3 text-base transition-colors has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-1 has-[:focus-visible]:outline-(--focus-ring)',
                  enabled === on ? 'bg-accent-soft text-accent-text shadow-[inset_0_0_0_1px_var(--c-accent-line)]' : 'text-fg-muted hover:text-fg',
                )}
              >
                <input type="radio" name="home-protection" checked={enabled === on} onChange={() => choose(on)} className="sr-only" />
                {t(on ? 'home.protection.on' : 'home.protection.off')}
              </label>
            ))}
          </div>
        </div>
        <p className="mt-2 text-sm text-fg-muted">{t('home.protection.desc')}</p>
        <p className="mt-1.5 text-sm text-fg-muted">
          <strong className="font-medium text-fg">{t('home.protection.blocksAllLead')}</strong> {t('home.protection.blocksAll')}
        </p>
        {poolMode && <p className="mt-1.5 text-sm text-fg-subtle">{t('home.protection.poolHint')}</p>}
      </fieldset>
      {!enabled && active && !poolMode && (
        <Callout tone="warn" role="status" className="mt-3" title={t('home.protection.offWarnTitle')}>
          {t('home.protection.offWarn')}
        </Callout>
      )}
      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        title={t('home.protection.confirmTitle')}
        body={t('home.protection.confirmBody')}
        confirmLabel={t('home.protection.confirmOff')}
        destructive
        onConfirm={() => {
          setConfirm(false);
          onChange(false);
        }}
      />
    </section>
  );
}
