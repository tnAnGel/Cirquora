/** Locale-aware formatters for the Statistics screen (EN/RU). Pure; every function takes the language explicitly. */

export type Lang = 'en' | 'ru';
export const DASH = '–';

const loc = (lang: string) => (lang === 'ru' ? 'ru-RU' : 'en-GB');
const ok = (n: number | null | undefined): n is number => typeof n === 'number' && Number.isFinite(n);

const nfCache = new Map<string, Intl.NumberFormat>();
function nf(lang: string, o: Intl.NumberFormatOptions): Intl.NumberFormat {
  const k = lang + JSON.stringify(o);
  let f = nfCache.get(k);
  if (!f) nfCache.set(k, (f = new Intl.NumberFormat(loc(lang), o)));
  return f;
}
const dfCache = new Map<string, Intl.DateTimeFormat>();
function df(lang: string, o: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const k = lang + JSON.stringify(o);
  let f = dfCache.get(k);
  if (!f) dfCache.set(k, (f = new Intl.DateTimeFormat(loc(lang), o)));
  return f;
}

export function fmtInt(n: number | null | undefined, lang: string): string {
  return ok(n) ? nf(lang, { maximumFractionDigits: 0 }).format(n) : DASH;
}

export function fmtCompact(n: number | null | undefined, lang: string): string {
  return ok(n) ? nf(lang, { notation: 'compact', maximumFractionDigits: 1 }).format(n) : DASH;
}

/** Fraction (0..1) -> "97.4 %"-style percent. */
export function fmtPercent(frac: number | null | undefined, lang: string, digits = 1): string {
  return ok(frac) ? nf(lang, { style: 'percent', maximumFractionDigits: digits }).format(frac) : DASH;
}

const BYTE_UNITS: Record<string, string[]> = {
  en: ['B', 'KB', 'MB', 'GB', 'TB', 'PB'],
  ru: ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ', 'ПБ'],
};

/** Binary steps, localised unit and decimal separator. */
export function fmtBytes(n: number | null | undefined, lang: string): string {
  if (!ok(n) || n < 0) return DASH;
  const units = (BYTE_UNITS[lang] ?? BYTE_UNITS.en)!;
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  const digits = i === 0 || v >= 100 ? 0 : v >= 10 ? 1 : 2;
  return `${nf(lang, { maximumFractionDigits: digits }).format(v)} ${units[i] ?? ''}`;
}

const DUR: Record<string, [string, string, string, string]> = { en: ['d', 'h', 'm', 's'], ru: ['д', 'ч', 'мин', 'с'] };

/** Two most significant units: "3d 4h", "2h 5m", "45s". Zero -> "0s". */
export function fmtDuration(secs: number | null | undefined, lang: string): string {
  if (!ok(secs) || secs < 0) return DASH;
  const u = (DUR[lang] ?? DUR.en)!;
  const s = Math.floor(secs);
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d > 0) return `${d}${u[0]} ${h}${u[1]}`;
  if (h > 0) return `${h}${u[1]} ${m}${u[2]}`;
  if (m > 0) return `${m}${u[2]} ${s % 60}${u[3]}`;
  return `${s}${u[3]}`;
}

export function fmtDate(unixSecs: number | null | undefined, lang: string): string {
  return ok(unixSecs) ? df(lang, { day: 'numeric', month: 'short', year: 'numeric' }).format(unixSecs * 1000) : DASH;
}
export function fmtDateTime(unixSecs: number | null | undefined, lang: string): string {
  return ok(unixSecs) ? df(lang, { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false }).format(unixSecs * 1000) : DASH;
}
export function fmtShortDate(unixSecs: number | null | undefined, lang: string): string {
  return ok(unixSecs) ? df(lang, { day: 'numeric', month: 'short' }).format(unixSecs * 1000) : DASH;
}

/** ISO date for file names. */
export function isoDay(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

/** Regional-indicator flag emoji for a two-letter code ("DE" -> flag). Empty for anything else. */
export function flagEmoji(code: string | null | undefined): string {
  if (!code || !/^[A-Za-z]{2}$/.test(code)) return '';
  return String.fromCodePoint(...[...code.toUpperCase()].map((c) => 0x1f1e6 + c.charCodeAt(0) - 65));
}

/** "14:00" (24 h, no date): hour-bucket axis label. */
export function fmtHour(unixSecs: number | null | undefined, lang: string): string {
  return ok(unixSecs) ? df(lang, { hour: '2-digit', minute: '2-digit', hour12: false }).format(unixSecs * 1000) : DASH;
}
