import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import type { UpdateEvent, UpdateInfo, UpdatePrefs } from '@/api/updater';

let handler: ((e: UpdateEvent) => void) | null = null;
vi.mock('@/api/updater', () => ({
  updater: { checkForUpdate: vi.fn(), installUpdate: vi.fn(), getUpdatePrefs: vi.fn(), setUpdatePrefs: vi.fn() },
  onUpdateEvent: vi.fn(async (h: (e: UpdateEvent) => void) => {
    handler = h;
    return () => { handler = null; };
  }),
}));
import { updater } from '@/api/updater';
import { UpdatesBlock } from '@/screens/Settings/UpdatesBlock';

const u = vi.mocked(updater);
const prefs: UpdatePrefs = { auto_check: true, channel: 'stable' };
const info: UpdateInfo = { version: '1.2.0', current_version: '0.1.0', notes: 'Fixes and speed-ups', date: null };

const mount = async () => {
  render(<TooltipProvider><UpdatesBlock /></TooltipProvider>);
  await waitFor(() => expect(handler).not.toBeNull());
};
const emit = (e: UpdateEvent) => act(() => handler!(e));

beforeEach(async () => {
  await i18n.changeLanguage('en');
  vi.clearAllMocks();
  handler = null;
  u.getUpdatePrefs.mockResolvedValue(prefs);
  u.setUpdatePrefs.mockImplementation(async (p) => p);
  u.checkForUpdate.mockResolvedValue(null);
  u.installUpdate.mockResolvedValue(undefined);
});

describe('Settings -> Updates (api/updater.ts wiring)', () => {
  it('up to date after "Check now"', async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole('button', { name: /Check now/ }));
    expect(await screen.findByText('You are on the latest version.')).toBeInTheDocument();
    expect(u.checkForUpdate).toHaveBeenCalledOnce();
  });

  it('shows the checking state while the command is pending', async () => {
    const user = userEvent.setup();
    u.checkForUpdate.mockReturnValue(new Promise(() => undefined));
    await mount();
    await user.click(screen.getByRole('button', { name: /Check now/ }));
    expect(await screen.findByText('Checking for updates…')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Check now/ })).toBeDisabled();
  });

  it('available: shows version and notes, and installs exactly the confirmed version', async () => {
    const user = userEvent.setup();
    u.checkForUpdate.mockResolvedValue(info);
    await mount();
    await user.click(screen.getByRole('button', { name: /Check now/ }));
    expect(await screen.findByText('Version 1.2.0 is available.')).toBeInTheDocument();
    expect(screen.getByText('Fixes and speed-ups')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Install update' }));
    expect(u.installUpdate).toHaveBeenCalledWith('1.2.0');
    expect(await screen.findByText('Downloading and installing the update…')).toBeInTheDocument();
  });

  it('follows shell events: checking, available, downloading with percent, error', async () => {
    await mount();
    emit({ state: 'checking' });
    expect(await screen.findByText('Checking for updates…')).toBeInTheDocument();
    emit({ state: 'available', info });
    expect(await screen.findByText('Version 1.2.0 is available.')).toBeInTheDocument();
    emit({ state: 'downloading', received: 25, total: 100 });
    expect(await screen.findByText('Downloading the update… 25%')).toBeInTheDocument();
    emit({ state: 'downloading', received: 25, total: null });
    expect(await screen.findByText('Downloading and installing the update…')).toBeInTheDocument();
    emit({ state: 'error', message: 'signature mismatch' });
    expect(await screen.findByRole('alert')).toHaveTextContent('Update check failed: signature mismatch');
    emit({ state: 'none' });
    expect(await screen.findByText('You are on the latest version.')).toBeInTheDocument();
  });

  it('a failed check is shown as an error, not as "up to date"', async () => {
    const user = userEvent.setup();
    u.checkForUpdate.mockRejectedValue({ code: 'network', message: 'offline' });
    await mount();
    await user.click(screen.getByRole('button', { name: /Check now/ }));
    expect(await screen.findByRole('alert')).toHaveTextContent('offline');
    expect(screen.queryByText('You are on the latest version.')).toBeNull();
  });

  it('placeholder-key builds (update_unavailable): controls are disabled/hidden and the reason is shown', async () => {
    u.getUpdatePrefs.mockRejectedValue({ code: 'update_unavailable', message: 'no key' });
    await mount();
    expect(await screen.findByText('Updates are not available in this build.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Check now/ })).toBeDisabled();
    expect(screen.queryByText('Update channel')).toBeNull();
    expect(screen.queryByRole('switch')).toBeNull();
  });

  it('saves the auto-check switch and the channel through set_update_prefs', async () => {
    const user = userEvent.setup();
    await mount();
    const sw = await screen.findByRole('switch', { name: 'Check for updates automatically' });
    await waitFor(() => expect(sw).toBeEnabled());
    await user.click(sw);
    expect(u.setUpdatePrefs).toHaveBeenCalledWith({ auto_check: false, channel: 'stable' });
    await user.click(screen.getByRole('radio', { name: 'Beta' }));
    expect(u.setUpdatePrefs).toHaveBeenLastCalledWith({ auto_check: false, channel: 'beta' });
    expect(await screen.findByText(/Beta builds may be unstable/)).toBeInTheDocument();
  });

  it('is localized (RU)', async () => {
    await i18n.changeLanguage('ru');
    const user = userEvent.setup();
    u.checkForUpdate.mockResolvedValue(info);
    await mount();
    await user.click(screen.getByRole('button', { name: /Проверить/ }));
    expect(await screen.findByText('Доступна версия 1.2.0.')).toBeInTheDocument();
  });
});
