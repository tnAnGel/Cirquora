import { Command } from 'cmdk';
import * as D from '@radix-ui/react-dialog';
import { FileText, Keyboard, Layers, Languages, Palette, Play, Plus, RefreshCw, Shuffle, Square, PanelLeft, Power } from 'lucide-react';
import { useEffect, useRef } from 'react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { useUiStore } from '@/store/uiStore';
import { useEngineActions } from '@/api/hooks';
import { useProxyActions } from '@/lib/useProxyActions';
import { changeLang, changeTheme, LANGS, THEMES } from '@/lib/appearance';
import { toast } from '@/store/toastStore';
import { useEngineView } from '@/lib/useLiveStatus';
import { modKey } from '@/components/ui';
import { NAV } from './nav';
import { useShortcutsStore } from './shortcutsStore';

const itemCls =
  'flex h-8 cursor-default items-center gap-2.5 rounded-md px-2.5 text-base text-fg-muted outline-none select-none data-[selected=true]:bg-hover data-[selected=true]:shadow-[inset_2px_0_0_var(--c-accent)] data-[selected=true]:text-fg [&_svg]:shrink-0 [&_svg]:text-fg-subtle';

function Item({ id, icon, label, shortcut, onSelect }: { id: string; icon: ReactNode; label: string; shortcut?: string; onSelect: () => void }) {
  const setOpen = useUiStore((s) => s.setPaletteOpen);
  return (
    <Command.Item
      value={`${id} ${label}`}
      onSelect={() => {
        setOpen(false);
        onSelect();
      }}
      className={itemCls}
    >
      {icon}
      <span className="flex-1">{label}</span>
      {shortcut && <span className="mono text-xs text-fg-muted">{shortcut}</span>}
    </Command.Item>
  );
}

export function CommandPalette() {
  const { t } = useTranslation();
  const open = useUiStore((s) => s.paletteOpen);
  const setOpen = useUiStore((s) => s.setPaletteOpen);
  const setScreen = useUiStore((s) => s.setScreen);
  const setNewProxy = useUiStore((s) => s.setNewProxyOpen);
  const setNewBatch = useUiStore((s) => s.setNewBatchOpen);
  const setPoolExport = useUiStore((s) => s.setPoolExport);
  const toggleSidebar = useUiStore((s) => s.toggleSidebar);
  const actions = useProxyActions();
  const engineActions = useEngineActions();
  const engine = useEngineView();

  // Opened from a global shortcut (no Radix trigger): remember the opener and give focus back on close.
  const opener = useRef<HTMLElement | null>(null);
  useEffect(
    () =>
      // Synchronous store subscription: runs before React re-renders and Radix moves focus into the dialog.
      useUiStore.subscribe((state, prev) => {
        if (state.paletteOpen === prev.paletteOpen) return;
        if (state.paletteOpen) {
          const a = document.activeElement;
          opener.current = a instanceof HTMLElement && a !== document.body ? a : null;
          return;
        }
        const el = opener.current;
        opener.current = null;
        if (!el) return;
        setTimeout(() => {
          if (el.isConnected && (!document.activeElement || document.activeElement === document.body)) el.focus();
        }, 50);
      }),
    [],
  );

  const engineErr = (key: 'engine.startFailed' | 'engine.stopFailed') => (e: { message: string }) => toast.error(t(key), e.message);

  const groupCls = '[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:py-1.5 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:font-medium [&_[cmdk-group-heading]]:text-fg-subtle';

  return (
    <Command.Dialog
      open={open}
      onOpenChange={setOpen}
      label={t('palette.open')}
      overlayClassName="cq-fade fixed inset-0 z-40 bg-overlay"
      contentClassName="cq-pop fixed top-[16%] left-1/2 z-50 w-[calc(100vw-32px)] max-w-[560px] -translate-x-1/2 overflow-hidden rounded-lg bg-surface shadow-pop"
    >
      <D.Title className="sr-only">{t('palette.open')}</D.Title>
      <D.Description className="sr-only">{t('palette.placeholder')}</D.Description>
      <Command loop>
        <Command.Input
          autoFocus
          aria-label={t('palette.open')}
          placeholder={t('palette.placeholder')}
          className="h-11 w-full border-b border-line bg-transparent px-3.5 text-lg text-fg placeholder:text-fg-subtle focus-visible:outline-offset-[-2px]"
        />
        <Command.List className="max-h-[340px] overflow-y-auto p-1.5">
          <Command.Empty className="px-3 py-6 text-center text-base text-fg-subtle">{t('palette.empty')}</Command.Empty>
          <Command.Group heading={t('palette.navigate')} className={groupCls}>
            {NAV.map(({ id, icon: Icon, key }) => (
              <Item key={id} id={`go ${id}`} icon={<Icon size={15} />} label={t('palette.goTo', { name: t(`nav.${id}`) })} shortcut={`${modKey}${key}`} onSelect={() => setScreen(id)} />
            ))}
          </Command.Group>
          <Command.Group heading={t('palette.actions')} className={groupCls}>
            <Item id="new proxy" icon={<Plus size={15} />} label={t('palette.newProxy')} shortcut={`${modKey}N`} onSelect={() => { setScreen('proxies'); setNewProxy(true); }} />
            <Item id="new group of proxies" icon={<Layers size={15} />} label={t('palette.newGroup')} onSelect={() => { setScreen('proxies'); setNewBatch(true); }} />
            <Item id="start all" icon={<Play size={15} />} label={t('palette.startAll')} onSelect={() => void actions.startAll()} />
            <Item id="stop all" icon={<Square size={15} />} label={t('palette.stopAll')} onSelect={actions.stopAll} />
            {engine.state === 'stopped' || engine.state === 'failed' ? (
              <Item id="start engine" icon={<Power size={15} />} label={t('palette.startEngine')} onSelect={() => engineActions.start.mutate(undefined, { onError: engineErr('engine.startFailed') })} />
            ) : (
              <Item id="stop engine" icon={<Power size={15} />} label={t('palette.stopEngine')} onSelect={() => engineActions.stop.mutate(undefined, { onError: engineErr('engine.stopFailed') })} />
            )}
            <Item id="refresh circuits" icon={<RefreshCw size={15} />} label={t('palette.refreshCircuits')} onSelect={() => engineActions.refresh.mutate(undefined, { onSuccess: () => toast.success(t('engine.refreshed')), onError: (e) => toast.error(t('engine.stopFailed'), e.message) })} />
            <Item id="new ip selected" icon={<Shuffle size={15} />} label={t('palette.newIpSelected')} onSelect={() => void actions.rotate(Object.keys(useUiStore.getState().selected))} />
            <Item id="new ip all" icon={<Shuffle size={15} />} label={t('palette.newIpAll')} onSelect={() => void actions.rotate('all')} />
            <Item id="export pool" icon={<FileText size={15} />} label={t('palette.exportPool')} onSelect={() => { setScreen('proxies'); setPoolExport('all'); }} />
            <Item id="keyboard shortcuts help" icon={<Keyboard size={15} />} label={t('a11y.shortcuts.open')} shortcut="?" onSelect={() => useShortcutsStore.getState().setOpen(true)} />
            <Item id="toggle sidebar" icon={<PanelLeft size={15} />} label={t('palette.toggleSidebar')} shortcut={`${modKey}B`} onSelect={toggleSidebar} />
          </Command.Group>
          <Command.Group heading={t('palette.appearance')} className={groupCls}>
            {THEMES.map((th) => (
              <Item key={th} id={`theme ${th}`} icon={<Palette size={15} />} label={t('palette.theme', { name: t(`theme.${th}`) })} onSelect={() => changeTheme(th)} />
            ))}
            {LANGS.map((l) => (
              <Item key={l} id={`language ${l}`} icon={<Languages size={15} />} label={t('palette.language', { name: l === 'en' ? 'English' : 'Русский' })} onSelect={() => changeLang(l)} />
            ))}
          </Command.Group>
        </Command.List>
      </Command>
    </Command.Dialog>
  );
}
