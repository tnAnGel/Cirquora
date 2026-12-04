import { useRef, useState } from 'react';
import { Download, FileUp, Upload } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { api } from '@/api/client';
import { useImportProfile } from '@/api/hooks';
import type { AppError, ProfileFormat } from '@/api/types';
import { Button, Callout, Dialog } from '@/components/ui';
import { TextExportDialog } from '@/components/shared/TextExportDialog';
import { useSettingsStore } from '@/store/settingsStore';
import { toast } from '@/store/toastStore';

/** JSON documents start with `{`; anything else is treated as TOML. */
export function detectFormat(text: string): ProfileFormat {
  return text.trimStart().startsWith('{') ? 'json' : 'toml';
}

export function profileFileName(format: ProfileFormat, now = new Date()): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `cirquora-profile-${now.getFullYear()}${p(now.getMonth() + 1)}${p(now.getDate())}.${format}`;
}

function ImportDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const imp = useImportProfile();
  const fileRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState('');
  const [error, setError] = useState<AppError | null>(null);
  const [fileName, setFileName] = useState<string | null>(null);

  const readFile = async (f: File) => {
    if (f.size > 8 * 1024 * 1024) {
      setError({ code: 'too_large', message: t('profile.tooLarge') });
      return;
    }
    setError(null);
    setFileName(f.name);
    setText(await f.text());
  };

  const submit = async () => {
    setError(null);
    const format: ProfileFormat = /\.toml$/i.test(fileName ?? '') ? 'toml' : /\.json$/i.test(fileName ?? '') ? 'json' : detectFormat(text);
    try {
      await imp.mutateAsync({ text, format });
      useSettingsStore.getState().set(null); // reseed the draft from the imported settings
      toast.success(t('profile.imported'));
      onClose();
    } catch (e) {
      setError(e as AppError);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={t('profile.importTitle')}
      description={t('profile.importHint')}
      width="lg"
      footer={
        <>
          <Button onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" disabled={text.trim() === ''} loading={imp.isPending} onClick={() => void submit()}>
            <Upload size={13} aria-hidden /> {t('profile.import')}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-2.5">
        {error && (
          <Callout tone="danger" role="alert" title={t('profile.importFailed')}>
            <span className="selectable">{error.message}</span>
          </Callout>
        )}
        <div className="flex items-center gap-2">
          <input ref={fileRef} type="file" accept=".json,.toml,application/json,text/plain" className="sr-only" aria-label={t('profile.chooseFile')} tabIndex={-1} onChange={(e) => { const f = e.target.files?.[0]; if (f) void readFile(f); e.target.value = ''; }} />
          <Button size="sm" onClick={() => fileRef.current?.click()}><FileUp size={12} aria-hidden /> {t('profile.chooseFile')}</Button>
          <span className="truncate text-sm text-fg-muted">{fileName ?? t('profile.orPaste')}</span>
        </div>
        <textarea
          aria-label={t('profile.importTitle')}
          value={text}
          spellCheck={false}
          onChange={(e) => { setText(e.target.value); setFileName(null); }}
          className="mono selectable h-56 w-full resize-none rounded-md border border-control bg-surface-2 p-2.5 text-xs leading-5 hover:bg-hover focus:bg-surface"
        />
        <p className="text-xs text-fg-subtle">{t('profile.importNote')}</p>
      </div>
    </Dialog>
  );
}

/** Export (JSON/TOML) and import for the whole profile (settings, groups, endpoints, geo profiles). */
export function ProfileIO() {
  const { t } = useTranslation();
  const [busy, setBusy] = useState<ProfileFormat | null>(null);
  const [exported, setExported] = useState<{ text: string; format: ProfileFormat } | null>(null);
  const [importing, setImporting] = useState(false);

  const run = async (format: ProfileFormat) => {
    setBusy(format);
    try {
      setExported({ text: await api.exportProfile(format), format });
    } catch (e) {
      toast.error(t('profile.exportFailed'), (e as AppError).message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" loading={busy === 'json'} onClick={() => void run('json')}><Download size={12} aria-hidden /> {t('profile.exportJson')}</Button>
        <Button size="sm" loading={busy === 'toml'} onClick={() => void run('toml')}><Download size={12} aria-hidden /> {t('profile.exportToml')}</Button>
        <Button size="sm" onClick={() => setImporting(true)}><Upload size={12} aria-hidden /> {t('profile.import')}</Button>
      </div>
      {exported && (
        <TextExportDialog
          title={t('profile.exportTitle', { format: exported.format.toUpperCase() })}
          description={t('profile.exportHint')}
          text={exported.text}
          fileName={profileFileName(exported.format)}
          mime={exported.format === 'json' ? 'application/json' : 'application/toml'}
          onClose={() => setExported(null)}
        />
      )}
      {importing && <ImportDialog onClose={() => setImporting(false)} />}
    </>
  );
}
