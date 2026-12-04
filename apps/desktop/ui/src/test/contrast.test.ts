import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

/** WCAG 2.2 AA contrast of every text/status token against the surfaces it is used on, in both themes. */
const css = readFileSync(resolve(process.cwd(), 'src/theme/tokens.css'), 'utf8');

function parseBlock(selector: string) {
  const start = css.indexOf('{', css.indexOf(selector));
  const body = css.slice(start, css.indexOf('\n}', start));
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) out[m[1]!] = m[2]!.trim();
  return out;
}
const dark = parseBlock(":root,\n:root[data-theme='dark']");
const light = { ...dark, ...parseBlock(":root[data-theme='light']") };

type RGBA = [number, number, number, number];
function color(v: string): RGBA {
  const hex = v.match(/^#([0-9a-f]{6})/i);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1]!.slice(i, i + 2), 16)).concat(1) as RGBA;
  const m = v.match(/rgb\(([\d.]+) ([\d.]+) ([\d.]+)(?: \/ ([\d.]+))?\)/)!;
  return [+m[1]!, +m[2]!, +m[3]!, m[4] === undefined ? 1 : +m[4]];
}
const over = (f: RGBA, b: RGBA): RGBA => [0, 1, 2].map((i) => f[i]! * f[3] + b[i]! * (1 - f[3])).concat(1) as RGBA;
const lum = (c: RGBA) => {
  const [r, g, b] = c.slice(0, 3).map((x) => ((x /= 255) <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4)) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const ratio = (a: RGBA, b: RGBA) => {
  const [x, y] = [lum(a), lum(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
};

const SURFACES = ['app', 'sidebar', 'surface', 'surface-2', 'selected'];
const TEXT = ['fg', 'fg-muted', 'fg-subtle', 'accent-text', 'ok', 'warn', 'danger', 'info', 'idle'];

describe.each([
  ['dark', dark],
  ['light', light],
])('%s theme contrast', (_n, t) => {
  const c = (n: string) => color(t[n] ?? t['c-' + n]!);
  const tk = (n: string) => color(t['c-' + n]!);
  for (const s of SURFACES) {
    for (const f of TEXT) {
      it(`${f} on ${s} >= 4.5`, () => expect(ratio(over(tk(f), tk(s)), tk(s))).toBeGreaterThanOrEqual(4.5));
    }
  }
  it('fg-muted stays readable on hover (>= 4.5)', () => expect(ratio(tk('fg-muted'), tk('hover'))).toBeGreaterThanOrEqual(4.5));
  for (const s of ['ok', 'warn', 'danger', 'info', 'idle']) {
    it(`${s} text on its soft chip >= 4.5`, () => expect(ratio(tk(s), over(tk(`${s}-soft`), tk('surface')))).toBeGreaterThanOrEqual(4.5));
  }
  for (const s of ['ok', 'warn', 'danger', 'info']) {
    it(`${s} chip text on a hovered/selected row >= 4.5`, () => {
      for (const row of ['hover', 'selected']) expect(ratio(tk(s), over(tk(`${s}-soft`), tk(row)))).toBeGreaterThanOrEqual(4.5);
    });
  }
  it('accent button text >= 4.5', () => {
    expect(ratio(tk('accent-fg'), tk('accent'))).toBeGreaterThanOrEqual(4.5);
    expect(ratio(tk('accent-fg'), tk('accent-hover'))).toBeGreaterThanOrEqual(4.5);
  });
  it('close button hover text >= 4.5', () => expect(ratio(color('#ffffff'), tk('close'))).toBeGreaterThanOrEqual(4.5));
  for (const s of ['app', 'surface', 'surface-2']) {
    it(`focus ring and control border >= 3:1 on ${s}`, () => {
      expect(ratio(c('focus-ring'), tk(s))).toBeGreaterThanOrEqual(3);
      expect(ratio(tk('control'), tk(s))).toBeGreaterThanOrEqual(3);
    });
  }
  it('hover and pressed stay distinguishable from each other and their base', () => {
    expect(ratio(tk('hover'), tk('surface-2'))).toBeGreaterThan(1.08);
    expect(ratio(tk('pressed'), tk('hover'))).toBeGreaterThan(1.08);
  });
  for (const s of ['app', 'surface', 'surface-2']) {
    it(`hover and pressed are perceptible on ${s} (>= 1.15:1)`, () => {
      expect(ratio(tk('hover'), tk(s))).toBeGreaterThanOrEqual(1.15);
      expect(ratio(tk('pressed'), tk(s))).toBeGreaterThanOrEqual(1.15);
    });
  }
});
