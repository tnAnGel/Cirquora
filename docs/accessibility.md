# Accessibility (WCAG 2.2 AA)

Scope: `apps/desktop/ui`. Shell, theme tokens and global shortcuts are owned by the shell; screens and `components/ui` are listed under "Reported issues".

## Automated checks

- `src/test/contrast.test.ts` computes the contrast of every text/status token against every surface it is used on, in dark and light (text >= 4.5, focus ring and control borders >= 3, hover/pressed distinguishable). Runs in `npm test`.
- `src/test/a11y.test.tsx` runs axe-core on the sidebar, title bar, status bar, command palette and shortcuts dialog (EN and RU) and tests roving tabindex, `?` shortcut, palette focus restore and Escape handling.
- Manual browser sweep: axe-core (wcag2a/aa, 2.1, 2.2, best-practice) injected from `node_modules` on every screen x dark/light x EN/RU, plus palette, shortcuts and New proxy dialogs open.

## Checklist and results

| Area | Result |
| --- | --- |
| Colour contrast, all tokens, both themes | Pass (tokens fixed, see below) |
| Focus ring on every focusable (`:focus-visible`, 2px, >= 3:1) | Pass globally; palette input gets an inset ring; forced-colors uses `Highlight` |
| Focus trap and restore: dialogs, menus (Radix), palette | Pass. Palette restores focus to its opener explicitly |
| Keyboard: tab order, skip link, sidebar roving tabindex (Up/Down/Home/End), grid arrows | Pass for shell; grid listed below |
| Shortcuts dialog (`?`, palette entry, title bar button) | Added |
| Live regions: engine state, problems count, geo notice | `role=status` on those spans only (the whole footer used to announce every rate tick) |
| Toasts | Reported (see below) |
| Reduced motion | Animations/transitions ~0, iteration 1, no press-scale, no smooth scroll |
| 200% zoom / min window | Checked at 640x480 (200% of 1280x960): no page overflow, dialogs fit and scroll |
| Icon-only buttons have names | Collapsed sidebar buttons now have `aria-label`; language button name includes its visible text |
| Colour-only meaning | Engine/problem/geo status always paired with text; sidebar problem badge has a text name |

## Token changes (identity kept: graphite + one teal accent)

Dark: `fg-subtle` #6a7f90 -> #8497a7, `idle` #5b6d7c -> #8a9bab, `danger` #f4676a -> #f98a8c, `info` #6bb0ff -> #76b7ff.
Light: `fg-subtle` -> #566877, `accent-text` -> #066549, `ok` -> #066548, `warn` -> #7f5300, `danger` -> #b02029, `info` -> #1458ab, `idle` -> #5c6d7c.
New tokens: `control` (input/checkbox borders, >= 3:1; `border-control`) and `close` (window close hover, white text 5.4:1). `hover`/`pressed` were not changed and stay visible (1.26 / 1.25 in dark, 1.10 / 1.11 in light against their base).

## Shortcuts

Mod+K palette, Mod+B sidebar, Mod+N new proxy, Mod+1..6 screens, `?` this list, Esc closes. Proxy table: `/` search, arrows move, Shift+arrows extend, Home/End, PgUp/PgDn, Space toggle, Mod+A all, Enter edit, Del remove, Esc clear. Settings: Mod+S save, arrows switch section. Activity: Enter / Mod+C copy.

## Reported issues

1. `components/ui/Dialog.tsx:~32`: Dialog autofocuses the Close IconButton, whose Tooltip opens on focus and swallows the first Escape (second Escape closes). Fix: `onOpenAutoFocus` focus the content or first field, or disable the tooltip on that button.
2. `components/ui/Dialog.tsx` body `overflow-y-auto`: axe `scrollable-region-focusable` when content has no focusable element (e.g. read-only dialogs). Fix: `tabIndex={0}` on the scroll region when it overflows.
3. `components/ui/Toaster.tsx:10`: `aria-live` container plus `role=alert/status` per toast double-announces; "Dismiss" is hard-coded English (use `t('common.close')`); icon not `aria-hidden`; no pause on hover/focus; dismiss button lacks a focus ring size/hit area (13px icon).
4. `components/ui/menu.tsx:11`, `Select.tsx:82`: highlight is only `bg-hover` (1.1-1.3:1). Add a non-colour cue, e.g. `data-[highlighted]:shadow-[inset_2px_0_0_var(--c-accent)]` as in the palette.
5. Input/Checkbox/Select borders use `border-line-strong` (~1.5:1). Switch to the new `border-control` token (>= 3:1) for WCAG 1.4.11. `.cq-check` in `index.css` already should follow; update it together with the inputs.
6. `screens/Activity/ActivityScreen.tsx` (~169): axe `nested-interactive` x36, rows with `role=option/listitem` contain negative-tabindex focusable children. Use `aria-activedescendant` on the list and no focusable descendants, or make the row a plain `role=row` list with real buttons.
7. `screens/Proxies` copy-address button: `aria-label` ("Copy address") does not contain its visible text (label-content-name-mismatch). Include the visible text in the label.
8. `screens/Locations` (rows, "hover:underline text-accent-text" action in the 84px column): name does not contain the visible text; same fix.
9. Light theme latency pill on selected rows was 4.26:1; fixed via the `ok` token (no action needed, re-verify after token changes).
10. Proxies grid exposes `role=grid` with `tabIndex=0`; verify `aria-activedescendant`/`aria-selected` follow `activeId` (screen reader announcement of the active row was not verified here).

## Not verified

No screen reader (VoiceOver/NVDA) run; native Tauri window controls and the macOS overlay title bar were not exercised. Browser-pane focus behaviour was checked with synthetic events because the pane is hidden (`document.hasFocus()` false); the unit tests cover focus restore.
