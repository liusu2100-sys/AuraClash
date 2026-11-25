import { Loader2, Power, ChevronRight } from 'lucide-react';
import { useApp } from '../store/app';
import { cn } from './ui';
import { NodeName } from './common';
import { mainGroup, resolveChain } from '../lib/proxies';
import { ConnectionModeSelector } from './ConnectionModeSelector';

export const connectionLabels = { disconnected: '未连接', connecting: '连接中', connected: '已连接', disconnecting: '断开中', error: '连接异常' } as const;

export function connectionDuration(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  return [Math.floor(safe / 3600), Math.floor(safe / 60) % 60, safe % 60].map((n) => String(n).padStart(2, '0')).join(':');
}

export function ConnectionIndicator() {
  const connection = useApp((s) => s.connection);
  const go = useApp((s) => s.go);
  return <button type="button" onClick={() => go('dashboard')} className="inline-flex h-8 shrink-0 items-center gap-2 rounded-md px-2 text-xs text-muted" aria-label="查看代理连接">
    <span className={cn('size-1.5 rounded-full', connection.phase === 'connected' ? 'bg-good' : connection.phase === 'error' ? 'bg-bad' : 'bg-subtle')} />
    <span>{connectionLabels[connection.phase]}</span>
    {connection.phase === 'connected' && <span className="num font-mono tabular-nums">{connectionDuration(connection.elapsedSeconds)}</span>}
  </button>;
}

export function ProxyConnectionPanel() {
  const connection = useApp((s) => s.connection);
  const settings = useApp((s) => s.settings);
  const proxies = useApp((s) => s.proxies);
  const toggle = useApp((s) => s.toggleConnection);
  const modeBusy = useApp((s) => s.connectionModeBusy);
  // 严格隔离开着时不能连普通代理；已经连着的要能断开
  const isolated = useApp((s) => !!s.isolation?.enabled) && !['connected', 'connecting'].includes(connection.phase);
  const go = useApp((s) => s.go);
  const group = settings?.mode === 'global' ? proxies.GLOBAL : mainGroup(proxies);
  const chain = group ? resolveChain(proxies, group.name) : [];
  const node = connection.phase === 'connected' ? connection.node : settings?.mode === 'direct' ? 'DIRECT' : chain.at(-1);
  const connecting = connection.phase === 'connecting';
  const disconnecting = connection.phase === 'disconnecting';
  const connected = connection.phase === 'connected';
  const label = isolated ? '严格隔离已开启，不能连接普通代理' : connected ? '断开代理' : connecting ? '取消连接' : disconnecting ? '正在断开代理' : connection.phase === 'error' ? '重新连接代理' : '连接代理';
  return <section data-testid="proxy-connection-panel" aria-label="代理连接" className="@container col-span-12 min-w-0 border-b border-line px-1 py-4">
    <div data-testid="connection-layout" className="grid min-w-0 grid-cols-[minmax(0,1fr)_6rem] items-center gap-x-4 gap-y-2 @[36rem]:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_7rem] @[36rem]:gap-x-6">
    <div data-testid="connection-summary" className="col-start-1 row-start-1 min-w-0">
      <button type="button" onClick={() => go('proxies')} className="inline-flex max-w-full items-center gap-1 text-sm text-muted" aria-label="选择代理节点">
        <span className="shrink-0">当前节点</span><ChevronRight className="size-3 shrink-0" />
        <NodeName name={node || '未选择节点'} className="min-w-0 truncate font-medium text-fg" />
      </button>
      <div className={cn('mt-3 text-base font-semibold', connected ? 'text-good' : connection.phase === 'error' ? 'text-bad' : 'text-fg')} role="status">{connectionLabels[connection.phase]}</div>
      <div data-testid="connection-duration" className="num mt-1 font-mono text-[32px] leading-10 tabular-nums">{connectionDuration(connection.elapsedSeconds)}</div>
      <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-subtle">
        <span>本次连接时长</span><span>·</span><span>{{ rule: '规则模式', global: '全局模式', direct: '直连模式' }[settings?.mode ?? 'rule']}</span>
        {connected && <><span>·</span><span>{connection.latencyMs} ms</span></>}
      </div>
    </div>
    <ConnectionModeSelector inline className="col-start-1 row-start-2 justify-self-start @[36rem]:col-start-2 @[36rem]:row-start-1 @[36rem]:justify-self-center" />
    <div data-testid="connection-actions" className="col-start-2 row-span-2 row-start-1 flex w-24 flex-col items-center justify-self-center gap-2 @[36rem]:col-start-3 @[36rem]:row-span-1">
      <button type="button" aria-label={label} title={label} disabled={disconnecting || modeBusy || isolated} onClick={() => void toggle()} className={cn('flex size-24 shrink-0 items-center justify-center rounded-full border-2 transition-colors focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-accent', isolated ? 'cursor-not-allowed opacity-50' : 'disabled:cursor-wait', connected ? 'border-good bg-good text-white' : connection.phase === 'error' ? 'border-bad/40 bg-bad-soft text-bad' : 'border-line-strong bg-surface text-muted hover:border-accent hover:text-accent')}>
        {connecting || disconnecting ? <Loader2 className="size-9 spin" /> : <Power className="size-10" strokeWidth={1.75} />}
      </button>
      <span className="text-xs text-muted">{isolated ? '隔离中不可用' : connected ? '断开连接' : connecting ? '点击取消' : disconnecting ? '正在断开' : '启动连接'}</span>
    </div>
    {connection.error && <p role="alert" className="col-span-2 min-w-0 break-words text-xs text-bad @[36rem]:col-span-3">{connection.error}</p>}
    </div>
  </section>;
}
