import { Keyboard, Languages, Monitor, Moon, Search, Sun } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useUiStore } from '@/store/uiStore';
import { useAppStore } from '@/store/appStore';
import { backendKind } from '@/api/transport';
import { Badge, IconButton, Tooltip, modKey } from '@/components/ui';
import { changeLang, cycleTheme } from '@/lib/appearance';
import { WindowControls } from './WindowControls';
import { useShortcutsStore } from './shortcutsStore';

/** Draggable header strip. Custom window controls appear only inside a frameless Tauri window; a plain header in a browser. */
export function TitleBar() {
  const { t } = useTranslation();
  const screen = useUiStore((s) => s.screen);
  const setPalette = useUiStore((s) => s.setPaletteOpen);
  const theme = useAppStore((s) => s.theme);
  const lang = useAppStore((s) => s.lang);
  const kind = backendKind();
  const openShortcuts = useShortcutsStore((s) => s.setOpen);
  const ThemeIcon = theme === 'light' ? Sun : theme === 'dark' ? Moon : Monitor;

  return (
    <header data-tauri-drag-region className="flex h-10 shrink-0 items-center gap-2 border-b border-line px-3">
      <h1 data-tauri-drag-region className="text-lg font-semibold tracking-tight">
        {t(`nav.${screen}`)}
      </h1>
      {kind === 'dev' && (
        <Tooltip label={t('app.devBackendHint')}>
          <span>
            <Badge tone="warn" className="uppercase">{t('app.devBackend')}</Badge>
          </span>
        </Tooltip>
      )}
      <div data-tauri-drag-region className="flex-1" />
      <button
        type="button"
        onClick={() => setPalette(true)}
        aria-label={`${t('palette.open')} ${modKey}K`}
        aria-keyshortcuts="Control+K Meta+K"
        className="flex h-7 items-center gap-2 rounded-md border border-line-strong bg-surface px-2 text-sm text-fg-subtle hover:bg-hover hover:text-fg-muted"
      >
        <Search size={13} aria-hidden />
        <span className="hidden sm:inline">{t('palette.open')}</span>
        <kbd className="mono rounded-sm border border-line-strong px-1 text-xs">{modKey}K</kbd>
      </button>
      <IconButton label={t('a11y.shortcuts.open')} shortcut="?" icon={<Keyboard size={15} />} onClick={() => openShortcuts(true)} />
      <IconButton label={`${t('common.theme')}: ${t(`theme.${theme}`)}`} icon={<ThemeIcon size={15} />} onClick={cycleTheme} />
      <Tooltip label={t('common.language')}>
        <button
          type="button"
          aria-label={t('a11y.languageNow', { lang: lang.toUpperCase() })}
          onClick={() => changeLang(lang === 'en' ? 'ru' : 'en')}
          className="mono inline-flex h-7 items-center gap-1 rounded-md px-1.5 text-xs font-medium text-fg-muted uppercase hover:bg-hover hover:text-fg"
        >
          <Languages size={14} aria-hidden />
          {lang}
        </button>
      </Tooltip>
      <WindowControls />
    </header>
  );
}
