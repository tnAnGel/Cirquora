import { useEffect, useState } from 'react';
import { Download, RefreshCw } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { onUpdateEvent, updater } from '@/api/updater';
import type { UpdateChannel, UpdateEvent, UpdateInfo, UpdatePrefs } from '@/api/updater';
import { Badge, Button, Callout, Segmented, Toggle } from '@/components/ui';
import { toast } from '@/store/toastStore';
import pkg from '../../../package.json';
import { SettingRow } from './SettingRow';

type Result =
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'done'; info: UpdateInfo | null }
  | { kind: 'error'; message: string }
  | { kind: 'installing'; received?: number; total?: number | null };

const msg = (e: unknown): string => (e as { message?: string })?.message ?? String(e);
/** Dev builds without a signing key reject every updater command with `update_unavailable`. */
export const isUnavailable = (e: unknown): boolean => (e as { code?: string })?.code === 'update_unavailable';

/** Updates: current version, auto-check switch, channel and "Check now". Preferences are saved by the shell immediately. */
export function UpdatesBlock() {
  const { t } = useTranslation();
  const [prefs, setPrefs] = useState<UpdatePrefs | null>(null);
  const [unavailable, setUnavailable] = useState(false);
  const [res, setRes] = useState<Result>({ kind: 'idle' });

  useEffect(() => {
    let alive = true;
    updater.getUpdatePrefs().then((p) => { if (alive) setPrefs(p); }, () => { if (alive) setUnavailable(true); });
    let off: (() => void) | undefined;
    onUpdateEvent((e: UpdateEvent) => {
      if (!alive) return;
      if (e.state === 'available') setRes({ kind: 'done', info: e.info });
      else if (e.state === 'none') setRes({ kind: 'done', info: null });
      else if (e.state === 'checking') setRes({ kind: 'checking' });
      else if (e.state === 'downloading') setRes({ kind: 'installing', received: e.received, total: e.total });
      else if (e.state === 'installing') setRes({ kind: 'installing' });
      else setRes({ kind: 'error', message: e.message });
    }).then((u) => { off = u; if (!alive) u(); }, () => undefined);
    return () => { alive = false; off?.(); };
  }, []);

  const patch = async (p: Partial<UpdatePrefs>) => {
    if (!prefs) return;
    const prev = prefs;
    setPrefs({ ...prefs, ...p });
    try {
      setPrefs(await updater.setUpdatePrefs({ ...prefs, ...p }));
    } catch (e) {
      setPrefs(prev);
      toast.error(t('settings.saveFailed'), msg(e));
    }
  };
  const check = async () => {
    setRes({ kind: 'checking' });
    try {
      setRes({ kind: 'done', info: await updater.checkForUpdate() });
    } catch (e) {
      if (isUnavailable(e)) setUnavailable(true);
      setRes({ kind: 'error', message: msg(e) });
    }
  };
  const install = async (version: string) => {
    setRes({ kind: 'installing' });
    try {
      await updater.installUpdate(version);
    } catch (e) {
      setRes({ kind: 'error', message: msg(e) });
      toast.error(t('settings.updates.installFailed'), msg(e));
    }
  };

  const busy = res.kind === 'checking' || res.kind === 'installing';
  const found = res.kind === 'done' ? res.info : null;
  const pct = res.kind === 'installing' && res.total ? Math.min(100, Math.round(((res.received ?? 0) / res.total) * 100)) : null;
  return (
    <section aria-labelledby="updates-title" className="mt-6" data-testid="updates-settings">
      <h3 id="updates-title" className="flex items-center gap-2 text-base font-semibold"><Download size={15} className="text-accent-text" aria-hidden />{t('settings.updates.title')}</h3>
      <SettingRow
        title={t('settings.updates.current')}
        description={
          <span aria-live="polite">
            {unavailable && <span className="block">{t('settings.updates.unavailable')}</span>}
            {!unavailable && res.kind === 'checking' && <span className="block">{t('settings.updates.checking')}</span>}
            {res.kind === 'installing' && <span className="block">{pct != null ? t('settings.updates.downloading', { percent: pct }) : t('settings.updates.installing')}</span>}
            {!unavailable && res.kind === 'done' && (found ? <span className="block text-accent-text">{t('settings.updates.available', { version: found.version })}</span> : <span className="block">{t('settings.updates.upToDate')}</span>)}
            {!unavailable && res.kind === 'done' && found?.notes && <span className="selectable mt-0.5 block text-xs whitespace-pre-line text-fg-subtle">{found.notes}</span>}
            {res.kind === 'error' && !unavailable && <span role="alert" className="selectable block text-danger">{t('settings.updates.checkFailed', { error: res.message })}</span>}
          </span>
        }
      >
        <span className="flex flex-wrap items-center justify-end gap-2">
          <Badge tone="idle" className="mono">{pkg.version}</Badge>
          <Button size="sm" disabled={unavailable || busy} loading={res.kind === 'checking'} onClick={() => void check()}><RefreshCw size={12} aria-hidden /> {t('settings.updates.check')}</Button>
          {found && !unavailable && <Button size="sm" variant="primary" disabled={busy} onClick={() => void install(found.version)}>{t('settings.updates.install')}</Button>}
        </span>
      </SettingRow>
      {!unavailable && (
        <>
          <SettingRow title={t('settings.updates.auto.title')} description={t('settings.updates.auto.desc')} controlId="set-update-auto">
            <Toggle id="set-update-auto" label={t('settings.updates.auto.title')} checked={prefs?.auto_check ?? false} disabled={!prefs} onChange={(auto_check) => void patch({ auto_check })} />
          </SettingRow>
          <SettingRow title={t('settings.updates.channel.title')} description={prefs?.channel === 'beta' ? t('settings.updates.channel.betaDesc') : t('settings.updates.channel.stableDesc')}>
            <Segmented<UpdateChannel> label={t('settings.updates.channel.title')} value={prefs?.channel ?? 'stable'} onChange={(channel) => void patch({ channel })} options={[{ value: 'stable', label: t('settings.updates.channel.stable') }, { value: 'beta', label: t('settings.updates.channel.beta') }]} />
          </SettingRow>
          {prefs?.channel === 'beta' && <Callout tone="warn" className="mt-3">{t('settings.updates.channel.betaWarn')}</Callout>}
        </>
      )}
    </section>
  );
}
