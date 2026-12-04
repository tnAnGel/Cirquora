import { useRef } from 'react';
import type { KeyboardEvent } from 'react';
import { PanelLeftClose, PanelLeftOpen } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useUiStore } from '@/store/uiStore';
import { useEngineView, useLiveCounts } from '@/lib/useLiveStatus';
import { useSettingsDirty } from '@/lib/useSettingsDraft';
import { StatusDot, IconButton, Tooltip, cn, modKey } from '@/components/ui';
import { NAV } from './nav';

function Logo() {
  return (
    <svg width="22" height="22" viewBox="0 0 24 24" aria-hidden className="shrink-0">
      <path d="M17.2 7.6A6 6 0 1 0 17.2 16.4" fill="none" stroke="var(--c-accent)" strokeWidth="2.8" strokeLinecap="round" />
    </svg>
  );
}

export function Sidebar({ collapsed }: { collapsed: boolean }) {
  const { t } = useTranslation();
  const screen = useUiStore((s) => s.screen);
  const setScreen = useUiStore((s) => s.setScreen);
  const toggle = useUiStore((s) => s.toggleSidebar);
  const engine = useEngineView();
  const { problem } = useLiveCounts();
  const settingsDirty = useSettingsDirty();
  const listRef = useRef<HTMLUListElement>(null);

  /** Roving tabindex: one tab stop for the list (the current screen); arrows/Home/End move within it. */
  const onNavKey = (e: KeyboardEvent<HTMLUListElement>) => {
    const keys = ['ArrowDown', 'ArrowUp', 'Home', 'End'];
    if (!keys.includes(e.key) || e.metaKey || e.ctrlKey || e.altKey) return;
    const btns = Array.from(listRef.current?.querySelectorAll<HTMLButtonElement>('button[data-nav]') ?? []);
    const cur = btns.indexOf(document.activeElement as HTMLButtonElement);
    if (cur < 0) return;
    e.preventDefault();
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? btns.length - 1 : (cur + (e.key === 'ArrowDown' ? 1 : -1) + btns.length) % btns.length;
    btns[next]?.focus();
  };

  return (
    <nav
      aria-label={t('nav.main')}
      data-collapsed={collapsed}
      className={cn(
        'cq-sidebar flex shrink-0 flex-col border-r border-line bg-sidebar transition-[width] duration-150',
        collapsed ? 'w-[52px]' : 'w-[200px]',
      )}
    >
      <div data-tauri-drag-region className={cn('cq-sidebar-head flex h-10 shrink-0 items-center gap-2 px-3.5', collapsed && 'justify-center px-0')}>
        <Logo />
        {!collapsed && (
          <div data-tauri-drag-region className="min-w-0 leading-tight">
            <div className="text-[14px] font-semibold tracking-tight">{t('app.name')}</div>
          </div>
        )}
      </div>

      <ul ref={listRef} onKeyDown={onNavKey} className="mt-1 flex flex-1 flex-col gap-0.5 px-2">
        {NAV.map(({ id, icon: Icon, key }) => {
          const active = screen === id;
          const name = t(`nav.${id}`);
          const btn = (
            <button
              type="button"
              data-nav
              tabIndex={active ? 0 : -1}
              aria-label={collapsed ? name : undefined}
              aria-keyshortcuts={`Control+${key} Meta+${key}`}
              aria-current={active ? 'page' : undefined}
              onClick={() => setScreen(id)}
              className={cn(
                'relative flex h-8 w-full items-center gap-2.5 rounded-md text-base transition-colors',
                collapsed ? 'justify-center' : 'px-2.5',
                active ? 'bg-selected text-fg' : 'text-fg-muted hover:bg-hover hover:text-fg',
              )}
            >
              {active && <span aria-hidden className="absolute top-1.5 bottom-1.5 left-0 w-[2px] rounded-full bg-accent" />}
              <Icon size={16} className={active ? 'text-accent-text' : ''} aria-hidden />
              {!collapsed && <span className="flex-1 text-left">{name}</span>}
              {id === 'settings' && settingsDirty && (
                <span role="img" aria-label={t('settings.unsaved')} title={t('settings.unsaved')} className={cn('h-1.5 w-1.5 rounded-full bg-warn', collapsed && 'absolute top-1.5 right-2')} />
              )}
              {id === 'proxies' && problem > 0 && (
                <span
                  role="img"
                  aria-label={t('a11y.problemsBadge', { count: problem })}
                  title={t('a11y.problemsBadge', { count: problem })}
                  className={cn('mono rounded-full bg-danger-soft px-1.5 text-xs text-danger', collapsed && 'absolute top-0.5 right-0.5 px-1 text-[10px] leading-3')}
                >
                  {problem}
                </span>
              )}
            </button>
          );
          return (
            <li key={id}>
              {collapsed ? (
                <Tooltip label={name} shortcut={`${modKey}${key}`} side="right">
                  {btn}
                </Tooltip>
              ) : (
                btn
              )}
            </li>
          );
        })}
      </ul>

      <div className={cn('flex items-center gap-2 border-t border-line px-3 py-2.5', collapsed && 'flex-col px-0')}>
        <Tooltip label={`${t('engine.label')}: ${engine.label}`} side="right">
          <div className={cn('flex min-w-0 flex-1 items-center gap-2 text-sm text-fg-muted', collapsed && 'flex-none')}>
            <StatusDot tone={engine.tone} pulse={engine.state === 'bootstrapping'} />
            {!collapsed && <span className="truncate">{engine.label}</span>}
            {collapsed && <span className="sr-only">{`${t('engine.label')}: ${engine.label}`}</span>}
          </div>
        </Tooltip>
        <IconButton
          label={collapsed ? t('nav.expand') : t('nav.collapse')}
          shortcut={`${modKey}B`}
          icon={collapsed ? <PanelLeftOpen size={15} /> : <PanelLeftClose size={15} />}
          size="sm"
          onClick={toggle}
        />
      </div>
    </nav>
  );
}
