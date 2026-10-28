import { lazy, Suspense, useEffect } from 'react';
import * as TooltipPrimitive from '@radix-ui/react-tooltip';
import { Loader2 } from 'lucide-react';
import { useApp, type PageId } from './store/app';
import { Shell } from './components/layout/Shell';
import { CommandPalette } from './components/layout/CommandPalette';
import { Toaster } from './components/common';
import { Dashboard } from './pages/Dashboard';
import { ErrorBoundary } from './components/ErrorBoundary';
import { PanelConsentPrompt } from './components/panel';

const pages: Record<PageId, React.ComponentType> = {
  dashboard: Dashboard,
  proxies: lazy(() => import('./pages/Proxies').then((m) => ({ default: m.Proxies }))),
  profiles: lazy(() => import('./pages/Profiles').then((m) => ({ default: m.Profiles }))),
  connections: lazy(() => import('./pages/Connections').then((m) => ({ default: m.Connections }))),
  rules: lazy(() => import('./pages/Rules').then((m) => ({ default: m.Rules }))),
  doctor: lazy(() => import('./pages/Doctor').then((m) => ({ default: m.Doctor }))),
  usage: lazy(() => import('./pages/Usage').then((m) => ({ default: m.Usage }))),
  logs: lazy(() => import('./pages/Logs').then((m) => ({ default: m.Logs }))),
  settings: lazy(() => import('./pages/Settings').then((m) => ({ default: m.Settings }))),
};

function Splash({ error }: { error?: string | null }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3">
      <img src="/logo.svg" alt="" className="size-14" />
      {error ? (
        <div className="max-w-md text-center text-sm text-bad">初始化失败：{error}</div>
      ) : (
        <Loader2 className="size-5 spin text-muted" />
      )}
    </div>
  );
}

export function App() {
  const ready = useApp((s) => s.ready);
  const bootError = useApp((s) => s.bootError);
  const page = useApp((s) => s.page);
  const boot = useApp((s) => s.boot);

  useEffect(() => {
    void boot();
    // 供自动化截图与调试使用
    (window as unknown as { __aura: unknown; __auraStore: unknown }).__aura = { go: useApp.getState().go };
    (window as unknown as { __auraStore: unknown }).__auraStore = useApp;
  }, [boot]);

  if (!ready) return <Splash error={bootError} />;
  const Page = pages[page];
  return (
    <TooltipPrimitive.Provider>
      <Shell>
        <Suspense fallback={<div className="flex h-60 items-center justify-center"><Loader2 className="size-5 spin text-muted" /></div>}>
          <ErrorBoundary resetKey={page}>
            <Page />
          </ErrorBoundary>
        </Suspense>
      </Shell>
      <CommandPalette />
      <PanelConsentPrompt />
      <Toaster />
    </TooltipPrimitive.Provider>
  );
}
