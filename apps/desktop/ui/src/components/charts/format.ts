import i18n from 'i18next';

/** Active UI language ('en' | 'ru'); formatters take an optional override so tests are deterministic. */
export function chartLang(lang?: string): string {
  return lang ?? (i18n.language || 'en');
}

const nf = new Map<string, Intl.NumberFormat>();
function numberFormat(lang: string, opts: Intl.NumberFormatOptions): Intl.NumberFormat {
  const key = lang + JSON.stringify(opts);
  let f = nf.get(key);
  if (!f) {
    try {
      f = new Intl.NumberFormat(lang, opts);
    } catch {
      f = new Intl.NumberFormat('en', opts);
    }
    nf.set(key, f);
  }
  return f;
}

const DASH = '–';
const ok = (n: number) => typeof n === 'number' && Number.isFinite(n);

/** 1 234 567 (locale grouping). Non-finite -> en dash. */
export function formatNumber(n: number, lang?: string): string {
  if (!ok(n)) return DASH;
  return numberFormat(chartLang(lang), { maximumFractionDigits: Math.abs(n) >= 100 ? 0 : 2 }).format(n);
}

/** 1.2K / 3.4M (axis ticks). */
export function formatCompact(n: number, lang?: string): string {
  if (!ok(n)) return DASH;
  return numberFormat(chartLang(lang), { notation: 'compact', maximumFractionDigits: 1 }).format(n);
}

/** 0.256 -> "25.6%" (input is a fraction). */
export function formatPercent(frac: number, lang?: string): string {
  if (!ok(frac)) return DASH;
  const p = frac * 100;
  return numberFormat(chartLang(lang), { style: 'percent', maximumFractionDigits: p > 0 && p < 1 ? 1 : p < 10 ? 1 : 0 }).format(frac);
}

const BYTE_UNITS: Record<string, string[]> = {
  en: ['B', 'KB', 'MB', 'GB', 'TB', 'PB'],
  ru: ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ', 'ПБ'],
};

/** Bytes with binary steps and localised unit/decimal separator ("1,5 ГБ"). Negative / non-finite -> en dash. */
export function formatBytesL(n: number, lang?: string): string {
  if (!ok(n) || n < 0) return DASH;
  const l = chartLang(lang);
  const units = BYTE_UNITS[l.slice(0, 2)] ?? BYTE_UNITS.en!;
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  const s = numberFormat(l, { maximumFractionDigits: i === 0 || v >= 100 ? 0 : v >= 10 ? 1 : 2 }).format(v);
  return `${s} ${units[i]}`;
}

const DUR: Record<string, [string, string, string, string]> = {
  en: ['d', 'h', 'm', 's'],
  ru: ['д', 'ч', 'мин', 'с'],
};

/** Seconds -> "3d 4h" / "2h 5m" / "45s" (two most significant units). */
export function formatDurationL(secs: number, lang?: string): string {
  if (!ok(secs) || secs < 0) return DASH;
  const u = DUR[chartLang(lang).slice(0, 2)] ?? DUR.en!;
  const s = Math.floor(secs);
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  if (d > 0) return `${d}${u[0]} ${h}${u[1]}`;
  if (h > 0) return `${h}${u[1]} ${m}${u[2]}`;
  if (m > 0) return `${m}${u[2]} ${r}${u[3]}`;
  return `${r}${u[3]}`;
}

const dtf = new Map<string, Intl.DateTimeFormat>();
function dateFormat(lang: string, opts: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = lang + JSON.stringify(opts);
  let f = dtf.get(key);
  if (!f) {
    try {
      f = new Intl.DateTimeFormat(lang, opts);
    } catch {
      f = new Intl.DateTimeFormat('en', opts);
    }
    dtf.set(key, f);
  }
  return f;
}

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

/** Axis label for a timestamp, precision chosen by the visible span: <= 2 days -> HH:mm, <= 45 days -> "12 Dec", else "Dec 2026". */
export function formatTimeTick(tMs: number, spanMs: number, lang?: string): string {
  if (!ok(tMs)) return DASH;
  const l = chartLang(lang);
  if (spanMs <= 2 * DAY) return dateFormat(l, { hour: '2-digit', minute: '2-digit', hour12: false }).format(tMs);
  if (spanMs <= 45 * DAY) return dateFormat(l, { day: 'numeric', month: 'short' }).format(tMs);
  return dateFormat(l, { month: 'short', year: '2-digit' }).format(tMs);
}

/** Full timestamp for tooltips ("12 Dec 2026, 14:30"). */
export function formatTimeFull(tMs: number, spanMs: number, lang?: string): string {
  if (!ok(tMs)) return DASH;
  const l = chartLang(lang);
  if (spanMs <= 2 * DAY) return dateFormat(l, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit', hour12: false }).format(tMs);
  if (spanMs <= 400 * DAY) return dateFormat(l, { day: 'numeric', month: 'short', year: 'numeric' }).format(tMs);
  return dateFormat(l, { month: 'long', year: 'numeric' }).format(tMs);
}

/** Localised short weekday names, index 0 = Monday (ISO) unless `weekStartsOn` is 0 (Sunday). */
export function weekdayNames(lang?: string, weekStartsOn: 0 | 1 = 1): string[] {
  const f = dateFormat(chartLang(lang), { weekday: 'short', timeZone: 'UTC' });
  // 2024-01-01 is a Monday.
  const base = Date.UTC(2024, 0, 1);
  const names = Array.from({ length: 7 }, (_, i) => f.format(base + i * DAY));
  return weekStartsOn === 1 ? names : [names[6]!, ...names.slice(0, 6)];
}

/** "00".."23" -> locale hour label ("14:00"). */
export function hourLabel(h: number): string {
  return `${String(Math.max(0, Math.min(23, Math.floor(safeInt(h))))).padStart(2, '0')}:00`;
}
function safeInt(n: number) {
  return ok(n) ? n : 0;
}
