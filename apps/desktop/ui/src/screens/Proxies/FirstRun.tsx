import { Check, Copy, Info, Layers, Loader2, Plus, TriangleAlert } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { useEngine, useGeoip } from '@/api/hooks';
import { Button, Progress } from '@/components/ui';
import { copyText } from '@/lib/download';
import { toast } from '@/store/toastStore';
import type { EngineState, GeoipStatus } from '@/api/types';

export const FIRST_POOL_SIZE = 10;

type StepTone = 'ok' | 'busy' | 'error' | 'idle';
export interface Step {
  id: 'engine' | 'geoip';
  tone: StepTone;
  label: string;
  detail: string;
  /** 0..100 when known, undefined = indeterminate. */
  percent?: number;
  /** The step is still running, so a progress bar is shown. */
  progress: boolean;
}

/** Pure mapping from engine + GeoIP status to the first-run checklist (unit-tested). */
export function firstRunSteps(
  engine: EngineState | undefined,
  geoip: GeoipStatus | undefined,
  t: (k: string, o?: Record<string, unknown>) => string,
): Step[] {
  const steps: Step[] = [];
  if (engine) {
    if (engine.state === 'ready') steps.push({ id: 'engine', tone: 'ok', label: t('proxies.firstRun.engine'), detail: t('proxies.firstRun.engineReady'), progress: false });
    else if (engine.state === 'bootstrapping')
      steps.push({ id: 'engine', tone: 'busy', label: t('proxies.firstRun.engine'), detail: engine.note ? `${t('engine.bootstrapping', { percent: engine.percent })} · ${engine.note}` : t('engine.bootstrapping', { percent: engine.percent }), percent: engine.percent, progress: true });
    else if (engine.state === 'failed') steps.push({ id: 'engine', tone: 'error', label: t('proxies.firstRun.engine'), detail: `${t('proxies.firstRun.engineFailed')}: ${engine.reason}`, progress: false });
    else steps.push({ id: 'engine', tone: 'idle', label: t('proxies.firstRun.engine'), detail: t('proxies.firstRun.engineStopped'), progress: false });
  }
  if (geoip && geoip.state !== 'ready') {
    const label = t('proxies.firstRun.geoip');
    if (geoip.state === 'error') steps.push({ id: 'geoip', tone: 'error', label, detail: t('proxies.firstRun.geoipError'), progress: false });
    else if (geoip.state === 'downloading' || geoip.state === 'updating')
      steps.push({ id: 'geoip', tone: 'busy', label, detail: t('proxies.firstRun.geoipWorking'), progress: true });
    else steps.push({ id: 'geoip', tone: 'busy', label, detail: geoip.waiting_for_tor ? t('proxies.firstRun.geoipWaiting') : t('proxies.firstRun.geoipWorking'), progress: true });
  }
  return steps;
}

function StepRow({ step }: { step: Step }) {
  const { t } = useTranslation();
  const icon: ReactNode =
    step.tone === 'ok' ? <Check size={14} className="text-ok" aria-hidden /> : step.tone === 'error' ? <TriangleAlert size={14} className="text-warn" aria-hidden /> : step.tone === 'busy' ? <Loader2 size={14} className="cq-spin text-accent-text" aria-hidden /> : <span className="h-2 w-2 rounded-full bg-idle" aria-hidden />;
  return (
    <li className="flex flex-col gap-1.5">
      <div className="flex items-start gap-2">
        <span className="mt-0.5 flex w-4 justify-center">{icon}</span>
        <div className="min-w-0 flex-1">
          <div className="text-sm font-medium">{step.label}</div>
          <div className="text-xs text-fg-muted">{step.detail}</div>
          {step.id === 'geoip' && step.tone !== 'ok' && <div className="text-xs text-fg-subtle">{t('proxies.firstRun.geoipOptional')}</div>}
        </div>
      </div>
      {step.progress && <Progress value={step.percent} label={step.label} className="ml-6 w-auto" />}
    </li>
  );
}

/**
 * Empty-state onboarding: shows what the app is waiting for (engine bootstrap, GeoIP download), offers one-click
 * "Create a pool of N", and explains how to use the addresses and what unique exit IPs can and cannot promise.
 */
export function FirstRun({ onCreatePool, onCreateOne }: { onCreatePool: () => void; onCreateOne: () => void }) {
  const { t } = useTranslation();
  const engine = useEngine().data;
  const geoip = useGeoip().data;
  const steps = firstRunSteps(engine, geoip, t as never).filter((s) => s.tone !== 'ok');
  const example = t('proxies.firstRun.exampleAddr');
  const copyExample = async () => ((await copyText(example)) ? toast.success(t('common.copied')) : toast.error(t('common.copyFailed')));
  return (
    <div className="mx-auto flex w-full max-w-xl flex-col gap-5 overflow-y-auto px-6 py-10">
      <div className="flex flex-col items-center gap-2 text-center">
        <Layers size={26} className="text-fg-subtle" aria-hidden />
        <h3 className="text-lg font-medium">{t('proxies.firstRun.title')}</h3>
        <p className="max-w-md text-base text-fg-muted">{t('proxies.firstRun.body')}</p>
        <div className="mt-2 flex flex-wrap items-center justify-center gap-2">
          <Button variant="primary" className="!h-9 !px-4" onClick={onCreatePool}>
            <Layers size={14} aria-hidden /> {t('proxies.firstRun.createPool', { count: FIRST_POOL_SIZE })}
          </Button>
          <Button variant="ghost" onClick={onCreateOne}>
            <Plus size={13} aria-hidden /> {t('proxies.firstRun.createOne')}
          </Button>
        </div>
      </div>

      {steps.length > 0 && (
        <section aria-label={t('proxies.firstRun.stepsTitle')} className="rounded-lg border border-line bg-surface-2 p-3">
          <h4 className="mb-2 text-sm font-medium text-fg-muted">{t('proxies.firstRun.stepsTitle')}</h4>
          <ul className="flex flex-col gap-3" role="status">
            {steps.map((s) => (
              <StepRow key={s.id} step={s} />
            ))}
          </ul>
        </section>
      )}

      <section className="rounded-lg border border-line p-3">
        <h4 className="mb-1 text-sm font-medium text-fg-muted">{t('proxies.firstRun.useTitle')}</h4>
        <p className="text-sm text-fg-muted">{t('proxies.firstRun.useBody')}</p>
        <div className="mt-2 flex items-center gap-2 rounded-md border border-control bg-surface-2 py-1 pr-1 pl-2.5">
          <code className="mono selectable min-w-0 flex-1 truncate text-sm">{example}</code>
          <Button size="sm" variant="ghost" aria-label={t('proxies.firstRun.copyExample')} onClick={() => void copyExample()}>
            <Copy size={12} aria-hidden /> {t('common.copy')}
          </Button>
        </div>
        <p className="mt-2 text-xs text-fg-subtle">{t('proxies.firstRun.useAfter')}</p>
      </section>

      <section className="flex gap-2 rounded-lg border border-line p-3 text-sm">
        <Info size={15} className="mt-0.5 shrink-0 text-fg-subtle" aria-hidden />
        <div>
          <h4 className="font-medium text-fg-muted">{t('proxies.firstRun.uniqueTitle')}</h4>
          <p className="mt-0.5 text-fg-muted">{t('proxies.firstRun.uniqueBody')}</p>
        </div>
      </section>
    </div>
  );
}
