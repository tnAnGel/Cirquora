import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import type { HelperStatus } from '@/api/system';

let status: Partial<HelperStatus> | undefined;
vi.mock('@/screens/Home/sys', () => ({ useHelperStatus: () => ({ data: status }) }));
import { HelperDialog, type HelperDialogProps } from '@/screens/Home/HelperDialog';

const base: HelperDialogProps = { open: true, onOpenChange: () => {}, onInstall: () => {}, busy: false, variant: 'service' };
const show = (p: Partial<HelperDialogProps> = {}) =>
  render(
    <TooltipProvider>
      <HelperDialog {...base} {...p} />
    </TooltipProvider>,
  );
const installBtn = () => screen.getByRole('button', { name: i18n.t('home.helper.service.install') });

beforeEach(async () => {
  await i18n.changeLanguage('en');
  status = undefined;
});

describe('HelperDialog states', () => {
  it('available: enabled button, no warnings, no experimental note', async () => {
    const onInstall = vi.fn();
    show({ onInstall });
    expect(installBtn()).toBeEnabled();
    expect(screen.queryByText(i18n.t('home.helper.errors.notAvailableTitle'))).toBeNull();
    expect(document.body.textContent?.toLowerCase()).not.toContain('experimental');
    await userEvent.click(installBtn());
    expect(onInstall).toHaveBeenCalled();
  });

  it('installer missing: button off, says what is missing and shows the manual command', () => {
    status = { installer_ready: false, installer_problem: 'installer_missing', installer_detail: 'no binaries in the bundle', manual_command: 'sudo bash install-macos.sh --user a' };
    show({ problem: 'installer_missing' });
    expect(installBtn()).toBeDisabled();
    expect(screen.getByText(i18n.t('home.helper.errors.installer_missing'))).toBeInTheDocument();
    expect(screen.getByTestId('helper-error-detail')).toHaveTextContent('no binaries in the bundle');
    expect(screen.getByTestId('helper-manual-command')).toHaveTextContent('sudo bash install-macos.sh --user a');
  });

  it('running: shows the phase and no error', () => {
    show({ busy: true, progress: { op: 'install', phase: 'authorizing', message: null, code: null } });
    expect(screen.getByTestId('helper-progress')).toHaveTextContent(i18n.t('home.helper.progress.authorizing'));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('failed: real error text and the manual command', () => {
    status = { manual_command: 'sudo bash install-linux.sh --user a' };
    show({ error: { code: 'helper_install_failed', message: 'install failed (exit 1): nft missing' } });
    expect(screen.getByRole('alert')).toBeInTheDocument();
    expect(screen.getByTestId('helper-error-detail')).toHaveTextContent('nft missing');
    expect(screen.getByTestId('helper-manual-command')).toHaveTextContent('install-linux.sh');
  });

  it('cancelled: calm message without a manual command', () => {
    status = { manual_command: 'x' };
    show({ error: { code: 'elevation_cancelled', message: 'm' } });
    expect(screen.queryByTestId('helper-manual-command')).toBeNull();
  });

  it('success: a finished progress event shows no phase and no error', () => {
    show({ progress: { op: 'install', phase: 'done', message: null, code: null } });
    expect(screen.getByTestId('helper-progress')).toBeEmptyDOMElement();
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
