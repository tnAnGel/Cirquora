# Cirquora UI

React 19 + TypeScript (strict) + Vite 8 + Tailwind CSS v4. Talks to the Rust core only through Tauri `invoke`/`listen`
(`@tauri-apps/api` v2). Tailwind v4 was chosen because design tokens live in plain CSS variables and map to utilities
with `@theme inline`, so there is one token source and no JS config.

## Scripts

`npm run dev` (Vite on :1420) · `npm run build` (tsc + vite) · `npm run lint` · `npm run typecheck` · `npm test`

Note: `package.json` pins four `@babel/*` helper packages via `overrides` because the registry published
7.29.17 manifests without tarballs. Remove the override once the registry is healthy.

## Layout

```
src/
  api/          types.ts (serde mirror), transport.ts (invoke/listen | dev | none), client.ts (typed commands),
                hooks.ts (TanStack Query + event sync), dev/devBackend.ts (DEV only)
  store/        zustand: proxyStore (live status), uiStore, appStore (theme/lang), trafficStore, activityStore, toast, confirm
  theme/        tokens.css (ALL design tokens), useTheme.ts
  i18n/         en.ts (source of truth for keys), ru.ts (must satisfy the same shape), typed `t()`
  lib/          pure logic: filters, validation (mirror of core), format, status, hooks
  components/ui primitives (Button, IconButton, Toggle, Segmented, Select, Field/Input, Badge/StatusDot/LatencyPill,
                Dialog/ConfirmDialog, menu (Dropdown/Context), Inspector, States, Tooltip, Toaster)
  components/shell  Sidebar, TitleBar (data-tauri-drag-region), StatusBar, CommandPalette, GlobalConfirm
  screens/<Name>/  Overview, Proxies, Groups, Locations, Activity, Settings (+ shared components/geo, components/shared)
```

To add a screen: create `src/screens/<Name>/`, add the id to `ScreenId` (uiStore), `NAV` (components/shell/nav.ts),
render it in `App.tsx`, add strings to both i18n files.

## Design tokens

`src/theme/tokens.css` defines `--c-*` colour variables for `:root[data-theme=dark|light]`, radius, fonts, then maps them
to Tailwind names (`bg-surface`, `text-fg-muted`, `border-line`, `text-accent-text`, `bg-ok-soft`...). Components never use
raw hex. One accent (emerald, hue ~162, from the reference images); status colours (ok/warn/danger/info/idle) carry meaning only.
Type: Inter Variable (UI) + JetBrains Mono Variable (IPs, ports, numbers), 13px base, tabular numerals.
Theme mode (system/light/dark) is stored in `localStorage["cirquora.theme"]` and mirrored to `AppSettings.theme` when a backend exists.

## IPC contract

All commands take a single JSON object of named args (snake_case) and return the value or reject with `{code, message}`
(`code` = `CirquoraError::code()`).

| command | args | returns |
|---|---|---|
| `engine_status` | | `EngineState` |
| `engine_start` / `engine_stop` / `engine_refresh_circuits` | | void |
| `overview` | | `{engine, running, problem, total, active_connections, rate_in_bps, rate_out_bps}` (rates are **bytes/s**) |
| `list_proxies` | | `{config: ProxyConfig, status: ProxyStatus}[]` |
| `create_proxy` / `update_proxy` | `{config}` | `{config,status}` |
| `delete_proxies` / `start_proxies` / `stop_proxies` / `restart_proxies` | `{ids}` | void |
| `rotate_ip` / `rotate_ip_all` | `{ids}` / | `RotateResult[]` (`{id, ok, old_ip, new_ip, attempts, unique, pending, error}`): new exit IP for those endpoints only; waits (bounded ~50 s) |
| `suggest_port` | | number |
| `list_groups` / `upsert_group` / `delete_group` | `{group}` / `{id}` | `GroupConfig[]` / `GroupConfig` / void |
| `list_countries` | | `{code,name,available}[]`; must **reject** (e.g. code `engine`) while exits are unknown (engine not ready), never invent a list |
| `list_geo_profiles` / `upsert_geo_profile` / `delete_geo_profile` (**requested Tauri wrappers**, exist in `cirquora-ipc`) | `{profile}` / `{id}` | `GeoProfile[]` (`{id,name,policy}`) / `GeoProfile` / void |
| `get_settings` / `set_settings` | `{settings}` | `AppSettings` |
| `activity_query` | `{level?, component?, search?, limit}` (flattened) | `ActivityEvent[]` newest first |
| `export_diagnostics` / `export_profile` / `import_profile` | `` / `{format: json\|toml}` / `{text, format?}` | string / string / void (`import_profile` must validate + migrate and reject with a message, changing nothing on failure) |
| `set_proxy_secret` (**requested addition**) | `{secret_ref, secret}` | void; stores the listener password in the OS keychain |

Events (payload = JSON): `cirquora://status-batch` (`ProxyStatus[]`, <= 4 Hz, deltas for changed proxies; the UI coalesces to one
store write per animation frame), `cirquora://engine` (`EngineState`), `cirquora://activity` (`ActivityEvent`).

Live data flow: `list_proxies` hydrates `proxyStore`; status batches merge into it. Table rows subscribe to their own
`statuses[id]` slice and are memoised, and the table model only changes when ids/order/config change, so a delta re-renders
just the affected visible rows. Rate samples come from polling `overview` every 2 s into a ring buffer (no synthetic points).

## Screens

- **Groups** - list (running/total, problem badge) + detail: member endpoints with quick start/stop, per-endpoint "Override" badge
  (geo or recovery), move/remove via row menu, "Add endpoints" dialog, and the shared configuration (geo policy allow/exclude/strict,
  recovery) with explicit Save/Revert. Delete asks for confirmation and ungroups members. Group changes go through `upsert_group`,
  membership through `update_proxy` (one call per endpoint; partial failures are reported).
- **Locations** - searchable/sortable/filterable country list from `list_countries` with availability and the number of endpoints
  currently exiting there (from real probes in `proxyStore`), saved **geo profiles** (create/edit/delete) and "Apply" to the selected
  proxies (selection from the Proxies screen) or a group. If the engine rejects `list_countries` the list says availability is unknown;
  if every country is unavailable it says so. A strict policy whose allowed countries all lack exits is flagged before applying.
- **Activity** - virtualised log (`@tanstack/react-virtual`), min-level / component filters, debounced search (server side through
  `activity_query`), live merge of `cirquora://activity`, pause / auto-pause on manual scroll, per-event copy, diagnostics export
  (`export_diagnostics`) shown in a review dialog before saving or copying. Messages go through `lib/activity.ts#redact` (passwords,
  tokens, bearer headers, URL credentials) for display, copy and export.
- **Settings** - sub-nav (vertical tablist, horizontal below 760 px): General, Appearance, Network, Tor Engine, Health Monitoring,
  Privacy & Security, Integrations, Advanced, About. The draft lives in `store/settingsStore.ts` so edits survive switching
  screens; the sidebar shows a dot while unsaved. Save sends the whole `AppSettings` (`set_settings`), Reset to defaults edits the
  draft only, Discard reverts. Theme and language apply immediately (`localStorage` + best-effort `set_settings`) and are not part
  of the dirty state. `telemetry` is always shown off and sent as `false`. Profile export/import (JSON/TOML) is under Advanced.
  Ctrl/Cmd+S saves.

## Window chrome

- `components/shell/WindowControls` renders minimize / maximize / close **only** when `__TAURI_INTERNALS__` exists and
  `getCurrentWindow().isDecorated()` is `false` (frameless window, normally Windows/Linux). Needs the capabilities
  `core:window:allow-minimize|toggle-maximize|close|is-decorated|is-maximized|start-dragging`.
- macOS overlay title bar: `lib/platform.ts` toggles `html.mac-overlay` (Tauri + macOS); the sidebar head then gets the
  `--safe-traffic-w/h` safe area (tokens.css) so native traffic lights do not overlap the logo. With a native title bar on macOS set
  `window.__CIRQUORA_TITLEBAR__ = 'native'` before the app loads to disable it.
- DEV preview in a browser: `?chrome=mac` (overlay safe area) and `?chrome=custom` (custom controls, no-op handlers).
- Links in About use `target="_blank"`; the shell must open them in the system browser.

## Dev backend

`src/api/dev/devBackend.ts` is an in-memory backend with real CRUD/port-conflict semantics, used only when
`import.meta.env.DEV` and no `__TAURI_INTERNALS__`. It is loaded via a guarded dynamic import, so production bundles do not
contain it, and a "DEV BACKEND" badge is shown while it is active. In a production browser (no Tauri) the UI shows
"backend unavailable" error states. It implements every call above, including geo profiles, group/settings validation, profile export (JSON and TOML) and JSON import,
and `list_countries` failing while the engine is not ready. URL knobs: `?proxies=1000` (count, 0 = empty state), `?engine=stopped|failed`,
`?countries=none|error` (no available exits / exits unknown), `?log=N` (seeded events, default 400), `?chrome=mac|custom`.

## Keyboard

`Ctrl/Cmd+S` save settings · `Ctrl/Cmd+K` palette · `+B` sidebar · `+N` new proxy · `+1..6` screens · in Proxies: `/` search, arrows/Home/End move,
Shift extends, Space toggles, Enter edits, Delete removes (confirm), Esc clears/closes inspector, `Ctrl/Cmd+A` all.

Activity log keys: Up/Down/PageUp/PageDown/Home/End select, Enter or Ctrl/Cmd+C copies the selected event, Esc clears the selection.
Settings tabs: Up/Down (Left/Right when horizontal), Home/End.

## Tests

`npm test` covers pure logic (geo policy apply/filter/sort, settings dirty-state and validation, activity filters and redaction, group
summaries) and the screens with a mocked `@/api/client` (Settings, Groups, Locations incl. unknown/no-exit states, Activity, window controls).
