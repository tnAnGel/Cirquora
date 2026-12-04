import { useState } from 'react';
import { AlertTriangle, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { Country, GeoPolicy } from '@/api/types';
import { IconButton, Input, Button, Select, Toggle, cn } from '@/components/ui';
import { useAppStore } from '@/store/appStore';
import { countryName } from '@/lib/format';
import { policyOverlap, strictUnsatisfiable, unreachableAllowed } from '@/lib/geo';

const CODE = /^[A-Za-z]{2}$/;

/**
 * Allow / exclude / strict editor shared by groups and geo profiles. When the engine has not reported a country list
 * (unknown), it falls back to typing an ISO code so a policy can still be authored honestly.
 */
export function GeoPolicyEditor({
  value,
  onChange,
  countries,
  idPrefix,
}: {
  value: GeoPolicy;
  onChange: (p: GeoPolicy) => void;
  /** `undefined`/empty means the engine has not reported exits (unknown). */
  countries: Country[] | undefined;
  idPrefix: string;
}) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const known = !!countries && countries.length > 0;
  const byCode = new Map((countries ?? []).map((c) => [c.code, c]));
  const overlap = policyOverlap(value);
  const unreachable = unreachableAllowed(value, countries);
  const blocked = strictUnsatisfiable(value, countries);

  const add = (list: 'allow' | 'exclude', code: string) => {
    const c = code.toUpperCase();
    if (!c) return;
    const other = list === 'allow' ? 'exclude' : 'allow';
    onChange({ ...value, [list]: [...new Set([...value[list], c])], [other]: value[other].filter((x) => x !== c) });
  };
  const remove = (list: 'allow' | 'exclude', code: string) => onChange({ ...value, [list]: value[list].filter((c) => c !== code) });

  const options = (list: 'allow' | 'exclude') =>
    (countries ?? [])
      .filter((c) => !value.allow.includes(c.code) && !value.exclude.includes(c.code))
      .map((c) => ({
        value: c.code,
        text: `${c.name} ${c.code}`,
        label: (
          <span className="flex items-center gap-2">
            <span className="mono w-5 text-xs text-fg-subtle">{c.code}</span>
            {countryName(c.code, lang) === c.code ? c.name : countryName(c.code, lang)}
            {!c.available && list === 'allow' && <span className="text-xs text-warn">{t('geo.noExits')}</span>}
          </span>
        ),
      }));

  const column = (list: 'allow' | 'exclude') => (
    <div className="flex min-w-0 flex-col gap-1.5">
      <span className="text-xs font-medium text-fg-muted" id={`${idPrefix}-${list}`}>{t(`geo.${list}`)}</span>
      {known ? (
        <Select label={t(`geo.${list}`)} value="" onChange={(c) => add(list, c)} placeholder={t('geo.pick')} options={options(list)} className="w-full" size="sm" />
      ) : (
        <CodeInput label={t(`geo.${list}`)} onAdd={(c) => add(list, c)} />
      )}
      <div className="flex min-h-6 flex-wrap gap-1">
        {value[list].length === 0 && <span className="text-xs text-fg-subtle">{list === 'allow' ? t('geo.anyCountry') : t('geo.nothingExcluded')}</span>}
        {value[list].map((code) => {
          const warn = list === 'allow' && known && byCode.get(code)?.available !== true;
          return (
            <span key={code} className={cn('inline-flex h-6 items-center gap-1 rounded-md border pr-0.5 pl-1.5 text-sm', warn ? 'border-warn text-warn' : 'border-line-strong bg-surface-2')}>
              <span className="mono text-xs">{code}</span>
              {byCode.get(code) ? countryName(code, lang) === code ? byCode.get(code)!.name : countryName(code, lang) : countryName(code, lang)}
              <IconButton size="sm" label={t('geo.remove', { code })} icon={<X size={11} />} onClick={() => remove(list, code)} className="!h-5 !w-5" />
            </span>
          );
        })}
      </div>
    </div>
  );

  return (
    <div className="flex flex-col gap-2.5">
      {!known && (
        <p className="flex items-start gap-1.5 text-xs text-fg-muted">
          <AlertTriangle size={13} className="mt-px shrink-0 text-warn" aria-hidden />
          {t('geo.listUnknown')}
        </p>
      )}
      <div className="grid gap-3 sm:grid-cols-2">
        {column('allow')}
        {column('exclude')}
      </div>
      {overlap.length > 0 && <p role="alert" className="text-xs text-danger">{t('validation.geoOverlap')}</p>}
      {unreachable.length > 0 && !blocked && (
        <p className="flex items-start gap-1.5 text-xs text-warn">
          <AlertTriangle size={13} className="mt-px shrink-0" aria-hidden />
          {t('geo.someUnreachable', { list: unreachable.join(', ') })}
        </p>
      )}
      {blocked && (
        <p role="alert" className="flex items-start gap-1.5 text-xs text-danger">
          <AlertTriangle size={13} className="mt-px shrink-0" aria-hidden />
          {t('geo.strictBlocked')}
        </p>
      )}
      <div className="flex items-start justify-between gap-3">
        <div>
          <label htmlFor={`${idPrefix}-strict`} className="text-base">{t('geo.strict')}</label>
          <p className="text-xs text-fg-subtle">{t('geo.strictHint')}</p>
        </div>
        <Toggle id={`${idPrefix}-strict`} label={t('geo.strict')} checked={value.strict} onChange={(strict) => onChange({ ...value, strict })} />
      </div>
    </div>
  );
}

function CodeInput({ label, onAdd }: { label: string; onAdd: (code: string) => void }) {
  const { t } = useTranslation();
  const [text, setText] = useState('');
  const ok = CODE.test(text);
  const submit = () => {
    if (!ok) return;
    onAdd(text);
    setText('');
  };
  return (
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
      <Button size="sm" disabled={!ok} onClick={submit}>{t('geo.addCode')}</Button>
    </div>
  );
}
