import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import i18n from '@/i18n';
import { applyChromeClasses, detectPlatform } from '@/lib/platform';
import { WindowControls } from '@/components/shell/WindowControls';

const win = {
  isDecorated: vi.fn(),
  isMaximized: vi.fn().mockResolvedValue(false),
  onResized: vi.fn().mockResolvedValue(() => {}),
  minimize: vi.fn(),
  toggleMaximize: vi.fn(),
  close: vi.fn(),
  startResizeDragging: vi.fn().mockResolvedValue(undefined),
};
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => win }));

const g = globalThis as unknown as { __TAURI_INTERNALS__?: unknown };

beforeEach(async () => {
  await i18n.changeLanguage('en');
  vi.clearAllMocks();
  win.isMaximized.mockResolvedValue(false);
  win.onResized.mockResolvedValue(() => {});
});
afterEach(() => {
  delete g.__TAURI_INTERNALS__;
  document.documentElement.className = '';
  delete (window as { __CIRQUORA_TITLEBAR__?: string }).__CIRQUORA_TITLEBAR__;
  vi.restoreAllMocks();
});

describe('custom window controls', () => {
  it('render nothing in a plain browser', () => {
    render(<WindowControls />);
    expect(screen.queryByRole('group', { name: 'Window controls' })).not.toBeInTheDocument();
  });

  it('render nothing when the native frame is on (decorations enabled)', async () => {
    g.__TAURI_INTERNALS__ = {};
    win.isDecorated.mockResolvedValue(true);
    render(<WindowControls />);
    await waitFor(() => expect(win.isDecorated).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: 'Close' })).not.toBeInTheDocument();
  });

  it('appear in a frameless Tauri window and drive the window', async () => {
    const user = userEvent.setup();
    g.__TAURI_INTERNALS__ = {};
    win.isDecorated.mockResolvedValue(false);
    render(<WindowControls />);
    await user.click(await screen.findByRole('button', { name: 'Minimize' }));
    await user.click(screen.getByRole('button', { name: 'Maximize' }));
    await user.click(screen.getByRole('button', { name: 'Close' }));
    expect(win.minimize).toHaveBeenCalled();
    expect(win.toggleMaximize).toHaveBeenCalled();
    expect(win.close).toHaveBeenCalled();
  });

  it('add edge and corner resize grips to a frameless window (hidden while maximised)', async () => {
    const user = userEvent.setup();
    g.__TAURI_INTERNALS__ = {};
    win.isDecorated.mockResolvedValue(false);
    const { container, unmount } = render(<WindowControls />);
    await screen.findByRole('button', { name: 'Close' });
    expect(container.querySelectorAll('[data-grip]')).toHaveLength(8);
    await user.pointer({ keys: '[MouseLeft>]', target: container.querySelector('[data-grip="SouthEast"]')! });
    expect(win.startResizeDragging).toHaveBeenCalledWith('SouthEast');
    unmount();
    win.isMaximized.mockResolvedValue(true);
    const again = render(<WindowControls />);
    await screen.findByRole('button', { name: 'Restore' });
    expect(again.container.querySelectorAll('[data-grip]')).toHaveLength(0);
  });

  it('offer Restore while maximised', async () => {
    g.__TAURI_INTERNALS__ = {};
    win.isDecorated.mockResolvedValue(false);
    win.isMaximized.mockResolvedValue(true);
    render(<WindowControls />);
    expect(await screen.findByRole('button', { name: 'Restore' })).toBeInTheDocument();
  });
});

describe('platform chrome', () => {
  it('detects macOS from the platform string', () => {
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel');
    expect(detectPlatform()).toBe('mac');
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('Win32');
    expect(detectPlatform()).toBe('windows');
  });

  it('adds the overlay safe-area class only for Tauri on macOS', () => {
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel');
    applyChromeClasses();
    expect(document.documentElement.classList.contains('mac-overlay')).toBe(false); // browser
    g.__TAURI_INTERNALS__ = {};
    applyChromeClasses();
    expect(document.documentElement.classList.contains('mac-overlay')).toBe(true);
    window.__CIRQUORA_TITLEBAR__ = 'native';
    applyChromeClasses();
    expect(document.documentElement.classList.contains('mac-overlay')).toBe(false);
  });

  it('does not add it on Windows', () => {
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('Win32');
    g.__TAURI_INTERNALS__ = {};
    applyChromeClasses();
    expect(document.documentElement.classList.contains('mac-overlay')).toBe(false);
    expect(document.documentElement.dataset.platform).toBe('windows');
  });
});
