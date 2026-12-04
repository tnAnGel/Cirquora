import { useEffect, useMemo, useRef, useState } from 'react';
import { AlertTriangle, Shuffle, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { api } from '@/api/client';
import { useCountries, useGroups, useSaveProxy, useSettings } from '@/api/hooks';
import type { AppError, Country, GeoPolicy, ProxyConfig } from '@/api/types';
import { Button, Dialog, Field, IconButton, Input, Segmented, Select, Toggle, cn } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { toast } from '@/store/toastStore';
import { countryName } from '@/lib/format';
import { hasErrors, isLoopback, validateDraft } from '@/lib/validation';
import type { ProxyDraft } from '@/lib/validation';
import { useAppStore } from '@/store/appStore';
import { RotationFields } from '@/components/rotation/RotationFields';
import { intervalInvalid, modeOf, rotationFrom } from '@/lib/rotation';
import { effectiveAutoRecover, withAutoRecover } from '@/lib/geo';
import type { RotationMode } from '@/lib/rotation';
import { useBatchCreate } from './useBatchCreate';

export function draftFrom(c: ProxyConfig | null, defaults: { name: string }): ProxyDraft {
  const geo = c?.overrides.geo;
  return {
    name: c?.name ?? defaults.name,
    port: c ? String(c.listen_port) : '',
    listenIp: c?.listen_ip ?? '127.0.0.1',
    allowExternal: c?.allow_external ?? false,
    authUser: c?.auth?.username ?? '',
    authSecret: '',
    externalAck: !!c?.allow_external,
    allow: geo?.allow ?? [],
    exclude: geo?.exclude ?? [],
  };
}

export function ProxyDialog({
  editing,
  defaultGroup,
  initialMode = 'single',
  onClose,
}: {
  editing: ProxyConfig | null;
  initialMode?: 'single' | 'multiple';
  defaultGroup: string | null;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const countriesQ = useCountries();
  const groupsQ = useGroups();
  const save = useSaveProxy();
  const settingsQ = useSettings();
  const configs = useProxyStore((s) => s.configs);
  const count = useProxyStore((s) => s.order.length);

  const [id] = useState(() => editing?.id ?? crypto.randomUUID());
  const [draft, setDraft] = useState<ProxyDraft>(() => draftFrom(editing, { name: `Proxy #${count + 1}` }));
  const [protocol, setProtocol] = useState(editing?.protocol ?? 'socks5');
  const [group, setGroup] = useState<string>(editing?.group ?? defaultGroup ?? '__none');
  const [strict, setStrict] = useState(editing?.overrides.geo?.strict ?? false);
  const [autoStart, setAutoStart] = useState(editing?.auto_start ?? true);
  const [uniqueExit, setUniqueExit] = useState(editing?.unique_exit ?? true);
  const uniqueTouched = useRef(!!editing);
  const [autoRecover, setAutoRecover] = useState(() => effectiveAutoRecover(editing, null));
  const autoRecoverTouched = useRef(false);
  const [rotMode, setRotMode] = useState<RotationMode>(modeOf(editing?.rotation));
  const [rotSecs, setRotSecs] = useState<number>(editing?.rotation?.interval_secs ?? 60);
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [submitted, setSubmitted] = useState(false);
  const [mode, setMode] = useState<'single' | 'multiple'>(editing ? 'single' : initialMode);
  const multi = mode === 'multiple';
  const batch = useBatchCreate({ active: multi, defaultGroup, onClose });
  const batchBusy = batch.phase !== 'form';
  const [serverError, setServerError] = useState<AppError | null>(null);
  const [suggesting, setSuggesting] = useState(false);

  const patch = (p: Partial<ProxyDraft>) => setDraft((d) => ({ ...d, ...p }));
  const touch = (k: string) => setTouched((s) => ({ ...s, [k]: true }));

  // Intelligent default: pre-fill a free port for new proxies.
  useEffect(() => {
    if (editing) return;
    let live = true;
    api.suggestPort().then((p) => live && setDraft((d) => (d.port ? d : { ...d, port: String(p) }))).catch(() => {});
    return () => {
      live = false;
    };
  }, [editing]);

  // Intelligent default for new endpoints: the group's suggestion, else the app-wide setting.
  const groupList = groupsQ.data;
  const appUniqueDefault = settingsQ.data?.unique_exit_default;
  useEffect(() => {
    if (editing || uniqueTouched.current) return;
    const g = groupList?.find((x) => x.id === group);
    setUniqueExit(g?.defaults.unique_exit ?? appUniqueDefault ?? true);
  }, [editing, group, groupList, appUniqueDefault]);

  // Auto-recover shows the effective value: the endpoint's own override, else the (selected) group's
  // default, else on. It follows the group choice until the user decides.
  useEffect(() => {
    if (!groupList || autoRecoverTouched.current) return;
    setAutoRecover(effectiveAutoRecover(editing, groupList.find((x) => x.id === group) ?? null));
  }, [editing, group, groupList]);

  const others = useMemo(() => Object.values(configs), [configs]);
  const errors = validateDraft(draft, id, others, { hasExistingSecret: !!editing?.auth });
  type ErrKey = 'name' | 'port' | 'listenIp' | 'auth' | 'ack' | 'geo';
  const msg = (k: ErrKey) => {
    const e = (submitted || touched[k]) && errors[k] ? errors[k] : null;
    return e ? t(`validation.${e}`, { name: errors.portConflictWith ?? '' }) : null;
  };

  const countries = useMemo(() => countriesQ.data ?? [], [countriesQ.data]);
  const byCode = useMemo(() => new Map(countries.map((c) => [c.code, c])), [countries]);
  const unavailable = [...draft.allow].filter((c) => byCode.get(c)?.available === false);

  const suggest = async () => {
    setSuggesting(true);
    try {
      patch({ port: String(await api.suggestPort()) });
      touch('port');
    } catch (e) {
      toast.error(t('dialog.saveFailed'), (e as AppError).message);
    } finally {
      setSuggesting(false);
    }
  };

  const submit = async () => {
    if (multi) {
      const geo: GeoPolicy | null = draft.allow.length || draft.exclude.length || strict ? { allow: draft.allow, exclude: draft.exclude, strict } : null;
      await batch.start({
        protocol,
        geo,
        autoStart,
        uniqueExit,
        autoRecover,
        rotation: rotationFrom(rotMode, rotSecs),
        geoInvalid: draft.allow.some((c) => draft.exclude.includes(c)),
        rotationInvalid: intervalInvalid(rotMode, rotSecs),
      });
      return;
    }
    setSubmitted(true);
    setServerError(null);
    if (hasErrors(errors) || intervalInvalid(rotMode, rotSecs)) return;
    const geo: GeoPolicy | null = draft.allow.length || draft.exclude.length || strict ? { allow: draft.allow, exclude: draft.exclude, strict } : null;
    const secretRef = editing?.auth?.secret_ref ?? `cirquora/proxy/${id}`;
    const config: ProxyConfig = {
      id,
      name: draft.name.trim(),
      group: group === '__none' ? null : group,
      listen_ip: draft.allowExternal ? draft.listenIp.trim() : '127.0.0.1',
      listen_port: Number(draft.port),
      protocol,
      overrides: {
        ...(editing?.overrides ?? {}),
        geo,
        recovery: withAutoRecover(editing?.overrides.recovery, groupList?.find((x) => x.id === group) ?? null, autoRecover),
      },
      allow_external: draft.allowExternal,
      auth: draft.allowExternal ? { username: draft.authUser.trim(), secret_ref: secretRef } : null,
      auto_start: autoStart,
      unique_exit: uniqueExit,
      rotation: rotationFrom(rotMode, rotSecs),
    };
    try {
      await save.mutateAsync({
        config,
        isNew: !editing,
        secret: draft.allowExternal && draft.authSecret ? { ref: secretRef, value: draft.authSecret } : undefined,
      });
      toast.success(editing ? t('dialog.saved') : t('dialog.created'));
      onClose();
    } catch (e) {
      setServerError(e as AppError);
    }
  };

  const addCountry = (list: 'allow' | 'exclude', code: string) => {
    if (!code) return;
    patch({ [list]: [...new Set([...draft[list], code])] } as Partial<ProxyDraft>);
  };
  const removeCountry = (list: 'allow' | 'exclude', code: string) =>
    patch({ [list]: draft[list].filter((c) => c !== code) } as Partial<ProxyDraft>);

  const countryOptions = (list: 'allow' | 'exclude') =>
    countries
      .filter((c: Country) => !draft.allow.includes(c.code) && !draft.exclude.includes(c.code))
      .map((c) => ({
        value: c.code,
        text: c.name,
        label: (
          <span className="flex items-center gap-2">
            <span className="mono w-5 text-xs text-fg-subtle">{c.code}</span>
            {countryName(c.code, lang)}
            {!c.available && list === 'allow' && <span className="text-xs text-warn">{t('dialog.unavailable')}</span>}
          </span>
        ),
      }));

  const chips = (list: 'allow' | 'exclude') => (
    <div className="flex flex-wrap gap-1">
      {draft[list].map((code) => (
        <span
          key={code}
          className={cn(
            'inline-flex h-6 items-center gap-1 rounded-md border pr-0.5 pl-1.5 text-sm',
            byCode.get(code)?.available === false && list === 'allow' ? 'border-warn text-warn' : 'border-line-strong bg-surface-2',
          )}
        >
          <span className="mono text-xs">{code}</span>
          {countryName(code, lang)}
          <IconButton size="sm" label={t('dialog.remove', { code })} icon={<X size={11} />} onClick={() => removeCountry(list, code)} className="!h-5 !w-5" />
        </span>
      ))}
    </div>
  );

  const protocolField = (
    <div className="flex flex-col gap-1">
      <span className="text-sm font-medium text-fg-muted">{t('dialog.protocol')}</span>
      <Segmented
        fullWidth
        label={t('dialog.protocol')}
        value={protocol}
        onChange={setProtocol}
        options={[
          { value: 'socks5', label: 'SOCKS5' },
          { value: 'http_connect', label: 'HTTP CONNECT' },
        ]}
      />
    </div>
  );

  const groups = groupsQ.data ?? [];

  return (
    <Dialog
      open
      onOpenChange={(o) => {
        if (o) return;
        if (batch.phase === 'running') batch.stop();
        else if (batch.phase === 'form') onClose();
      }}
      title={editing ? t('dialog.editTitle') : multi ? t('dialog.batch.dialogTitle') : t('dialog.newTitle')}
      width="md"
      footer={
        batchBusy ? (
          batch.footer
        ) : (
          <>
            <Button onClick={onClose}>{t('common.cancel')}</Button>
            <Button variant="primary" loading={save.isPending} onClick={() => void submit()}>
              {editing ? t('common.save') : multi ? batch.submitLabel : t('common.create')}
            </Button>
          </>
        )
      }
    >
      <form
        className="flex flex-col gap-3.5"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        noValidate
      >
        {serverError && (
          <div role="alert" className="rounded-md bg-danger-soft px-3 py-2 text-sm text-danger">
            <div className="font-medium">{t('dialog.saveFailed')}</div>
            <div className="selectable mt-0.5">{serverError.message}</div>
          </div>
        )}

        {!editing && !batchBusy && (
          <Segmented<'single' | 'multiple'>
            fullWidth
            label={t('dialog.mode')}
            value={mode}
            onChange={setMode}
            options={[
              { value: 'single', label: t('dialog.modeSingle') },
              { value: 'multiple', label: t('dialog.modeMultiple') },
            ]}
          />
        )}
        {batchBusy ? (
          batch.progress
        ) : (
          <>
            {multi ? batch.fields : (
              <>
        <Field label={t('dialog.name')} error={msg('name')}>
          {(p) => (
            <Input {...p} autoFocus value={draft.name} placeholder={t('dialog.namePlaceholder')} onChange={(e) => patch({ name: e.target.value })} onBlur={() => touch('name')} maxLength={80} />
          )}
        </Field>

        <Field label={t('dialog.port')} error={msg('port')}>
            {(p) => (
              <div className="flex gap-1.5">
                <Input {...p} mono inputMode="numeric" className="shrink-0" style={{ width: 88 }} value={draft.port} onChange={(e) => patch({ port: e.target.value.replace(/\D/g, '').slice(0, 5) })} onBlur={() => touch('port')} />
                <Button loading={suggesting} onClick={() => void suggest()} className="shrink-0">
                  <Shuffle size={13} aria-hidden /> {t('dialog.suggestPort')}
                </Button>
              </div>
            )}
          </Field>
        {protocolField}
        <Field label={t('dialog.group')}>
          {(p) => (
            <Select
              id={p.id}
              label={t('dialog.group')}
              className="w-full"
              value={group}
              onChange={setGroup}
              options={[{ value: '__none', label: t('dialog.groupNone') }, ...groups.map((g) => ({ value: g.id, label: g.name, text: g.name }))]}
            />
          )}
        </Field>

              </>
            )}
            {multi && protocolField}
        <fieldset className="flex flex-col gap-2 rounded-md border border-line p-3">
          <legend className="px-1 text-sm font-medium text-fg-muted">{t('dialog.exit')}</legend>
          <p className="text-xs text-fg-subtle">{t('dialog.exitHint')}</p>
          <div className="grid gap-2 sm:grid-cols-2">
            <div className="flex flex-col gap-1.5">
              <span className="text-xs font-medium text-fg-muted">{t('dialog.allow')}</span>
              <Select label={t('dialog.allow')} value="" onChange={(c) => addCountry('allow', c)} placeholder={t('dialog.pickCountries')} options={countryOptions('allow')} className="w-full" size="sm" />
              {chips('allow')}
            </div>
            <div className="flex flex-col gap-1.5">
              <span className="text-xs font-medium text-fg-muted">{t('dialog.exclude')}</span>
              <Select label={t('dialog.exclude')} value="" onChange={(c) => addCountry('exclude', c)} placeholder={t('dialog.pickCountries')} options={countryOptions('exclude')} className="w-full" size="sm" />
              {chips('exclude')}
            </div>
          </div>
          {msg('geo') && <p role="alert" className="text-xs text-danger">{msg('geo')}</p>}
          {unavailable.length > 0 && (
            <p className="flex items-start gap-1.5 text-xs text-warn">
              <AlertTriangle size={13} className="mt-px shrink-0" aria-hidden />
              {unavailable.map((c) => countryName(c, lang)).join(', ')}: {t('dialog.unavailable')}
            </p>
          )}
          <div className="mt-1 flex items-start justify-between gap-3">
            <div>
              <label htmlFor="strict" className="text-base">{t('dialog.strict')}</label>
              <p className="text-xs text-fg-subtle">{t('dialog.strictHint')}</p>
            </div>
            <Toggle id="strict" label={t('dialog.strict')} checked={strict} onChange={setStrict} />
          </div>
        </fieldset>

        <fieldset className="flex flex-col gap-2 rounded-md border border-line p-3">
          <legend className="px-1 text-sm font-medium text-fg-muted">{t('rotation.section')}</legend>
          <RotationFields
            idPrefix="px"
            unique={uniqueExit}
            onUnique={(v) => { uniqueTouched.current = true; setUniqueExit(v); }}
            mode={rotMode}
            onMode={setRotMode}
            secs={rotSecs}
            onSecs={setRotSecs}
            defaultLabel={t('rotation.defaultProxy')}
          />
        </fieldset>

        <div className="flex items-center justify-between gap-3">
          <label htmlFor="autostart" className="text-base">{t('dialog.autoStart')}</label>
          <Toggle id="autostart" label={t('dialog.autoStart')} checked={autoStart} onChange={setAutoStart} />
        </div>
        <div className="flex items-start justify-between gap-3">
          <div>
            <label htmlFor="autorecover" className="text-base">{t('dialog.autoRecover')}</label>
            <p className="text-xs text-fg-subtle">{t('dialog.autoRecoverHint')}</p>
          </div>
          <Toggle id="autorecover" label={t('dialog.autoRecover')} checked={autoRecover} onChange={(v) => { autoRecoverTouched.current = true; setAutoRecover(v); }} />
        </div>

        {!multi && (
        <fieldset className={cn('flex flex-col gap-2.5 rounded-md border p-3', draft.allowExternal ? 'border-warn' : 'border-line')}>
          <legend className="px-1 text-sm font-medium text-fg-muted">{t('dialog.bindAddress')}</legend>
          <div className="flex items-start justify-between gap-3">
            <div>
              <label htmlFor="external" className="text-base">{t('dialog.external')}</label>
              <p className="text-xs text-fg-subtle">{draft.allowExternal ? t('dialog.externalHint') : t('dialog.bindLoopbackHint')}</p>
            </div>
            <Toggle
              id="external"
              label={t('dialog.external')}
              checked={draft.allowExternal}
              onChange={(v) =>
                patch({ allowExternal: v, listenIp: v ? (isLoopback(draft.listenIp) ? '0.0.0.0' : draft.listenIp) : '127.0.0.1', externalAck: false })
              }
            />
          </div>
          {draft.allowExternal && (
            <>
              <div role="alert" className="flex gap-2 rounded-md bg-warn-soft px-2.5 py-2 text-sm">
                <AlertTriangle size={15} className="mt-0.5 shrink-0 text-warn" aria-hidden />
                <div>
                  <div className="font-medium text-warn">{t('dialog.externalWarningTitle')}</div>
                  <div className="mt-0.5 text-fg-muted">{t('dialog.externalWarningBody')}</div>
                </div>
              </div>
              <Field label={t('dialog.bindAddress')} error={msg('listenIp')}>
                {(p) => <Input {...p} mono value={draft.listenIp} onChange={(e) => patch({ listenIp: e.target.value })} onBlur={() => touch('listenIp')} />}
              </Field>
              <div className="grid gap-2.5 sm:grid-cols-2">
                <Field label={t('dialog.authUser')} error={msg('auth')}>
                  {(p) => <Input {...p} autoComplete="off" value={draft.authUser} onChange={(e) => patch({ authUser: e.target.value })} onBlur={() => touch('auth')} />}
                </Field>
                <Field label={t('dialog.authSecret')} hint={editing?.auth ? t('dialog.authSecretKeep') : undefined}>
                  {(p) => <Input {...p} type="password" autoComplete="new-password" value={draft.authSecret} onChange={(e) => patch({ authSecret: e.target.value })} onBlur={() => touch('auth')} />}
                </Field>
              </div>
              <div>
                <label className="flex items-center gap-2 text-sm">
                  <input type="checkbox" checked={draft.externalAck} onChange={(e) => patch({ externalAck: e.target.checked })} className="cq-check" />
                  {t('dialog.externalAck')}
                </label>
                {msg('ack') && <p role="alert" className="mt-1 text-xs text-danger">{msg('ack')}</p>}
              </div>
            </>
          )}
        </fieldset>
        )}
          </>
        )}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
