import { useEffect, useState } from 'react';
import { Check, Download, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import {
  STATS_RETENTION_MAX_DAYS,
  STATS_RETENTION_MIN_DAYS,
  useSaveStatsSettings,
  useStatsOverview,
  useStatsReset,
  useStatsSettings,
  validateStatsSettings,
} from '@/api/stats';
import { Button, Callout, ConfirmDialog, NumberInput, Toggle, cn } from '@/components/ui';
import { useAppStore } from '@/store/appStore';
import { toast } from '@/store/toastStore';
import { fmtBytes, fmtDate, fmtInt } from './format';
import { useExportDownload } from './useExportDownload';

/** What a clear would delete, in numbers the dialog can show ("size"). */
export function clearSummary(o: { exit_ips_seen: number; connections: number; bytes: number } | null, since: number | null) {
  return { ips: o?.exit_ips_seen ?? 0, connections: o?.connections ?? 0, bytes: o?.bytes ?? 0, since };
}

/**
 * Statistics settings and privacy: collect on/off, retention 7-3650 days, export, clear (with confirmation), and the
 * "what is stored / never stored" text. Embedded at the bottom of the Statistics screen and importable by Settings.
 */
export function StatsSettingsBlock({ className, headingLevel = 3 }: { className?: string; headingLevel?: 2 | 3 }) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const { settings, query } = useStatsSettings();
  const save = useSaveStatsSettings();
  const { run: doExport, busy: exporting } = useExportDownload();
  const reset = useStatsReset();
  const overview = useStatsOverview();
  const [days, setDays] = useState<number>(settings.retention_days);
  const [confirm, setConfirm] = useState(false);
  const H = `h${headingLevel}` as 'h2' | 'h3';

  useEffect(() => setDays(settings.retention_days), [settings.retention_days]);

  const errs = validateStatsSettings({ enabled: settings.enabled, retention_days: days });
  const invalid = errs.length > 0;
  const dirty = days !== settings.retention_days;
  const disabledUi = query.isPending;

  const apply = (next: { enabled: boolean; retention_days: number }, okMsg: string) =>
    save.mutate(next, {
      onSuccess: () => toast.success(okMsg),
      onError: (e) => toast.error(t('stats.settings.saveFailed'), e.message),
    });

  const totals = overview.data?.totals;
  const sum = clearSummary(totals ? { exit_ips_seen: totals.exit_ips_seen, connections: totals.connections, bytes: totals.bytes_in + totals.bytes_out } : null, overview.data?.since ?? null);

  return (
    <section aria-labelledby="stats-settings-h" className={cn('rounded-lg border border-line bg-surface', className)} data-testid="stats-settings">
      <div className="border-b border-line px-4 py-3">
        <H id="stats-settings-h" className="text-lg font-semibold">{t('stats.settings.title')}</H>
        <p className="text-sm text-fg-muted">{t('stats.settings.desc')}</p>
      </div>
      <div className="divide-y divide-line">
        <div className="flex items-center justify-between gap-4 px-4 py-3">
          <div className="min-w-0">
            <div id="stats-enabled-l" className="text-base font-medium">{t('stats.settings.enabled')}</div>
            <div className="text-sm text-fg-muted">{settings.enabled ? t('stats.settings.enabledOn') : t('stats.settings.enabledOff')}</div>
          </div>
          <Toggle checked={settings.enabled} disabled={disabledUi || save.isPending} label={t('stats.settings.enabled')} onChange={(v) => apply({ enabled: v, retention_days: settings.retention_days }, v ? t('stats.settings.enabledToast') : t('stats.settings.disabledToast'))} />
        </div>

        <div className="flex flex-wrap items-start justify-between gap-3 px-4 py-3">
          <div className="min-w-0">
            <label htmlFor="stats-retention" className="text-base font-medium">{t('stats.settings.retention')}</label>
            <div id="stats-retention-hint" className="text-sm text-fg-muted">{t('stats.settings.retentionHint', { min: STATS_RETENTION_MIN_DAYS, max: STATS_RETENTION_MAX_DAYS })}</div>
            {invalid && <div id="stats-retention-err" role="alert" className="mt-1 text-sm text-danger">{t('stats.settings.retentionError', { min: STATS_RETENTION_MIN_DAYS, max: STATS_RETENTION_MAX_DAYS })}</div>}
          </div>
          <div className="flex items-center gap-2">
            <NumberInput className="w-[148px]" id="stats-retention" value={days} onChange={setDays} unit={t('stats.settings.days')} invalid={invalid} disabled={disabledUi} aria-describedby={invalid ? 'stats-retention-hint stats-retention-err' : 'stats-retention-hint'} />
            <Button variant="primary" disabled={!dirty || invalid || disabledUi} loading={save.isPending} onClick={() => apply({ enabled: settings.enabled, retention_days: days }, t('stats.settings.retentionSaved', { days }))}>
              <Check size={13} aria-hidden />
              {t('stats.settings.apply')}
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="min-w-0">
            <div className="text-base font-medium">{t('stats.settings.exportTitle')}</div>
            <div className="text-sm text-fg-muted">{t('stats.settings.exportHint')}</div>
          </div>
          <div className="flex gap-2">
            <Button loading={exporting === 'json'} disabled={exporting !== null} onClick={() => doExport('json')}>
              {exporting !== 'json' && <Download size={13} aria-hidden />}
              {t('stats.export.json')}
            </Button>
            <Button loading={exporting === 'csv'} disabled={exporting !== null} onClick={() => doExport('csv')}>
              {exporting !== 'csv' && <Download size={13} aria-hidden />}
              {t('stats.export.csv')}
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="min-w-0">
            <div className="text-base font-medium">{t('stats.settings.clearTitle')}</div>
            <div className="text-sm text-fg-muted">{t('stats.settings.clearHint')}</div>
          </div>
          <Button variant="danger" onClick={() => setConfirm(true)} disabled={disabledUi}>
            <Trash2 size={13} aria-hidden />
            {t('stats.settings.clear')}
          </Button>
        </div>

        <div className="grid gap-4 px-4 py-3 sm:grid-cols-2">
          <div>
            <h4 className="mb-1 text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('stats.privacy.storedTitle')}</h4>
            <ul className="list-disc space-y-0.5 pl-4 text-sm text-fg-muted">
              {(['ips', 'geo', 'bytes', 'events', 'probes'] as const).map((k) => <li key={k}>{t(`stats.privacy.stored.${k}`)}</li>)}
            </ul>
          </div>
          <div>
            <h4 className="mb-1 text-xs font-medium tracking-wide text-fg-subtle uppercase">{t('stats.privacy.neverTitle')}</h4>
            <ul className="list-disc space-y-0.5 pl-4 text-sm text-fg-muted">
              {(['destinations', 'clients', 'content'] as const).map((k) => <li key={k}>{t(`stats.privacy.never.${k}`)}</li>)}
            </ul>
          </div>
        </div>
      </div>
      {!settings.enabled && (
        <div className="border-t border-line px-4 py-3">
          <Callout tone="info" role="status">{t('stats.settings.offNotice')}</Callout>
        </div>
      )}

      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        title={t('stats.settings.clearConfirmTitle')}
        body={t('stats.settings.clearConfirmBody', {
          ips: fmtInt(sum.ips, lang),
          connections: fmtInt(sum.connections, lang),
          bytes: fmtBytes(sum.bytes, lang),
          since: sum.since ? fmtDate(sum.since, lang) : t('common.unknown'),
        })}
        confirmLabel={t('stats.settings.clearConfirm')}
        destructive
        busy={reset.isPending}
        onConfirm={() =>
          reset.mutate(undefined, {
            onSuccess: () => {
              setConfirm(false);
              toast.success(t('stats.settings.cleared'));
            },
            onError: (e) => toast.error(t('stats.settings.clearFailed'), e.message),
          })
        }
      />
    </section>
  );
}
