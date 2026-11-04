// 应用外壳：桌面侧栏 + 顶栏；窄屏/Android 切换为底部导航

import { useEffect, useMemo, type ReactNode } from 'react';
import {
  BarChart3,
  Cable,
  FileStack,
  Gauge,
  Globe,
  Power,
  ScrollText,
  Search,
  Settings2,
  ShieldCheck,
  Workflow,
} from 'lucide-react';
import { useApp, type PageId } from '../../store/app';
import { cn, Kbd, Segmented, Switch, Tooltip } from '../ui';
import { formatSpeed } from '../../lib/format';
import type { ProxyMode } from '../../lib/types';

export const NAV: { id: PageId; label: string; short: string; icon: typeof Gauge; group: 'main' | 'tools' }[] = [
  { id: 'dashboard', label: '概览', short: '概览', icon: Gauge, group: 'main' },
  { id: 'proxies', label: '代理', short: '代理', icon: Globe, group: 'main' },
  { id: 'profiles', label: '订阅', short: '订阅', icon: FileStack, group: 'main' },
  { id: 'connections', label: '连接', short: '连接', icon: Cable, group: 'main' },
  { id: 'rules', label: '规则与覆写', short: '规则', icon: Workflow, group: 'tools' },
  { id: 'usage', label: '流量统计', short: '统计', icon: BarChart3, group: 'tools' },
  { id: 'doctor', label: '网络体检', short: '体检', icon: ShieldCheck, group: 'tools' },
  { id: 'logs', label: '日志', short: '日志', icon: ScrollText, group: 'tools' },
  { id: 'settings', label: '设置', short: '设置', icon: Settings2, group: 'tools' },
];

const MODES: { value: ProxyMode; label: string }[] = [
  { value: 'rule', label: '规则' },
  { value: 'global', label: '全局' },
  { value: 'direct', label: '直连' },
];

/** 应用强调色与自定义 CSS */
function useCustomStyle() {
  const accent = useApp((s) => s.settings?.accent ?? '');
  const css = useApp((s) => s.settings?.customCss ?? '');
  useEffect(() => {
    const root = document.documentElement;
    if (accent) {
      root.style.setProperty('--accent', accent);
      root.style.setProperty('--accent-hover', `color-mix(in srgb, ${accent} 88%, white)`);
      root.style.setProperty('--accent-soft', `color-mix(in srgb, ${accent} 15%, transparent)`);
      root.style.setProperty('--accent-fg', '#ffffff');
    } else {
      ['--accent', '--accent-hover', '--accent-soft', '--accent-fg'].forEach((k) => root.style.removeProperty(k));
    }
  }, [accent]);
  useEffect(() => {
    let el = document.getElementById('aura-custom-css') as HTMLStyleElement | null;
    if (!el) {
      el = document.createElement('style');
      el.id = 'aura-custom-css';
      document.head.appendChild(el);
    }
    el.textContent = css;
  }, [css]);
}

export function useTheme() {
  const theme = useApp((s) => s.settings?.theme ?? 'system');
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const dark = theme === 'dark' || (theme === 'system' && mq.matches);
      document.documentElement.classList.toggle('dark', dark);
    };
    apply();
    mq.addEventListener('change', apply);
    return () => mq.removeEventListener('change', apply);
  }, [theme]);
}

function StatusPanel() {
  const status = useApp((s) => s.status);
  const memory = useApp((s) => s.memory);
  const kind = useApp((s) => s.backend?.kind);
  const settings = useApp((s) => s.settings);
  const profiles = useApp((s) => s.profiles);
  const down = useApp((s) => s.traffic.down);
  const go = useApp((s) => s.go);
  const patchSettings = useApp((s) => s.patchSettings);
  const state = status.running ? 'running' : status.starting ? 'starting' : 'stopped';
  const color = { running: 'bg-good', starting: 'bg-warn', stopped: 'bg-bad' }[state];
  const text = { running: '内核运行中', starting: '内核启动中', stopped: '内核已停止' }[state];
  const profile = profiles.find((p) => p.id === settings?.activeProfile);
  // 侧栏迷你流量条：最近 30 秒
  const recent = down.slice(-30);
  const max = Math.max(...recent, 1);
  return (
    <div className="space-y-2.5 rounded-xl border border-line bg-surface/60 p-2.5">
      <div className="flex h-7 items-end gap-[2px]" aria-hidden>
        {recent.map((v, i) => (
          <span key={i} className="flex-1 rounded-[1px] bg-down/70 transition-[height] duration-500" style={{ height: `${Math.max(6, (v / max) * 100)}%`, opacity: 0.35 + (i / recent.length) * 0.65 }} />
        ))}
      </div>
      {settings && (
        <div className="space-y-1.5">
          <label className="flex items-center justify-between text-xs text-muted">
            系统代理
            <Switch checked={settings.systemProxy} onChange={(v) => void patchSettings({ systemProxy: v })} label="系统代理" />
          </label>
          <label className="flex items-center justify-between text-xs text-muted">
            虚拟网卡
            <Switch checked={settings.tunEnabled} onChange={(v) => void patchSettings({ tunEnabled: v })} label="TUN" />
          </label>
        </div>
      )}
      <div className="border-t border-line pt-2">
        <button onClick={() => go('profiles')} className="block w-full truncate text-left text-xs font-medium text-fg hover:text-accent">
          {profile?.name ?? '未选择配置'}
        </button>
        <Tooltip content={status.error ? `错误：${status.error}` : `内存 ${(memory / 1048576).toFixed(1)} MB`}>
          <div className="mt-1 flex items-center gap-1.5 text-[11px] text-subtle">
            <span className={cn('size-1.5 shrink-0 rounded-full', color, state === 'starting' && 'pulse-dot')} />
            <span className="truncate">
              {text}
              {status.version ? ` · ${status.version}` : ''}
            </span>
            {kind === 'mock' && <span className="ml-auto shrink-0 rounded bg-warn-soft px-1 text-[10px] text-warn">模拟</span>}
          </div>
        </Tooltip>
      </div>
    </div>
  );
}

function Sidebar() {
  const page = useApp((s) => s.page);
  const go = useApp((s) => s.go);
  const connCount = useApp((s) => s.conns.length);
  const platform = useApp((s) => s.info?.platform);
  const groups = useMemo(() => [NAV.filter((n) => n.group === 'main'), NAV.filter((n) => n.group === 'tools')], []);
  return (
    <aside className="glass relative z-10 flex w-[212px] shrink-0 flex-col border-r border-line max-md:hidden">
      <div data-tauri-drag-region className={cn('flex h-[52px] items-center gap-2.5 px-4', platform === 'macos' && 'pl-[84px]')}>
        <img src="/logo.svg" alt="" className="pointer-events-none size-6" />
        <span className="pointer-events-none text-[14px] font-semibold tracking-tight">AuraClash</span>
      </div>
      <nav className="flex-1 space-y-4 overflow-y-auto px-2.5 pt-2">
        {groups.map((items, gi) => (
          <div key={gi} className="space-y-0.5">
            {gi === 1 && <div className="px-2.5 pb-1 text-[11px] font-medium text-subtle">工具</div>}
            {items.map((n) => {
              const active = page === n.id;
              return (
                <button
                  key={n.id}
                  onClick={() => go(n.id)}
                  aria-current={active ? 'page' : undefined}
                  className={cn(
                    'group relative flex h-8 w-full items-center gap-2.5 rounded-lg px-2.5 text-[13px] transition-colors',
                    active ? 'bg-accent-soft font-medium text-accent' : 'text-muted hover:bg-surface-2 hover:text-fg',
                  )}
                >
                  {active && <span className="absolute top-1.5 bottom-1.5 -left-2.5 w-[3px] rounded-r-full bg-accent" />}
                  <n.icon className="size-4 shrink-0" strokeWidth={active ? 2.2 : 1.8} />
                  <span className="flex-1 text-left">{n.label}</span>
                  {n.id === 'connections' && connCount > 0 && <span className="num font-mono text-[11px] text-subtle">{connCount}</span>}
                </button>
              );
            })}
          </div>
        ))}
      </nav>
      <div className="p-2.5">
        <StatusPanel />
      </div>
    </aside>
  );
}

function SpeedReadout() {
  const down = useApp((s) => s.traffic.down[s.traffic.down.length - 1]);
  const up = useApp((s) => s.traffic.up[s.traffic.up.length - 1]);
  return (
    <div className="num hidden items-center gap-3 font-mono text-xs lg:flex">
      <span className="flex items-center gap-1 text-down">↓ {formatSpeed(down)}</span>
      <span className="flex items-center gap-1 text-up">↑ {formatSpeed(up)}</span>
    </div>
  );
}

function TopBar() {
  const settings = useApp((s) => s.settings);
  const setMode = useApp((s) => s.setMode);
  const setPalette = useApp((s) => s.setPalette);
  const page = useApp((s) => s.page);
  const title = NAV.find((n) => n.id === page)?.label;
  const platform = useApp((s) => s.info?.platform);
  const isMac = platform === 'macos';
  return (
    <header
      data-tauri-drag-region
      className="glass relative z-10 flex h-[52px] shrink-0 items-center gap-3 border-b border-line px-4 max-md:px-3"
      style={platform === 'windows' ? { paddingRight: 148 } : undefined}
    >
      <div className="pointer-events-none flex items-center gap-2 md:hidden">
        <img src="/logo.svg" alt="" className="size-6" />
        <span className="text-[14px] font-semibold">{title}</span>
      </div>
      <button
        onClick={() => setPalette(true)}
        className="flex h-8 min-w-0 max-w-[340px] flex-1 items-center gap-2 rounded-lg border border-line bg-surface/70 px-2.5 text-xs text-subtle transition-colors hover:border-line-strong max-md:ml-auto max-md:w-8 max-md:max-w-8 max-md:flex-none max-md:justify-center max-md:px-0"
      >
        <Search className="size-3.5 shrink-0" />
        <span className="flex-1 truncate text-left max-md:hidden">搜索节点、跳转页面、模拟分流…</span>
        <span className="flex gap-0.5 max-md:hidden">
          <Kbd>{isMac ? '⌘' : 'Ctrl'}</Kbd>
          <Kbd>K</Kbd>
        </span>
      </button>
      <div className="ml-auto flex shrink-0 items-center gap-2 max-md:ml-0 md:gap-3">
        <CorePower compact />
        <SpeedReadout />
        {settings && <Segmented size="sm" value={settings.mode} onChange={(m) => void setMode(m)} options={MODES} />}
      </div>
    </header>
  );
}

export function CorePower({ compact = false }: { compact?: boolean }) {
  const status = useApp((s) => s.status);
  const toggleCore = useApp((s) => s.toggleCore);
  const running = status.running;
  const label = status.starting ? '启动中' : running ? '停止' : '启动';
  if (compact) {
    return (
      <button
        type="button"
        aria-label={label}
        disabled={status.starting}
        onClick={() => void toggleCore()}
        className={cn(
          'inline-flex h-8 items-center gap-1 rounded-lg px-2.5 text-xs font-medium md:hidden',
          running ? 'bg-surface-2 text-fg' : 'bg-accent text-accent-fg',
          status.starting && 'opacity-70',
        )}
      >
        <Power className={cn('size-3.5', status.starting && 'spin')} />
        {label}
      </button>
    );
  }
  return (
    <button
      type="button"
      disabled={status.starting}
      onClick={() => void toggleCore()}
      className={cn(
        'inline-flex h-10 min-w-24 items-center justify-center gap-1.5 rounded-xl px-4 text-sm font-medium',
        running ? 'bg-surface-2 text-fg' : 'bg-accent text-accent-fg',
        status.starting && 'opacity-70',
      )}
    >
      <Power className={cn('size-4', status.starting && 'spin')} />
      {label}
    </button>
  );
}

function BottomDock() {
  const page = useApp((s) => s.page);
  const go = useApp((s) => s.go);
  const items = NAV.filter((n) => ['dashboard', 'proxies', 'profiles', 'connections', 'settings'].includes(n.id));
  return (
    <nav className="glass fixed inset-x-3 bottom-3 z-30 flex h-[60px] items-center justify-around rounded-2xl border border-line shadow-pop md:hidden" style={{ marginBottom: 'env(safe-area-inset-bottom)' }}>
      {items.map((n) => {
        const active = page === n.id;
        return (
          <button key={n.id} onClick={() => go(n.id)} className={cn('flex w-14 flex-col items-center gap-0.5 rounded-xl py-1.5 text-[10.5px] transition-colors', active ? 'text-accent' : 'text-muted')}>
            <n.icon className="size-5" strokeWidth={active ? 2.2 : 1.8} />
            {n.short}
          </button>
        );
      })}
    </nav>
  );
}

export function Shell({ children }: { children: ReactNode }) {
  useTheme();
  useCustomStyle();
  const setPalette = useApp((s) => s.setPalette);
  const page = useApp((s) => s.page);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPalette(!useApp.getState().paletteOpen);
      }
      if ((e.metaKey || e.ctrlKey) && /^[1-8]$/.test(e.key)) {
        e.preventDefault();
        useApp.getState().go(NAV[Number(e.key) - 1].id);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [setPalette]);

  return (
    <div className="relative flex h-full">
      <div className="aurora" />
      <Sidebar />
      <div className="relative flex min-w-0 flex-1 flex-col">
        <TopBar />
        <main className="relative min-h-0 flex-1 overflow-y-auto">
          <div key={page} className="page-in mx-auto w-full max-w-[1400px] px-5 pt-5 pb-8 max-md:px-3 max-md:pt-3 max-md:pb-40">{children}</div>
        </main>
      </div>
      <BottomDock />
    </div>
  );
}

