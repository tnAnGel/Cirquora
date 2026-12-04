import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const root = `${process.cwd()}/`; // vitest runs from apps/desktop/ui
const conf = JSON.parse(readFileSync(`${root}../src-tauri/tauri.conf.json`, 'utf8')) as { app: { security: { csp: Record<string, string>; devCsp: Record<string, string> } } };
const csp = conf.app.security.csp;

describe('production CSP (docs/csp.md)', () => {
  it('has no unsafe-inline / unsafe-eval anywhere and locks everything down by default', () => {
    expect(csp['default-src']).toBe("'none'");
    for (const [k, v] of Object.entries(csp)) expect(v, k).not.toMatch(/unsafe-(inline|eval)/);
    expect(csp['script-src']).toBe("'self'");
    expect(csp['style-src-attr']).toBeUndefined();
  });

  it('allows exactly the hash of the <style> Radix Select injects (guards Radix upgrades)', () => {
    const src = readFileSync(`${root}node_modules/@radix-ui/react-select/dist/index.mjs`, 'utf8');
    const css = /__html: `([^`]*)`/.exec(src)?.[1];
    expect(css, 'Radix Select no longer injects a <style>: drop the hash from tauri.conf.json').toBeTruthy();
    const hash = `'sha256-${createHash('sha256').update(css ?? '').digest('base64')}'`;
    expect(csp['style-src']).toBe(`'self' ${hash}`);
  });

  it('keeps index.html free of inline scripts', () => {
    const html = readFileSync(`${root}index.html`, 'utf8');
    expect(html).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/);
  });
});
