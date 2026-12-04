import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useStatsExport } from '@/api/stats';
import type { StatsExportFormat } from '@/api/stats';
import { saveTextFile } from '@/lib/download';
import { toast } from '@/store/toastStore';
import { isoDay } from './format';

/** `stats_export` -> file download through a Blob link, with toasts. `busy` is the format being exported. */
export function useExportDownload() {
  const { t } = useTranslation();
  const exp = useStatsExport();
  const [busy, setBusy] = useState<StatsExportFormat | null>(null);
  const run = (format: StatsExportFormat) => {
    setBusy(format);
    exp.mutate(format, {
      onSuccess: (text) => {
        const name = `cirquora-stats-${isoDay(Date.now())}.${format}`;
        if (saveTextFile(name, text, format === 'csv' ? 'text/csv' : 'application/json')) toast.success(t('stats.export.saved'), name);
        else toast.error(t('stats.export.failed'));
      },
      onError: (e) => toast.error(t('stats.export.failed'), e.message),
      onSettled: () => setBusy(null),
    });
  };
  return { run, busy };
}
