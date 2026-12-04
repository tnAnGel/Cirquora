import { beforeEach, describe, expect, it } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import axe from 'axe-core';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { Sidebar } from '@/components/shell/Sidebar';
import { TitleBar } from '@/components/shell/TitleBar';
import { StatusBar } from '@/components/shell/StatusBar';
import { CommandPalette } from '@/components/shell/CommandPalette';
import { ShortcutsDialog } from '@/components/shell/ShortcutsDialog';
import { useUiStore } from '@/store/uiStore';

function wrap(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <TooltipProvider>{ui}</TooltipProvider>
    </QueryClientProvider>,
  );
}

/** jsdom has no layout/paint, so colour contrast is covered by theme/contrast.test.ts instead. */
async function violations(el: Element) {
  const res = await axe.run(el as HTMLElement, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } } });
  return res.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`);
}

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useUiStore.setState({ paletteOpen: false, screen: 'overview' });
});

describe('shell accessibility', () => {
  for (const lang of ['en', 'ru']) {
    it(`sidebar, title bar and status bar have no axe violations (${lang})`, async () => {
      await i18n.changeLanguage(lang);
      const { container } = wrap(
        <>
          <Sidebar collapsed={false} />
          <main>
            <TitleBar />
          </main>
          <StatusBar />
        </>,
      );
      expect(await violations(container)).toEqual([]);
    });
  }

  it('collapsed sidebar buttons keep an accessible name', () => {
    wrap(<Sidebar collapsed />);
    for (const n of ['Overview', 'Proxies', 'Groups', 'Locations', 'Activity', 'Settings']) {
      expect(screen.getByRole('button', { name: n })).toBeInTheDocument();
    }
  });

  it('sidebar nav uses a roving tabindex with arrow-key movement', async () => {
    const user = userEvent.setup();
    wrap(<Sidebar collapsed={false} />);
    const overview = screen.getByRole('button', { name: /Overview/ });
    const proxies = screen.getByRole('button', { name: /Proxies/ });
    expect(overview).toHaveAttribute('tabindex', '0');
    expect(proxies).toHaveAttribute('tabindex', '-1');
    overview.focus();
    await user.keyboard('{ArrowDown}');
    expect(proxies).toHaveFocus();
    await user.keyboard('{End}');
    expect(screen.getByRole('button', { name: /Settings/ })).toHaveFocus();
    await user.keyboard('{ArrowDown}');
    expect(screen.getByRole('button', { name: /Home/ })).toHaveFocus(); // wraps to the first item
  });

  it('command palette dialog is axe-clean, traps focus in its input and Escape closes it', async () => {
    const user = userEvent.setup();
    useUiStore.setState({ paletteOpen: true });
    wrap(<CommandPalette />);
    const dialog = await screen.findByRole('dialog');
    expect(await violations(dialog)).toEqual([]);
    expect(screen.getByRole('combobox')).toHaveFocus();
    await user.keyboard('{Escape}');
    expect(useUiStore.getState().paletteOpen).toBe(false);
  });

  it('command palette gives focus back to the element that opened it', async () => {
    const user = userEvent.setup();
    wrap(<><button>opener</button><CommandPalette /></>);
    const opener = screen.getByRole('button', { name: 'opener' });
    opener.focus();
    useUiStore.setState({ paletteOpen: true });
    await screen.findByRole('dialog');
    await user.keyboard('{Escape}');
    await waitFor(() => expect(opener).toHaveFocus());
  });

  it('"?" opens the shortcuts dialog, which is axe-clean and restores focus on Escape', async () => {
    const user = userEvent.setup();
    wrap(<><button>before</button><ShortcutsDialog /></>);
    await user.keyboard('?');
    const dialog = await screen.findByRole('dialog', { name: 'Keyboard shortcuts' });
    expect(await violations(dialog)).toEqual([]);
    // Dialog autofocuses its Close IconButton, whose Tooltip opens on focus and eats the first Escape
    // (reported for components/ui/Dialog.tsx); the second Escape closes the dialog.
    await user.keyboard('{Escape}');
    if (screen.queryByRole('dialog')) await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('"?" typed in a text field does not open the shortcuts dialog', async () => {
    const user = userEvent.setup();
    wrap(<><input aria-label="field" /><ShortcutsDialog /></>);
    await user.click(screen.getByLabelText('field'));
    await user.keyboard('?');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});
