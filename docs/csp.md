# Content Security Policy (desktop UI)

Source of truth: `apps/desktop/src-tauri/tauri.conf.json` (`app.security.csp` for release, `devCsp` for `tauri dev`).

## Release policy

```
default-src 'none'; script-src 'self'; style-src 'self' 'sha256-441zG27rExd4/il+NvIqyL8zFx5XmyNQtE381kSkUJk=';
font-src 'self' data:; img-src 'self' data: blob:; connect-src ipc: http://ipc.localhost;
object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'
```

No `'unsafe-inline'`, no `'unsafe-eval'`, no `style-src-attr` exception. The webview cannot reach the network
(`connect-src` is the Tauri IPC only); all network traffic is done by the Rust side.

## What was found and how it was fixed (verified 2026-12-03)

The production build was served by a static server that sends exactly the CSP above as an HTTP header and
every screen, dialog, menu, select, popover, context menu, the command palette and the toasts were exercised in
a browser while collecting `securitypolicyviolation` events and console errors.

| # | Violation | Source | Fix |
|---|-----------|--------|-----|
| 1 | `script-src` blocked an inline script | the pre-paint theme snippet in `index.html` | moved to `public/theme-init.js` (same behaviour, loaded as `'self'`) |
| 2 | `style-src-elem` blocked a `<style>` on every modal open | `react-remove-scroll` (Radix Dialog/Select/Menu/Popover) injects a nonce-less `<style>` for scroll locking | option (a), removed at the source: `react-remove-scroll` is aliased in `vite.config.ts` to `src/lib/removeScrollShim.tsx`, which locks scroll with a `data-scroll-locked` attribute on `<body>` (rule in `index.css`) |
| 3 | `style-src-elem` blocked a `<style>` on every Select open | `@radix-ui/react-select` `SelectViewport` renders a fixed `<style>` (hides the viewport scrollbar) | option (b): a `sha256` hash of that exact content in `style-src` |
| 4 | (not a violation) `style-src-attr 'unsafe-inline'` was present | React/Radix/Floating UI set positions through the CSSOM (`el.style.x = ...`), which CSP does not restrict | removed: nothing needs it |

Option (c) (`style-src-elem 'unsafe-inline'`) was not needed. `'unsafe-inline'` remains only in `devCsp`, because
Vite's dev server injects styles and the React refresh preamble.

### Trade-offs of the scroll-lock shim

The original also swallows wheel/touch events on scrollable elements outside the modal and compensates the
scrollbar width. The shim does neither: the app shell is `overflow: hidden` (no body scrollbar to compensate) and
Radix already disables pointer events outside modal layers. If a future screen has a scrolling body, revisit.

### The hash is tied to the Radix version

`style-src` carries the hash of the CSS string inside `node_modules/@radix-ui/react-select/dist/index.mjs`. When
Radix Select changes it, the Select only loses its "hidden scrollbar" styling (a cosmetic regression, no
breakage). `ui/src/test/csp.test.ts` recomputes the hash from the installed package and fails when
`tauri.conf.json` is out of date: update the hash there (and above). Re-measure with:

```
node -e "const s=require('fs').readFileSync('node_modules/@radix-ui/react-select/dist/index.mjs','utf8');console.log('sha256-'+require('crypto').createHash('sha256').update(/__html: \`([^\`]*)\`/.exec(s)[1]).digest('base64'))"
```

## How to re-verify

1. `cd apps/desktop/ui && NODE_ENV=development npx vite build --mode development --outDir dist-csp`
   (a production-like bundle that still contains the in-memory dev backend so screens have data; delete `dist-csp` afterwards).
2. Serve `dist-csp` with a static server that adds `Content-Security-Policy: <the csp object joined with "; ">` as a header.
3. Open it, add `document.addEventListener('securitypolicyviolation', ...)`, open every overlay; expect zero events and no `Refused to ...` console errors.

Tauri itself appends nonces/hashes for its own injected scripts at build time; those do not appear in the config.
