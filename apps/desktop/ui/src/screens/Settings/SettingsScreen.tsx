import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useSaveSettings } from '@/api/hooks';
import type { AppError } from '@/api/types';
import { Button, Callout, ErrorState, cn } from '@/components/ui';
import { askConfirm } from '@/store/confirmStore';
import { useUiStore } from '@/store/uiStore';
import { useSettingsIntent } from '@/components/shell/settingsIntent';
import { useAppStore } from '@/store/appStore';
import { useSettingsStore } from '@/store/settingsStore';
import { toast } from '@/store/toastStore';
import { useMediaQuery } from '@/lib/useMediaQuery';
import { resetToDefaults, validateSettings } from '@/lib/settings';
import { useSettingsDraft } from '@/lib/useSettingsDraft';
import { SECTIONS, SectionBody } from './sections';
import { SystemFooter } from './SystemSection';
import type { SectionId } from './sections';

export function SettingsScreen() {
  const { t } = useTranslation();
  const { query, saved, draft, dirty } = useSettingsDraft();
  const save = useSaveSettings();
  const patch = useSettingsStore((s) => s.patch);
  const patchLimit = useSettingsStore((s) => s.patchLimit);
  const setDraft = useSettingsStore((s) => s.set);
  // "Options" on Home requests a section (one-shot, see components/shell/settingsIntent).
  const [section, setSection] = useState<SectionId>(() => (useSettingsIntent.getState().consume() as SectionId | null) ?? 'general');
  const [saveError, setSaveError] = useState<AppError | null>(null);
  const compact = useMediaQuery('(max-width: 760px)');
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});

  const errors = useMemo(() => (draft ? validateSettings(draft) : {}), [draft]);
  const invalid = Object.keys(errors).length > 0;
  const canSave = dirty && !invalid && !save.isPending;

  const doSave = () => {
    if (!draft || !canSave) return;
    setSaveError(null);
    const { theme, lang } = useAppStore.getState();
    save.mutate(
      { ...draft, theme, language: lang, telemetry: false },
      {
        onSuccess: (s) => {
          setDraft({ ...s, limits: { ...s.limits } });
          toast.success(t('settings.saved'));
        },
        onError: (e) => setSaveError(e),
      },
    );
  };
  const saveRef = useRef(doSave);
  const sectionRef = useRef(section);
  useEffect(() => {
    saveRef.current = doSave;
    sectionRef.current = section;
  });
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // The whole-system category has its own draft and its own Ctrl/Cmd+S handler (SystemFooter).
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && sectionRef.current !== 'system') {
        e.preventDefault();
        saveRef.current();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Unsaved-changes guard: leaving Settings with edits asks first; closing the window gets the browser prompt.
  useEffect(() => {
    if (!dirty) return;
    const onUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
    };
    window.addEventListener('beforeunload', onUnload);
    const unsub = useUiStore.subscribe((s, prev) => {
      if (prev.screen !== 'settings' || s.screen === 'settings') return;
      const target = s.screen;
      useUiStore.setState({ screen: 'settings' });
      askConfirm({
        title: t('settings.leave.title'),
        body: t('settings.leave.body'),
        confirmLabel: t('settings.leave.confirm'),
        destructive: true,
        run: () => {
          const st = useSettingsStore.getState();
          if (saved) st.set({ ...saved, limits: { ...saved.limits } });
          useUiStore.getState().setScreen(target);
        },
      });
    });
    return () => {
      window.removeEventListener('beforeunload', onUnload);
      unsub();
    };
  }, [dirty, saved, t]);

  if (query.isError && !draft) return <ErrorState title={t('settings.loadFailed')} error={query.error} onRetry={() => void query.refetch()} />;
  if (!draft || !saved) return <div aria-busy className="p-6 text-sm text-fg-muted">{t('common.loading')}</div>;

  const discard = () => {
    setSaveError(null);
    setDraft({ ...saved, limits: { ...saved.limits } });
  };
  const resetAll = () =>
    askConfirm({
      title: t('settings.resetConfirm.title'),
      body: t('settings.resetConfirm.body'),
      confirmLabel: t('settings.reset'),
      destructive: true,
      run: () => {
        setSaveError(null);
        setDraft(resetToDefaults(draft));
      },
    });

  const onTabKey = (e: React.KeyboardEvent, i: number) => {
    const horizontal = compact;
    const next = (horizontal ? { ArrowRight: 1, ArrowLeft: -1 } : { ArrowDown: 1, ArrowUp: -1 })[e.key as 'ArrowDown'];
    let idx: number;
    if (next) idx = (i + next + SECTIONS.length) % SECTIONS.length;
    else if (e.key === 'Home') idx = 0;
    else if (e.key === 'End') idx = SECTIONS.length - 1;
    else return;
    e.preventDefault();
    const id = SECTIONS[idx]!.id;
    setSection(id);
    tabRefs.current[id]?.focus();
  };

  const showFooter = section !== 'about' && section !== 'system';

  return (
    <div className={cn('flex h-full min-h-0', compact && 'flex-col')}>
      <div
        role="tablist"
        aria-label={t('settings.categories')}
        aria-orientation={compact ? 'horizontal' : 'vertical'}
        className={cn(compact ? 'flex shrink-0 gap-0.5 overflow-x-auto border-b border-line px-2 py-1.5' : 'flex w-[196px] shrink-0 flex-col gap-0.5 overflow-y-auto border-r border-line p-2')}
      >
        {SECTIONS.map(({ id, icon: Icon }, i) => {
          const active = section === id;
          return (
            <button
              key={id}
              ref={(el) => { tabRefs.current[id] = el; }}
              role="tab"
              id={`tab-${id}`}
              aria-selected={active}
              aria-controls={`panel-${id}`}
              tabIndex={active ? 0 : -1}
              onClick={() => setSection(id)}
              onKeyDown={(e) => onTabKey(e, i)}
              className={cn('relative flex shrink-0 items-center gap-2.5 rounded-md px-2.5 text-left text-base transition-colors', compact ? 'h-8 whitespace-nowrap' : 'min-h-8 py-1 leading-tight', active ? 'bg-selected text-fg' : 'text-fg-muted hover:bg-hover hover:text-fg')}
            >
              {active && !compact && <span aria-hidden className="absolute top-1.5 bottom-1.5 left-0 w-[2px] rounded-full bg-accent" />}
              <Icon size={15} aria-hidden className={cn('shrink-0', active && 'text-accent-text')} />
              {t(`settings.sections.${id}`)}
            </button>
          );
        })}
      </div>

      <div className="flex min-h-0 min-w-0 flex-1 flex-col">
        <div role="tabpanel" id={`panel-${section}`} aria-labelledby={`tab-${section}`} tabIndex={-1} className="min-h-0 flex-1 overflow-y-auto">
          <div className="max-w-[780px] px-6 py-5 max-sm:px-4">
            <h2 className="text-xl font-semibold tracking-tight">{t(`settings.sections.${section}`)}</h2>
            <p className="mb-1 text-sm text-fg-muted">{t(`settings.subtitle.${section}`)}</p>
            <SectionBody id={section} draft={draft} patch={patch} patchLimit={patchLimit} errors={errors} />
          </div>
        </div>

        {section === 'system' && <SystemFooter />}
        {showFooter && (
          <div className="flex shrink-0 flex-wrap items-center gap-2 border-t border-line bg-surface px-4 py-2.5">
            <div className="min-w-[150px] flex-1 text-sm whitespace-nowrap" aria-live="polite">
              {saveError ? (
                <Callout tone="danger" role="alert" className="py-1.5 whitespace-normal">
                  <span className="selectable"><span className="font-medium text-fg">{t('settings.saveFailed')}</span> {saveError.message}</span>
                </Callout>
              ) : invalid ? (
                <span className="text-danger">{t('settings.invalid')}</span>
              ) : dirty ? (
                <span className="flex items-center gap-1.5 text-warn"><span aria-hidden className="h-1.5 w-1.5 rounded-full bg-warn" />{t('settings.unsaved')}</span>
              ) : (
                <span className="text-fg-subtle">{t('settings.allSaved')}</span>
              )}
            </div>
            <Button onClick={resetAll}>{t('settings.reset')}</Button>
            <Button disabled={!dirty} onClick={discard}>{t('settings.discard')}</Button>
            <Button variant="primary" disabled={!canSave} loading={save.isPending} onClick={doSave}>{t('settings.save')}</Button>
          </div>
        )}
      </div>
    </div>
  );
}
