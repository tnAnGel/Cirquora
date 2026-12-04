import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@fontsource-variable/inter';
import '@fontsource-variable/jetbrains-mono';
import './index.css';
import './i18n';
import App from './App';
import { lazy, Suspense } from 'react';

// Dev-only visual test page for the UI primitives: /?kit=1 (tree-shaken from production builds).
const Kit = import.meta.env.DEV && new URLSearchParams(location.search).has('kit') ? lazy(() => import('./components/ui/KitPage')) : null;
// Dev-only chart gallery: /?charts=1
const Charts = import.meta.env.DEV && new URLSearchParams(location.search).has('charts') ? lazy(() => import('./components/charts/ChartsGallery')) : null;
import { applyChromeClasses } from './lib/platform';

applyChromeClasses();

const queryClient = new QueryClient({
  defaultOptions: { queries: { staleTime: 10_000, refetchOnWindowFocus: false } },
});

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      {Charts ? (
        <Suspense fallback={null}>
          <Charts />
        </Suspense>
      ) : Kit ? (
        <Suspense fallback={null}>
          <Kit />
        </Suspense>
      ) : (
        <App />
      )}
    </QueryClientProvider>
  </StrictMode>,
);
