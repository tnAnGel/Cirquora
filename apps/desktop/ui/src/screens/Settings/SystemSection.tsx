import { useEffect, useId, useRef, useState } from 'react';
import { AlertTriangle, Check, Globe, Layers, LifeBuoy, Minus, Network, Plus, Power, ShieldCheck, Shuffle, Timer, X, Ban, Waypoints } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useCountries } from '@/api/hooks';
import type { AppError } from '@/api/types';
import { Badge, Button, Callout, ErrorState, IconButton, Input, NumberInput, Segmented, Select, Toggle } from '@/components/ui';
import { askConfirm } from '@/store/confirmStore';
import { useAppStore } from '@/store/appStore';
import { toast } from '@/store/toastStore';
import { countryName } from '@/lib/format';
import { LANES_DEFAULT, LANES_MAX, LANES_MIN, LANE_ROTATION_MIN_SECS, MAX_EXIT_COUNTRIES, defaultSystemSettings, useRestoreNetwork } from '@/screens/System/data';
import type { DispatchPolicy, Ipv6Policy } from '@/screens/System/data';
import { SettingRow } from './SettingRow';
import { useSystemSettingsEditor } from './systemDraft';

const CODE = /^[A-Za-z]{2}$/;

/** Exit-country allow list: same Select + chips pattern as the proxy dialog; falls back to typing an ISO code when exits are unknown. */
function CountryMultiSelect({ value, onChange, label }: { value: string[]; onChange: (v: string[]) => void; label: string }) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const q = useCountries();
  const countries = q.data ?? [];
  const known = countries.length > 0;
  const byCode = new Map(countries.map((c) => [c.code, c]));
  const [text, setText] = useState('');
  const add = (c: string) => {
    const code = c.toUpperCase();
    if (code && !value.includes(code)) onChange([...value, code]);
  };
  const nameOf = (code: string) => {
    const n = countryName(code, lang);
    return n === code ? byCode.get(code)?.name ?? code : n;
  };
  const submit = () => {
    if (!CODE.test(text)) return;
    add(text);
    setText('');
  };
  return (
    <div className="flex w-full flex-col gap-1.5">
      {known ? (
        <Select
          label={label}
          size="sm"
          className="w-full max-w-[320px]"
          value=""
          placeholder={t('settings.system.countries.pick')}
          onChange={add}
          options={countries.filter((c) => !value.includes(c.code)).map((c) => ({
            value: c.code,
            text: `${c.name} ${c.code}`,
            label: (
              <span className="flex items-center gap-2">
                <span className="mono w-5 text-xs text-fg-subtle">{c.code}</span>
                {nameOf(c.code)}
                {!c.available && <span className="text-xs text-warn">{t('geo.noExits')}</span>}
              </span>
            ),
          }))}
        />
      ) : (
        <>
          <p className="flex items-start gap-1.5 text-xs text-fg-muted">
            <AlertTriangle size={13} className="mt-px shrink-0 text-warn" aria-hidden />
            {t('geo.listUnknown')}
          </p>
          <div className="flex gap-1.5">
            <Input
              aria-label={label}
              mono
              value={text}
              maxLength={2}
              placeholder={t('geo.codePlaceholder')}
              onChange={(e) => setText(e.target.value.replace(/[^A-Za-z]/g, '').toUpperCase())}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  submit();
                }
              }}
              className="h-7 w-16 text-sm"
            />
            <Button size="sm" disabled={!CODE.test(text)} onClick={submit}>{t('geo.addCode')}</Button>
          </div>
        </>
      )}
      <div className="flex min-h-6 flex-wrap gap-1">
        {value.length === 0 && <span className="text-xs text-fg-subtle">{t('settings.system.countries.any')}</span>}
        {value.map((code) => (
          <span key={code} className="inline-flex h-6 items-center gap-1 rounded-md border border-line-strong bg-surface-2 pr-0.5 pl-1.5 text-sm">
            <span className="mono text-xs">{code}</span>
            {nameOf(code)}
            <IconButton size="sm" label={t('geo.remove', { code })} icon={<X size={11} />} onClick={() => onChange(value.filter((c) => c !== code))} className="!h-5 !w-5" />
          </span>
        ))}
      </div>
    </div>
  );
}

function LanesControl({ value, onChange, invalid, describedBy }: { value: number; onChange: (n: number) => void; invalid: boolean; describedBy: string }) {
  const { t } = useTranslation();
  const id = useId();
  const inRange = Number.isInteger(value) && value >= LANES_MIN && value <= LANES_MAX;
  const sliderValue = inRange ? value : Number.isNaN(value) ? LANES_DEFAULT : Math.min(LANES_MAX, Math.max(LANES_MIN, value));
  return (
    <div className="flex flex-wrap items-center gap-3">
      <div className="flex items-center gap-2">
        <IconButton label={t('settings.system.lanes.dec')} icon={<Minus size={14} />} disabled={inRange && value <= LANES_MIN} onClick={() => onChange(Math.max(LANES_MIN, sliderValue - (inRange ? 1 : 0)))} />
        <input
          id={`${id}-range`}
          type="range"
          min={LANES_MIN}
          max={LANES_MAX}
          step={1}
          value={sliderValue}
          aria-label={t('settings.system.lanes.title')}
          aria-valuetext={t('settings.system.lanes.valueText', { count: sliderValue })}
          aria-describedby={describedBy}
          onChange={(e) => onChange(Number(e.target.value))}
          className="h-5 w-[168px] cursor-pointer accent-[var(--c-accent)]"
        />
        <IconButton label={t('settings.system.lanes.inc')} icon={<Plus size={14} />} disabled={inRange && value >= LANES_MAX} onClick={() => onChange(Math.min(LANES_MAX, sliderValue + (inRange ? 1 : 0)))} />
      </div>
      <NumberInput id={`${id}-num`} aria-label={t('settings.system.lanes.valueLabel')} aria-describedby={describedBy} className="!w-[72px]" value={value} invalid={invalid} onChange={onChange} />
    </div>
  );
}

export function SystemSectionBody() {
  const { t } = useTranslation();
  const ed = useSystemSettingsEditor();
  const restore = useRestoreNetwork();
  const { draft, patch, errors } = ed;

  if (ed.query.isError && !draft) return <ErrorState title={t('settings.system.loadFailed')} error={ed.query.error} onRetry={() => void ed.query.refetch()} />;
  if (!draft) return <div aria-busy className="py-4 text-sm text-fg-muted">{t('common.loading')}</div>;

  const setProtection = (on: boolean) => {
    if (on) return patch({ ip_protection: true });
    askConfirm({
      title: t('settings.system.protection.offConfirm.title'),
      body: t('settings.system.protection.offConfirm.body'),
      confirmLabel: t('settings.system.protection.offConfirm.confirm'),
      destructive: true,
      run: () => patch({ ip_protection: false }),
    });
  };
  const rotationOn = draft.lane_rotation_secs !== null;
  const lanesErr = errors.lanes ? t('settings.system.errors.lanesRange', { min: LANES_MIN, max: LANES_MAX }) : null;
  const rotErr = errors.lane_rotation_secs ? t('settings.system.errors.rotationFloor', { min: LANE_ROTATION_MIN_SECS }) : null;
  const countriesErr = errors.exit_countries ? t('settings.system.errors.tooManyCountries', { max: MAX_EXIT_COUNTRIES }) : null;
  const doRestore = () =>
    askConfirm({
      title: t('settings.system.restore.confirm.title'),
      body: t('settings.system.restore.confirm.body'),
      confirmLabel: t('settings.system.restore.button'),
      destructive: true,
      run: () =>
        restore.mutateAsync().then(
          () => toast.success(t('system.restore.done')),
          (e: AppError) => toast.error(t('system.restore.failed'), e.message),
        ),
    });

  return (
    <>
      <SettingRow icon={Layers} title={t('settings.system.lanes.title')} description={t('settings.system.lanes.desc', { min: LANES_MIN, max: LANES_MAX, def: LANES_DEFAULT })} error={lanesErr}>
        <LanesControl value={draft.lanes} onChange={(lanes) => patch({ lanes })} invalid={!!errors.lanes} describedBy="lanes-range-hint" />
        <span id="lanes-range-hint" className="sr-only">{t('settings.system.lanes.rangeHint', { min: LANES_MIN, max: LANES_MAX })}</span>
      </SettingRow>

      <SettingRow
        icon={ShieldCheck}
        title={t('settings.system.protection.title')}
        description={
          <>
            <span>{t('settings.system.protection.desc')}</span>
            {!draft.ip_protection && <span className="mt-1 block text-warn">{t('settings.system.protection.offWarning')}</span>}
          </>
        }
      >
        <Segmented<'on' | 'off'>
          label={t('settings.system.protection.title')}
          value={draft.ip_protection ? 'on' : 'off'}
          onChange={(v) => setProtection(v === 'on')}
          options={[
            { value: 'on', label: t('settings.system.protection.on') },
            { value: 'off', label: t('common.off') },
          ]}
        />
      </SettingRow>

      <SettingRow icon={Shuffle} title={t('settings.system.dispatch.title')} description={t(`settings.system.dispatch.desc_${draft.dispatch}`)}>
        <Segmented<DispatchPolicy>
          label={t('settings.system.dispatch.title')}
          value={draft.dispatch}
          onChange={(dispatch) => patch({ dispatch })}
          options={[
            { value: 'sticky', label: t('settings.system.dispatch.sticky') },
            { value: 'round_robin', label: t('settings.system.dispatch.round_robin') },
          ]}
        />
      </SettingRow>

      <SettingRow icon={Timer} title={t('settings.system.rotation.title')} description={t('settings.system.rotation.desc', { min: LANE_ROTATION_MIN_SECS })} error={rotErr}>
        <div className="flex items-center gap-2.5">
          <Toggle label={t('settings.system.rotation.title')} checked={rotationOn} onChange={(on) => patch({ lane_rotation_secs: on ? 300 : null })} />
          {rotationOn ? (
            <NumberInput aria-label={t('settings.system.rotation.secs')} unit="s" value={draft.lane_rotation_secs ?? NaN} invalid={!!errors.lane_rotation_secs} onChange={(n) => patch({ lane_rotation_secs: n })} />
          ) : (
            <span className="text-sm text-fg-subtle">{t('settings.system.rotation.never')}</span>
          )}
        </div>
      </SettingRow>

      <SettingRow icon={Network} title={t('settings.system.lan.title')} description={t('settings.system.lan.desc')} controlId="sys-lan">
        <Toggle id="sys-lan" label={t('settings.system.lan.title')} checked={draft.lan_exempt} onChange={(lan_exempt) => patch({ lan_exempt })} />
      </SettingRow>

      <SettingRow icon={Waypoints} title={t('settings.system.ipv6.title')} description={t(`settings.system.ipv6.desc_${draft.ipv6}`)}>
        <Segmented<Ipv6Policy>
          label={t('settings.system.ipv6.title')}
          value={draft.ipv6}
          onChange={(ipv6) => patch({ ipv6 })}
          options={[
            { value: 'block', label: t('settings.system.ipv6.block') },
            { value: 'route', label: t('settings.system.ipv6.route') },
          ]}
        />
      </SettingRow>

      <SettingRow icon={Ban} title={t('settings.system.udp.title')} description={t('settings.system.udp.desc')}>
        <Badge tone="idle" className="h-6 px-2 text-sm" title={t('settings.system.udp.readonly')}>{t('settings.system.udp.blocked')}</Badge>
      </SettingRow>

      <SettingRow icon={Globe} title={t('settings.system.countries.title')} description={t('settings.system.countries.desc')} stacked error={countriesErr}>
        <CountryMultiSelect label={t('settings.system.countries.title')} value={draft.exit_countries} onChange={(exit_countries) => patch({ exit_countries })} />
      </SettingRow>

      <SettingRow icon={Power} title={t('settings.system.auto.title')} description={t('settings.system.auto.desc')} controlId="sys-auto">
        <Toggle id="sys-auto" label={t('settings.system.auto.title')} checked={draft.auto_connect} onChange={(auto_connect) => patch({ auto_connect })} />
      </SettingRow>

      <SettingRow icon={LifeBuoy} title={t('settings.system.restore.title')} description={t('settings.system.restore.desc')}>
        <Button variant="danger" loading={restore.isPending} onClick={doRestore}>{t('settings.system.restore.button')}</Button>
      </SettingRow>

      <section aria-labelledby="sys-scope" className="mt-5">
        <h3 id="sys-scope" className="mb-2 text-base font-semibold">{t('settings.system.scope.title')}</h3>
        <div className="grid gap-2.5 sm:grid-cols-2">
          <Callout tone="info" title={t('settings.system.scope.yesTitle')}>
            <ul className="list-disc space-y-0.5 pl-4">
              {(['tcp', 'dns', 'udp', 'ipv6'] as const).map((k) => <li key={k}>{t(`settings.system.scope.yes_${k}`)}</li>)}
            </ul>
          </Callout>
          <Callout tone="warn" title={t('settings.system.scope.noTitle')}>
            <ul className="list-disc space-y-0.5 pl-4">
              {(['fingerprint', 'webrtc', 'account', 'lan', 'unverified'] as const).map((k) => <li key={k}>{t(`settings.system.scope.no_${k}`)}</li>)}
            </ul>
          </Callout>
        </div>
      </section>
    </>
  );
}

/** Footer for this category: it has its own draft (`SystemSettings`), separate from `AppSettings`. */
export function SystemFooter() {
  const { t } = useTranslation();
  const ed = useSystemSettingsEditor();
  const { dirty, invalid } = ed;
  const doSave = () => ed.save(() => toast.success(t('settings.saved')));
  const saveRef = useRef(doSave);
  useEffect(() => {
    saveRef.current = doSave;
  });
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
        e.preventDefault();
        saveRef.current();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  useEffect(() => {
    if (!dirty) return;
    const onUnload = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener('beforeunload', onUnload);
    return () => window.removeEventListener('beforeunload', onUnload);
  }, [dirty]);

  const resetAll = () =>
    askConfirm({
      title: t('settings.system.resetConfirm.title'),
      body: t('settings.system.resetConfirm.body'),
      confirmLabel: t('settings.reset'),
      destructive: true,
      run: () => ed.resetToDefaults({ ...defaultSystemSettings(), mode: ed.draft?.mode ?? 'proxy_pool' }),
    });

  return (
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-t border-line bg-surface px-4 py-2.5">
      <div className="min-w-[150px] flex-1 text-sm" aria-live="polite">
        {invalid ? (
          <span className="text-danger">{t('settings.invalid')}</span>
        ) : dirty ? (
          <span className="flex items-center gap-1.5 text-warn"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-warn" />{t('settings.unsaved')}</span>
        ) : (
          <span className="flex items-center gap-1.5 text-fg-subtle"><Check size={13} aria-hidden />{t('settings.allSaved')}</span>
        )}
      </div>
      <Button onClick={resetAll}>{t('settings.reset')}</Button>
      <Button disabled={!dirty} onClick={ed.discard}>{t('settings.discard')}</Button>
      <Button variant="primary" disabled={!ed.canSave} loading={ed.saving} onClick={doSave}>{t('settings.save')}</Button>
    </div>
  );
}
