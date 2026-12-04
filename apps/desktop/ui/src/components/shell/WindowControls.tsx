import { useEffect, useState } from 'react';
import type { CSSProperties } from 'react';
import { Copy, Minus, Square, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { Window as Win } from '@tauri-apps/api/window';
import { isTauri } from '@/api/transport';
import { shellChrome } from '@/lib/platform';
import { cn } from '@/components/ui';


/**
 * Frameless windows lose the native resize borders (Windows, and Linux/Wayland in particular), so
 * invisible edge and corner grips call `startResizeDragging`. They need the
 * `core:window:allow-start-resize-dragging` permission and are hidden while maximized.
 */
type ResizeDirection = Parameters<Win['startResizeDragging']>[0];
const GRIP = 5;
const GRIPS: Array<{ dir: ResizeDirection; cursor: string; style: CSSProperties }> = [
  { dir: 'North', cursor: 'ns-resize', style: { top: 0, left: GRIP * 2, right: GRIP * 2, height: GRIP } },
  { dir: 'South', cursor: 'ns-resize', style: { bottom: 0, left: GRIP * 2, right: GRIP * 2, height: GRIP } },
  { dir: 'West', cursor: 'ew-resize', style: { left: 0, top: GRIP * 2, bottom: GRIP * 2, width: GRIP } },
  { dir: 'East', cursor: 'ew-resize', style: { right: 0, top: GRIP * 2, bottom: GRIP * 2, width: GRIP } },
  { dir: 'NorthWest', cursor: 'nwse-resize', style: { top: 0, left: 0, width: GRIP * 2, height: GRIP * 2 } },
  { dir: 'NorthEast', cursor: 'nesw-resize', style: { top: 0, right: 0, width: GRIP * 2, height: GRIP * 2 } },
  { dir: 'SouthWest', cursor: 'nesw-resize', style: { bottom: 0, left: 0, width: GRIP * 2, height: GRIP * 2 } },
  { dir: 'SouthEast', cursor: 'nwse-resize', style: { bottom: 0, right: 0, width: GRIP * 2, height: GRIP * 2 } },
];

function ResizeGrips({ win }: { win: Win }) {
  return (
    <div aria-hidden data-testid="resize-grips">
      {GRIPS.map((g) => (
        <div
          key={g.dir}
          data-grip={g.dir}
          className="fixed z-[60]"
          style={{ ...g.style, cursor: g.cursor }}
          onMouseDown={(e) => {
            if (e.button !== 0) return;
            e.preventDefault();
            void win.startResizeDragging(g.dir).catch(() => undefined);
          }}
        />
      ))}
    </div>
  );
}

/**
 * Custom minimize / maximize / close. Rendered only when the Tauri runtime exists AND the native frame is off
 * (`isDecorated() === false`), so macOS overlay title bars and native-decorated windows never get duplicates.
 * In DEV, `?chrome=custom` previews the buttons in a plain browser (no-op handlers).
 */
export function WindowControls() {
  const { t } = useTranslation();
  const [show, setShow] = useState(false);
  const [maximized, setMaximized] = useState(false);
  const [win, setWin] = useState<Win | null>(null);

  useEffect(() => {
    if (!isTauri()) {
      setShow(shellChrome().tauri); // DEV preview only
      return;
    }
    let off: (() => void) | undefined;
    let dead = false;
    void (async () => {
      try {
        const { getCurrentWindow } = await import('@tauri-apps/api/window');
        const w = getCurrentWindow();
        if (await w.isDecorated()) return;
        if (dead) return;
        setWin(w);
        setShow(true);
        setMaximized(await w.isMaximized());
        off = await w.onResized(() => void w.isMaximized().then((m) => !dead && setMaximized(m)));
      } catch {
        /* missing capability: leave native chrome alone */
      }
    })();
    return () => {
      dead = true;
      off?.();
    };
  }, []);

  if (!show) return null;
  const base = 'inline-flex h-10 w-11 items-center justify-center text-fg-muted transition-colors hover:bg-hover hover:text-fg';
  return (
    <>
    {win && !maximized && <ResizeGrips win={win} />}
    <div role="group" aria-label={t('window.controls')} className="-mr-3 ml-1 flex shrink-0">
      <button type="button" aria-label={t('window.minimize')} className={base} onClick={() => void win?.minimize()}>
        <Minus size={15} aria-hidden />
      </button>
      <button type="button" aria-label={maximized ? t('window.restore') : t('window.maximize')} className={base} onClick={() => void win?.toggleMaximize()}>
        {maximized ? <Copy size={12} aria-hidden /> : <Square size={12} aria-hidden />}
      </button>
      <button type="button" aria-label={t('window.close')} className={cn(base, 'hover:bg-close hover:text-white')} onClick={() => void win?.close()}>
        <X size={16} aria-hidden />
      </button>
    </div>
    </>
  );
}
