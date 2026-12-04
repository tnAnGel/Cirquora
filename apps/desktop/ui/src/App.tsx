import { Suspense, lazy, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { useBackendSync } from '@/api/hooks';
import { useAppStore } from '@/store/appStore';
import { useUiStore } from '@/store/uiStore';
import { useApplyTheme } from '@/theme/useTheme';
import { useGlobalShortcuts } from '@/lib/useGlobalShortcuts';
import { useMediaQuery } from '@/lib/useMediaQuery';
import { Sidebar } from '@/components/shell/Sidebar';
import { TitleBar } from '@/components/shell/TitleBar';
import { StatusBar } from '@/components/shell/StatusBar';
import { CommandPalette } from '@/components/shell/CommandPalette';
import { GlobalConfirm } from '@/components/shell/GlobalConfirm';
import { ShortcutsDialog } from '@/components/shell/ShortcutsDialog';
import { Toaster, TooltipProvider } from '@/components/ui';
import { OverviewScreen } from '@/screens/Overview/OverviewScreen';
import { ProxiesScreen } from '@/screens/Proxies/ProxiesScreen';
import { HomeScreen } from '@/screens/Home/HomeScreen';
import i18n from '@/i18n';

// Secondary screens are split out of the main chunk; Overview and Proxies stay eager.
const GroupsScreen = lazy(() => import('@/screens/Groups/GroupsScreen').then((m) => ({ default: m.GroupsScreen })));
const LocationsScreen = lazy(() => import('@/screens/Locations/LocationsScreen').then((m) => ({ default: m.LocationsScreen })));
const StatsScreen = lazy(() => import('@/screens/Stats').then((m) => ({ default: m.default })));
const ActivityScreen = lazy(() => import('@/screens/Activity/ActivityScreen').then((m) => ({ default: m.ActivityScreen })));
const SettingsScreen = lazy(() => import('@/screens/Settings/SettingsScreen').then((m) => ({ default: m.SettingsScreen })));
const SystemScreen = lazy(() => import('@/screens/System/SystemScreen').then((m) => ({ default: m.SystemScreen })));

export default function App() {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const screen = useUiStore((s) => s.screen);
  const collapsedPref = useUiStore((s) => s.sidebarCollapsed);
  const narrow = useMediaQuery('(max-width: 880px)');

  useApplyTheme();
  useGlobalShortcuts();
  useBackendSync();

  useEffect(() => {
    void i18n.changeLanguage(lang);
    document.documentElement.lang = lang;
  }, [lang]);

  return (
    <TooltipProvider>
      <a
        href="#cq-main"
        onClick={(e) => {
          e.preventDefault();
          document.getElementById('cq-main')?.focus();
        }}
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-[70] focus:rounded-md focus:bg-accent focus:px-3 focus:py-1.5 focus:text-accent-fg"
      >
        {t('a11y.skip')}
      </a>
      <div className="flex h-full flex-col">
        <div className="flex min-h-0 flex-1">
          <Sidebar collapsed={collapsedPref || narrow} />
          <main id="cq-main" tabIndex={-1} className="outline-none flex min-w-0 flex-1 flex-col" aria-label={t(`nav.${screen}`)}>
            <TitleBar />
            <div className="min-h-0 flex-1">
              {screen === 'home' && <HomeScreen />}
              {screen === 'overview' && <OverviewScreen />}
              {screen === 'proxies' && <ProxiesScreen />}
              <Suspense fallback={<div aria-busy className="p-6 text-sm text-fg-muted">{t('common.loading')}</div>}>
                {screen === 'groups' && <GroupsScreen />}
                {screen === 'locations' && <LocationsScreen />}
                {screen === 'stats' && <StatsScreen />}
                {screen === 'activity' && <ActivityScreen />}
                {screen === 'settings' && <SettingsScreen />}
                {screen === 'system' && <SystemScreen />}
              </Suspense>
            </div>
          </main>
        </div>
        <StatusBar />
      </div>
      <CommandPalette />
      <ShortcutsDialog />
      <GlobalConfirm />
      <Toaster />
    </TooltipProvider>
  );
}
