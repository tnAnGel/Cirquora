import { useTranslation } from 'react-i18next';
import { Button, Callout, Dialog } from '@/components/ui';
import type { HelperProgressEvent } from '@/api/system';
import { useHelperStatus } from './sys';

export interface HelperDialogProps {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  onInstall: () => void;
  busy: boolean;
  /** Latest `cirquora://helper-install` event of the running install, if any. */
  progress?: HelperProgressEvent | null;
  /** Rejection of the last install attempt (`code` selects the explanation). */
  error?: { code: string; message: string } | null;
  /** The installer of this build cannot run (`installer_missing`, `installer_required`, ...): the button stays off. */
  problem?: string | null;
  /**
   * `service`: the backend answered `requires_service` (Whole-system mode needs the background service, a dedicated
   * account; the app itself never runs it). `helper`: only the network helper is missing.
   */
  variant?: 'helper' | 'service';
}

const KNOWN = ['elevation_cancelled', 'installer_missing', 'installer_required', 'installer_tampered', 'helper_install_failed', 'machine_install_required'] as const;
type Known = (typeof KNOWN)[number];
const isKnown = (c: string): c is Known => (KNOWN as readonly string[]).includes(c);

/** First-run explanation shown before the OS asks for administrator rights to install the helper. */
export function HelperDialog({ open, onOpenChange, onInstall, busy, progress, error, problem, variant = 'helper' }: HelperDialogProps) {
  const { t } = useTranslation();
  const items = ['what', 'why', 'remove'] as const;
  const ns = variant === 'service' ? 'home.helper.service' : 'home.helper';
  const phase = busy && progress && progress.phase !== 'done' && progress.phase !== 'failed' ? progress.phase : null;
  // Same query as the Home screen's: only used to show the real installer text and the manual command next to a problem.
  const status = useHelperStatus(open).data;
  const manual = status?.manual_command ?? null;
  const detail = status?.installer_detail ?? null;
  const blocker = problem && isKnown(problem) ? problem : problem ? 'installer_missing' : null;
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={t(`${ns}.title`)}
      description={t(`${ns}.intro`)}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>{t('home.helper.later')}</Button>
          <Button variant="primary" loading={busy} disabled={!!blocker} onClick={onInstall} autoFocus>
            {t(`${ns}.install`)}
          </Button>
        </>
      }
    >
      <dl className="flex flex-col gap-3 text-base">
        {items.map((k) => (
          <div key={k}>
            <dt className="font-medium">{t(`${ns}.${k}Title`)}</dt>
            <dd className="mt-0.5 text-fg-muted">{t(`${ns}.${k}`)}</dd>
          </div>
        ))}
      </dl>
      <div role="status" aria-live="polite" className="mt-3 text-sm text-fg-muted" data-testid="helper-progress">
        {phase ? t(`home.helper.progress.${phase}`) : null}
      </div>
      {blocker && !busy && (
        <Callout tone="warn" className="mt-3" title={t('home.helper.errors.notAvailableTitle')}>
          {t(`home.helper.errors.${blocker}`)}
          {detail && <Detail text={detail} />}
          {manual && <Manual command={manual} />}
        </Callout>
      )}
      {error && !busy && (
        <Callout tone={error.code === 'elevation_cancelled' ? 'warn' : 'danger'} role="alert" className="mt-3" title={t('home.helper.errors.failedTitle')}>
          {isKnown(error.code) ? t(`home.helper.errors.${error.code}`) : error.message}
          {isKnown(error.code) && error.code !== 'elevation_cancelled' && <Detail text={error.message} />}
          {manual && error.code !== 'elevation_cancelled' && <Manual command={manual} />}
        </Callout>
      )}
    </Dialog>
  );
}

function Detail({ text }: { text: string }) {
  return (
    <pre className="mt-2 whitespace-pre-wrap break-words text-xs font-mono" data-testid="helper-error-detail">
      {text}
    </pre>
  );
}

function Manual({ command }: { command: string }) {
  const { t } = useTranslation();
  return (
    <div className="mt-2 text-sm">
      {t('home.helper.errors.manual')}
      <pre className="mt-1 whitespace-pre-wrap break-all rounded bg-surface-2 p-2 text-xs font-mono select-all" data-testid="helper-manual-command">
        {command}
      </pre>
    </div>
  );
}
