import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import type { en } from '@/i18n/en';
import { Dialog, Kbd, modKey } from '@/components/ui';
import { NAV } from './nav';
import { useShortcutsStore } from './shortcutsStore';

type ScKey = keyof typeof en.a11y.shortcuts.sc;
type GroupKey = keyof typeof en.a11y.shortcuts.groups;
interface Row {
  keys: string[];
  label: ScKey;
}
interface Group {
  title: GroupKey;
  rows: Row[];
}

/** Single source of truth for the documented shortcuts (also mirrored in docs/accessibility.md). */
const GROUPS: Group[] = [
  {
    title: 'global',
    rows: [
      { keys: [`${modKey}K`], label: 'palette' },
      { keys: [`${modKey}B`], label: 'sidebar' },
      { keys: [`${modKey}N`], label: 'newProxy' },
      { keys: [`${modKey}1`, '…', `${modKey}${NAV.length}`], label: 'screens' },
      { keys: ['?'], label: 'help' },
      { keys: ['Esc'], label: 'close' },
    ],
  },
  {
    title: 'proxies',
    rows: [
      { keys: ['/'], label: 'search' },
      { keys: ['↑', '↓'], label: 'move' },
      { keys: ['Shift', '↑ ↓'], label: 'extend' },
      { keys: ['Home', 'End'], label: 'ends' },
      { keys: ['PgUp', 'PgDn'], label: 'page' },
      { keys: ['Space'], label: 'toggle' },
      { keys: [`${modKey}A`], label: 'all' },
      { keys: ['Enter'], label: 'edit' },
      { keys: ['Del'], label: 'remove' },
      { keys: ['Esc'], label: 'clear' },
    ],
  },
  {
    title: 'other',
    rows: [
      { keys: [`${modKey}S`], label: 'save' },
      { keys: ['↑ ↓ ← →'], label: 'tabs' },
      { keys: ['Enter'], label: 'copy' },
    ],
  },
];

/** Opens on `?` (outside text fields) and from the command palette / title bar. */
export function ShortcutsDialog() {
  const { t } = useTranslation();
  const open = useShortcutsStore((s) => s.open);
  const setOpen = useShortcutsStore((s) => s.setOpen);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== '?' || e.metaKey || e.ctrlKey || e.altKey) return;
      const el = e.target as HTMLElement | null;
      if (el && (el.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(el.tagName))) return;
      e.preventDefault();
      useShortcutsStore.getState().setOpen(true);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  return (
    <Dialog open={open} onOpenChange={setOpen} title={t('a11y.shortcuts.title')} description={t('a11y.shortcuts.desc')} width="md">
      <div className="space-y-4">
        {GROUPS.map((g) => (
          <section key={g.title} aria-labelledby={`sc-${g.title}`} tabIndex={0} className="rounded-sm">
            <h3 id={`sc-${g.title}`} className="mb-1 text-xs font-medium tracking-wide text-fg-subtle uppercase">
              {t(`a11y.shortcuts.groups.${g.title}`)}
            </h3>
            <ul className="divide-y divide-line">
              {g.rows.map((r) => (
                <li key={r.label} className="flex items-center justify-between gap-3 py-1.5 text-base">
                  <span>{t(`a11y.shortcuts.sc.${r.label}`)}</span>
                  <span className="flex shrink-0 items-center gap-1">
                    {r.keys.map((k, i) => (
                      <Kbd key={i}>{k}</Kbd>
                    ))}
                  </span>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
