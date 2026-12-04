import type { MouseEvent, ReactNode } from 'react';
import { Activity, Bell, BookOpen, DatabaseZap, Cpu, EyeOff, Flag, Gauge, Globe, KeyRound, Languages, Lock, Monitor, Moon, PanelLeft, PanelLeftClose, Plug, Power, RefreshCw, Router, ShieldCheck, Shuffle, Sun, Network, Waypoints } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { api } from '@/api/client';
import { useCountries, useGeoipCheckNow } from '@/api/hooks';
import { useGeoipView } from '@/lib/geoip';
import { toast } from '@/store/toastStore';
import type { AppError, AppSettings, EngineKind, GeoipVia, Limits, RunMode, Theme } from '@/api/types';
import { Badge, Button, Callout, Input, NumberInput, Segmented, Select, Toggle } from '@/components/ui';
import { useAppStore } from '@/store/appStore';
import type { Lang } from '@/store/appStore';
import { useUiStore } from '@/store/uiStore';
import { useEngineView } from '@/lib/useLiveStatus';
import { StatusDot } from '@/components/ui';
import { changeLang, changeTheme } from '@/lib/appearance';
import { countryName } from '@/lib/format';
import { API_PORT, HEALTH_INTERVAL, LIMIT_KEYS, LIMIT_RANGES } from '@/lib/settings';
import type { SettingsErrors } from '@/lib/settings';
import pkg from '../../../package.json';
import { SettingRow } from './SettingRow';
import { ProfileIO } from './ProfileIO';
import { UpdatesBlock } from './UpdatesBlock';
import { SystemSectionBody } from './SystemSection';

export type SectionId = 'general' | 'appearance' | 'network' | 'system' | 'engine' | 'health' | 'privacy' | 'integrations' | 'advanced' | 'about';

export const SECTIONS: Array<{ id: SectionId; icon: typeof Cpu }> = [
  { id: 'general', icon: Power },
  { id: 'appearance', icon: Sun },
  { id: 'network', icon: Network },
  { id: 'system', icon: Waypoints },
  { id: 'engine', icon: Cpu },
  { id: 'health', icon: Activity },
  { id: 'privacy', icon: ShieldCheck },
  { id: 'integrations', icon: Plug },
  { id: 'advanced', icon: Gauge },
  { id: 'about', icon: BookOpen },
];

export interface SectionProps {
  draft: AppSettings;
  patch: (p: Partial<AppSettings>) => void;
  patchLimit: (k: keyof Limits, v: number) => void;
  errors: SettingsErrors;
}


/** Shell-only preferences; saved immediately (outside the Save/Discard draft). Hidden outside the desktop shell. */
function ShellRows() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const prefs = useQuery({ queryKey: ['shell-prefs'], queryFn: api.getShellPrefs, retry: false });
  const info = useQuery({ queryKey: ['shell-info'], queryFn: api.shellInfo, retry: false });
  const setCloseToTray = async (close_to_tray: boolean) => {
    try {
      qc.setQueryData(['shell-prefs'], await api.setShellPrefs({ close_to_tray }));
    } catch (e) {
      toast.error(t('settings.saveFailed'), (e as AppError).message);
    }
  };
  const stop = async () => {
    try {
      await api.stopBackgroundService();
      toast.success(t('settings.general.service.stopped'));
    } catch (e) {
      toast.error(t('settings.general.service.stopFailed'), (e as AppError).message);
    }
  };
  return (
    <>
      {prefs.data && (
        <SettingRow icon={PanelLeftClose} title={t('settings.general.closeToTray.title')} description={info.data?.tray_available === false ? t('settings.general.closeToTray.noTray') : t('settings.general.closeToTray.desc')} controlId="set-tray">
          <Toggle id="set-tray" label={t('settings.general.closeToTray.title')} checked={prefs.data.close_to_tray && info.data?.tray_available !== false} disabled={info.data?.tray_available === false} onChange={(v) => void setCloseToTray(v)} />
        </SettingRow>
      )}
      {info.data?.backend === 'remote' && (
        <SettingRow icon={Power} title={t('settings.general.service.title')} description={t('settings.general.service.desc')}>
          <Button variant="danger" onClick={() => void stop()}>{t('settings.general.service.stop')}</Button>
        </SettingRow>
      )}
    </>
  );
}

function General({ draft, patch }: SectionProps) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  return (
    <>
      <SettingRow icon={Languages} title={t('settings.general.language.title')} description={t('settings.general.language.desc')} controlId="set-lang">
        <Select id="set-lang" label={t('common.language')} className="w-[160px]" value={lang} onChange={(v) => changeLang(v as Lang)} options={[{ value: 'en', label: 'English' }, { value: 'ru', label: 'Русский' }]} />
      </SettingRow>
      <SettingRow icon={Power} title={t('settings.general.runMode.title')} description={<><span>{t(`settings.general.runMode.desc_${draft.run_mode}`)}</span><span className="mt-0.5 block text-xs text-fg-subtle">{t('settings.general.runMode.note')}</span></>}>
        <Segmented<RunMode> label={t('settings.general.runMode.title')} value={draft.run_mode} onChange={(run_mode) => patch({ run_mode })} options={[{ value: 'desktop', label: t('settings.general.runMode.desktop') }, { value: 'background', label: t('settings.general.runMode.background') }]} />
      </SettingRow>
      <SettingRow icon={PanelLeft} title={t('settings.general.startMinimized.title')} description={t('settings.general.startMinimized.desc')} controlId="set-min">
        <Toggle id="set-min" label={t('settings.general.startMinimized.title')} checked={draft.start_minimized} onChange={(start_minimized) => patch({ start_minimized })} />
      </SettingRow>
      <SettingRow icon={Bell} title={t('settings.general.notifications.title')} description={t('settings.general.notifications.desc')} controlId="set-notify">
        <Toggle id="set-notify" label={t('settings.general.notifications.title')} checked={draft.notifications} onChange={(notifications) => patch({ notifications })} />
      </SettingRow>
      <ShellRows />
    </>
  );
}

function Appearance() {
  const { t } = useTranslation();
  const theme = useAppStore((s) => s.theme);
  const collapsed = useUiStore((s) => s.sidebarCollapsed);
  const toggleSidebar = useUiStore((s) => s.toggleSidebar);
  return (
    <>
      <SettingRow icon={Moon} title={t('settings.appearance.theme.title')} description={t('settings.appearance.theme.desc')}>
        <Segmented<Theme>
          label={t('common.theme')}
          value={theme}
          onChange={changeTheme}
          options={[
            { value: 'system', label: <><Monitor size={13} aria-hidden />{t('theme.system')}</> },
            { value: 'light', label: <><Sun size={13} aria-hidden />{t('theme.light')}</> },
            { value: 'dark', label: <><Moon size={13} aria-hidden />{t('theme.dark')}</> },
          ]}
        />
      </SettingRow>
      <SettingRow icon={PanelLeft} title={t('settings.appearance.sidebar.title')} description={t('settings.appearance.sidebar.desc')} controlId="set-sidebar">
        <Toggle id="set-sidebar" label={t('settings.appearance.sidebar.title')} checked={collapsed} onChange={() => toggleSidebar()} />
      </SettingRow>
      <p className="pt-3 text-xs text-fg-subtle">{t('settings.appearance.liveNote')}</p>
    </>
  );
}

function fmtTime(sec: number | null, lang: string): string | null {
  if (sec == null) return null;
  return new Date(sec * 1000).toLocaleString(lang === 'ru' ? 'ru-RU' : 'en-GB', { dateStyle: 'medium', timeStyle: 'short' });
}

/** Local GeoIP database: fully automatic; this block only reports status and holds the few switches. */
function GeoipBlock({ draft, patch }: Pick<SectionProps, 'draft' | 'patch'>) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const { status, busy, tone } = useGeoipView();
  const check = useGeoipCheckNow();
  const checked = fmtTime(status?.last_checked ?? null, lang);
  return (
    <section aria-labelledby="geoip-title" className="mt-6" data-testid="geoip-settings">
      <h3 id="geoip-title" className="flex items-center gap-2 text-base font-semibold"><DatabaseZap size={15} className="text-accent-text" aria-hidden />{t('settings.geoip.title')}</h3>
      <p className="text-sm text-fg-muted">{t('settings.geoip.desc')}</p>
      <SettingRow title={t('settings.geoip.status.title')} description={
        <>
          <span className="block">{status?.version ? t('settings.geoip.status.build', { version: status.version }) : t('settings.geoip.status.noBuild')}</span>
          <span className="block text-xs text-fg-subtle">{checked ? t('settings.geoip.status.checked', { when: checked }) : t('settings.geoip.status.neverChecked')}</span>
          {status?.waiting_for_tor && <span className="block text-xs text-fg-subtle">{t('settings.geoip.status.waitingTor')}</span>}
          {status?.error && <span role="alert" className="selectable mt-0.5 block text-xs text-warn">{t('settings.geoip.status.error', { error: status.error })}</span>}
        </>
      }>
        <span className="flex items-center gap-3">
          <span className="flex items-center gap-2 text-base" data-testid="geoip-state"><StatusDot tone={tone} pulse={busy} />{status ? (status.state === 'ready' ? t('geoip.state.ready') : t(`geoip.state.${status.state}`)) : t('common.loading')}</span>
          <Button size="sm" disabled={busy || check.isPending} loading={check.isPending} onClick={() => check.mutate()}>{t('settings.geoip.checkNow')}</Button>
        </span>
      </SettingRow>
      <SettingRow icon={RefreshCw} title={t('settings.geoip.auto.title')} description={t('settings.geoip.auto.desc')} controlId="set-geoip-auto">
        <Toggle id="set-geoip-auto" label={t('settings.geoip.auto.title')} checked={draft.geoip_auto_update} onChange={(geoip_auto_update) => patch({ geoip_auto_update })} />
      </SettingRow>
      <SettingRow icon={Network} title={t('settings.geoip.via.title')} description={t('settings.geoip.via.desc')}>
        <Segmented<GeoipVia> label={t('settings.geoip.via.title')} value={draft.geoip_update_via} onChange={(geoip_update_via) => patch({ geoip_update_via })} options={[{ value: 'tor', label: t('settings.geoip.via.tor') }, { value: 'direct', label: t('settings.geoip.via.direct') }]} />
      </SettingRow>
      {draft.geoip_update_via === 'direct' && <Callout tone="warn" role="alert" className="mt-3" title={t('settings.geoip.via.directTitle')}>{t('settings.geoip.via.directBody')}</Callout>}
      <SettingRow icon={Globe} title={t('settings.geoip.asn.title')} description={t('settings.geoip.asn.desc')} controlId="set-geoip-asn">
        <Toggle id="set-geoip-asn" label={t('settings.geoip.asn.title')} checked={draft.geoip_asn} onChange={(geoip_asn) => patch({ geoip_asn })} />
      </SettingRow>
      <SettingRow icon={Flag} title={t('settings.geoip.city.title')} description={t('settings.geoip.city.desc')} controlId="set-geoip-city">
        <Toggle id="set-geoip-city" label={t('settings.geoip.city.title')} checked={draft.geoip_city} onChange={(geoip_city) => patch({ geoip_city })} />
      </SettingRow>
    </section>
  );
}

function NetworkSection({ draft, patch }: SectionProps) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const countriesQ = useCountries();
  const list = countriesQ.data;
  const cur = draft.default_exit_country;
  const options = [
    { value: '__any', label: t('settings.network.exitAny') },
    ...(list ?? []).map((c) => ({ value: c.code, text: c.name, label: <span className="flex items-center gap-2"><span className="mono w-5 text-xs text-fg-subtle">{c.code}</span>{countryName(c.code, lang) === c.code ? c.name : countryName(c.code, lang)}{!c.available && <span className="text-xs text-warn">{t('geo.noExits')}</span>}</span> })),
  ];
  if (cur && !(list ?? []).some((c) => c.code === cur)) options.push({ value: cur, text: cur, label: <span className="mono">{cur}</span> });
  return (
    <>
      <SettingRow
        icon={Flag}
        title={t('settings.network.exit.title')}
        description={list ? t('settings.network.exit.desc') : t('settings.network.exit.descUnknown')}
        controlId="set-exit"
      >
        {list ? (
          <Select id="set-exit" label={t('settings.network.exit.title')} className="w-[220px]" value={cur ?? '__any'} onChange={(v) => patch({ default_exit_country: v === '__any' ? null : v })} options={options} />
        ) : (
          <Input id="set-exit" mono maxLength={2} className="w-[88px] text-center" value={cur ?? ''} placeholder={t('settings.network.exitAny')} onChange={(e) => patch({ default_exit_country: e.target.value.replace(/[^A-Za-z]/g, '').toUpperCase() || null })} />
        )}
      </SettingRow>
      <SettingRow icon={Shuffle} title={t('settings.network.unique.title')} description={t('settings.network.unique.desc')} controlId="set-unique">
        <Toggle id="set-unique" label={t('settings.network.unique.title')} checked={draft.unique_exit_default} onChange={(unique_exit_default) => patch({ unique_exit_default })} />
      </SettingRow>
      <SettingRow icon={Globe} title={t('settings.network.dns.title')} description={t('settings.network.dns.desc')} controlId="set-dns">
        <Toggle id="set-dns" label={t('settings.network.dns.title')} checked={draft.dns_via_tor} onChange={(dns_via_tor) => patch({ dns_via_tor })} />
      </SettingRow>
      {!draft.dns_via_tor && <Callout tone="warn" role="alert" className="mt-3" title={t('settings.network.dns.offTitle')}>{t('settings.network.dns.offBody')}</Callout>}
      <SettingRow icon={Router} title={t('settings.network.binding.title')} description={t('settings.network.binding.desc')}>
        <Badge tone="ok" className="mono">127.0.0.1</Badge>
      </SettingRow>
      <GeoipBlock draft={draft} patch={patch} />
    </>
  );
}

function EngineSection({ draft, patch }: SectionProps) {
  const { t } = useTranslation();
  const engine = useEngineView();
  const opts: Array<{ value: EngineKind; label: string }> = [
    { value: 'arti', label: t('settings.engine.arti') },
    { value: 'c_tor', label: t('settings.engine.ctor') },
  ];
  if (draft.engine === 'mock') opts.push({ value: 'mock', label: t('settings.engine.mock') });
  const notes = draft.engine === 'arti' ? (['one', 'exclude', 'strict', 'features', 'identity'] as const).map((k) => t(`settings.engine.notes.arti.${k}`)) : draft.engine === 'c_tor' ? (['native', 'strict', 'binary', 'bridges', 'tested'] as const).map((k) => t(`settings.engine.notes.ctor.${k}`)) : [t('settings.engine.notes.mock')];
  return (
    <>
      <SettingRow icon={Cpu} title={t('settings.engine.title')} description={t('settings.engine.desc')}>
        <Segmented<EngineKind> label={t('settings.engine.title')} value={draft.engine} onChange={(e) => patch({ engine: e })} options={opts} />
      </SettingRow>
      <SettingRow icon={Activity} title={t('settings.engine.state')} description={t('settings.engine.stateDesc')}>
        <span className="flex items-center gap-2 text-base"><StatusDot tone={engine.tone} pulse={engine.state === 'bootstrapping'} />{engine.label}</span>
      </SettingRow>
      {engine.error && (
        <Callout tone="danger" role="alert" className="mt-3" title={t('settings.engine.failedTitle')}>
          <span className="selectable block">{engine.error}</span>
          {draft.engine === 'c_tor' && /not found|no such file|missing|PATH|spawn|tor-bin|CIRQUORA_TOR_BIN/i.test(engine.error) && <span className="mt-1 block text-xs">{t('settings.engine.binaryMissing')}</span>}
        </Callout>
      )}
      {draft.engine === 'c_tor' && !engine.error && <p className="mt-3 text-xs text-fg-subtle">{t('settings.engine.binaryDetect')}</p>}
      <Callout tone="info" className="mt-3" title={t('settings.engine.capabilities')}>
        <ul className="list-disc space-y-1 pl-4">{notes.map((n) => <li key={n}>{n}</li>)}</ul>
        <p className="mt-2 text-xs text-fg-subtle">{t('settings.engine.applyNote')}</p>
      </Callout>
    </>
  );
}

function Health({ draft, patch, errors }: SectionProps) {
  const { t } = useTranslation();
  return (
    <>
      <SettingRow icon={Activity} title={t('settings.health.interval.title')} description={t('settings.health.interval.desc', { min: HEALTH_INTERVAL.min, max: HEALTH_INTERVAL.max })} controlId="set-interval" error={errors.health_interval_secs ? t('validation.rangeInt', { min: HEALTH_INTERVAL.min, max: HEALTH_INTERVAL.max }) : null}>
        <NumberInput id="set-interval" aria-label={t('settings.health.interval.title')} value={draft.health_interval_secs} onChange={(health_interval_secs) => patch({ health_interval_secs })} unit="s" invalid={!!errors.health_interval_secs} />
      </SettingRow>
      <SettingRow icon={RefreshCw} title={t('settings.health.reconnect.title')} description={t('settings.health.reconnect.desc')} controlId="set-reconnect">
        <Toggle id="set-reconnect" label={t('settings.health.reconnect.title')} checked={draft.auto_reconnect} onChange={(auto_reconnect) => patch({ auto_reconnect })} />
      </SettingRow>
      <p className="pt-3 text-xs text-fg-subtle">{t('settings.health.note')}</p>
    </>
  );
}

function Privacy({ draft }: SectionProps) {
  const { t } = useTranslation();
  const bullets = ['local', 'noSystem', 'noFallback', 'binding', 'secrets', 'logs', 'probe'] as const;
  return (
    <>
      <SettingRow icon={EyeOff} title={t('settings.privacy.telemetry.title')} description={t('settings.privacy.telemetry.desc')} controlId="set-telemetry">
        <span className="flex items-center gap-2">
          <Badge tone="ok">{t('settings.privacy.telemetry.permanent')}</Badge>
          <Toggle id="set-telemetry" label={t('settings.privacy.telemetry.title')} checked={false} disabled onChange={() => {}} />
        </span>
      </SettingRow>
      {draft.telemetry && <Callout tone="warn" role="alert" className="mt-3">{t('settings.privacy.telemetry.ignored')}</Callout>}
      <SettingRow icon={KeyRound} title={t('settings.privacy.secrets.title')} description={t('settings.privacy.secrets.desc')} />
      <section aria-labelledby="privacy-model" className="mt-4">
        <h3 id="privacy-model" className="mb-2 flex items-center gap-2 text-base font-semibold"><Lock size={15} className="text-accent-text" aria-hidden />{t('settings.privacy.model.title')}</h3>
        <Callout tone="warn" title={t('settings.privacy.model.notVpn')}>{t('settings.privacy.model.notVpnBody')}</Callout>
        <ul className="mt-3 flex flex-col gap-2 text-sm">
          {bullets.map((b) => (
            <li key={b} className="flex gap-2.5"><span aria-hidden className="mt-[7px] h-1 w-1 shrink-0 rounded-full bg-fg-subtle" /><span><span className="font-medium">{t(`settings.privacy.model.${b}.title`)}</span> <span className="text-fg-muted">{t(`settings.privacy.model.${b}.body`)}</span></span></li>
          ))}
        </ul>
      </section>
    </>
  );
}

function Integrations({ draft, patch, errors }: SectionProps) {
  const { t } = useTranslation();
  return (
    <>
      <SettingRow icon={Plug} title={t('settings.integrations.api.title')} description={t('settings.integrations.api.desc')} controlId="set-api">
        <Toggle id="set-api" label={t('settings.integrations.api.title')} checked={draft.api_enabled} onChange={(api_enabled) => patch({ api_enabled })} />
      </SettingRow>
      <SettingRow icon={Router} title={t('settings.integrations.port.title')} description={t('settings.integrations.port.desc', { min: API_PORT.min, max: API_PORT.max })} controlId="set-api-port" error={errors.api_port ? t('validation.rangeInt', { min: API_PORT.min, max: API_PORT.max }) : null}>
        <NumberInput id="set-api-port" aria-label={t('settings.integrations.port.title')} value={draft.api_port} onChange={(api_port) => patch({ api_port })} invalid={!!errors.api_port} disabled={!draft.api_enabled} />
      </SettingRow>
      <Callout tone={draft.api_enabled ? 'warn' : 'info'} className="mt-3" title={t('settings.integrations.security.title')}>
        <ul className="list-disc space-y-1 pl-4">
          <li>{t('settings.integrations.security.loopback')}</li>
          <li>{t('settings.integrations.security.token')}</li>
          {draft.api_enabled && <li>{t('settings.integrations.security.enabled')}</li>}
        </ul>
      </Callout>
    </>
  );
}

function Advanced({ draft, patchLimit, errors }: SectionProps) {
  const { t } = useTranslation();
  return (
    <>
      <section aria-labelledby="adv-limits">
        <h3 id="adv-limits" className="pt-1 text-base font-semibold">{t('settings.advanced.limits.title')}</h3>
        <p className="text-sm text-fg-muted">{t('settings.advanced.limits.desc')}</p>
        <div className="mt-2 grid gap-x-8 sm:grid-cols-2">
          {LIMIT_KEYS.map((k) => {
            const r = LIMIT_RANGES[k];
            const err = errors[`limits.${k}`];
            return (
              <div key={k} className="border-b border-line py-2.5">
                <div className="flex items-center justify-between gap-3">
                  <label htmlFor={`lim-${k}`} className="min-w-0 text-sm">{t(`settings.advanced.limits.${k}`)}</label>
                  <NumberInput id={`lim-${k}`} value={draft.limits[k]} onChange={(n) => patchLimit(k, n)} invalid={!!err} className="w-[112px]" />
                </div>
                <p className={err ? 'mt-1 text-xs text-danger' : 'mt-1 text-xs text-fg-subtle'} role={err ? 'alert' : undefined}>{err ? t('validation.rangeInt', { min: r.min, max: r.max }) : `${r.min.toLocaleString()} – ${r.max.toLocaleString()}`}</p>
              </div>
            );
          })}
        </div>
      </section>
      <section aria-labelledby="adv-profile" className="mt-6">
        <h3 id="adv-profile" className="text-base font-semibold">{t('settings.advanced.profile.title')}</h3>
        <p className="mb-2.5 text-sm text-fg-muted">{t('settings.advanced.profile.desc')}</p>
        <ProfileIO />
      </section>
    </>
  );
}

/** Never navigates the webview: the shell opens allow-listed https links in the system browser. */
function ExtLink({ href, children }: { href: string; children: ReactNode }) {
  const onClick = (e: MouseEvent<HTMLAnchorElement>) => {
    e.preventDefault();
    api.openExternal(href).catch((err: AppError) => toast.error(err.message));
  };
  return <a href={href} onClick={onClick} rel="noopener noreferrer" className="text-accent-text underline-offset-2 hover:underline">{children}</a>;
}

function About() {
  const { t } = useTranslation();
  return (
    <>
      <div className="flex items-center gap-3 border-b border-line pb-4">
        <svg width="36" height="36" viewBox="0 0 24 24" aria-hidden className="shrink-0"><path d="M17.2 7.6A6 6 0 1 0 17.2 16.4" fill="none" stroke="var(--c-accent)" strokeWidth="2.8" strokeLinecap="round" /></svg>
        <div>
          <div className="text-xl font-semibold tracking-tight">{t('app.name')}</div>
          <div className="text-sm text-fg-muted">{t('app.tagline')}</div>
        </div>
        <Badge tone="idle" className="mono ml-auto">{t('settings.about.version', { version: pkg.version })}</Badge>
      </div>
      <Callout tone="info" className="mt-4" title={t('settings.about.unofficial.title')}>{t('settings.about.unofficial.body')}</Callout>
      <UpdatesBlock />
      <SettingRow title={t('settings.about.license.title')} description={t('settings.about.license.body')} />
      <SettingRow title={t('settings.about.geoip.title')} description={<span data-testid="geoip-attribution">{t('settings.about.geoip.body')} <ExtLink href="https://www.maxmind.com">maxmind.com</ExtLink> · <ExtLink href="https://www.maxmind.com/en/geolite2/eula">{t('settings.about.geoip.eula')}</ExtLink> · <ExtLink href="https://creativecommons.org/licenses/by-sa/4.0/">CC BY-SA 4.0</ExtLink></span>} />
      <SettingRow title={t('settings.about.responsible.title')} description={<>{t('settings.about.responsible.body')} <ExtLink href="https://support.torproject.org/abuse/">support.torproject.org/abuse</ExtLink></>} />
      <SettingRow title={t('settings.about.links.title')}>
        <ul className="flex flex-col gap-1 text-right text-sm">
          <li><ExtLink href="https://www.torproject.org/">torproject.org</ExtLink></li>
          <li><ExtLink href="https://gitlab.torproject.org/tpo/core/arti">Arti</ExtLink></li>
          <li><ExtLink href="https://github.com/tnAnGel/Cirquora">{t('settings.about.links.source')}</ExtLink></li>
        </ul>
      </SettingRow>
    </>
  );
}

export function SectionBody({ id, ...p }: SectionProps & { id: SectionId }) {
  switch (id) {
    case 'general': return <General {...p} />;
    case 'appearance': return <Appearance />;
    case 'network': return <NetworkSection {...p} />;
    case 'system': return <SystemSectionBody />;
    case 'engine': return <EngineSection {...p} />;
    case 'health': return <Health {...p} />;
    case 'privacy': return <Privacy {...p} />;
    case 'integrations': return <Integrations {...p} />;
    case 'advanced': return <Advanced {...p} />;
    case 'about': return <About />;
  }
}
