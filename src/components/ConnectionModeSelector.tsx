import { useId } from 'react';
import { Check, Loader2, Monitor, Network, Settings2, ShieldAlert } from 'lucide-react';
import { useApp } from '../store/app';
import type { Settings } from '../lib/types';
import { cn } from './ui';

const modes = [
  { value: 'system', label: '系统代理', icon: Monitor },
  { value: 'tun', label: '虚拟网卡', icon: Network },
] as const;

export function ConnectionModeSelector({ compact = false, inline = false, className }: { compact?: boolean; inline?: boolean; className?: string }) {
  const id = useId();
  const settings = useApp((s) => s.settings);
  const info = useApp((s) => s.info);
  const connection = useApp((s) => s.connection);
  const saving = useApp((s) => s.connectionModeBusy);
  const coreBusy = useApp((s) => s.coreBusy);
  const select = useApp((s) => s.setConnectionMode);
  const openSettings = useApp((s) => s.openNetworkSettings);
  const active = ['connecting', 'connected', 'disconnecting'].includes(connection.phase);
  const selected: Settings['connectionMode'] = connection.phase === 'connected' ? connection.transport : settings?.connectionMode ?? 'system';
  const locked = active || coreBusy || !settings;
  const disabled = locked || saving;
  const name = selected === 'tun' ? '虚拟网卡' : '系统代理';
  const needsPermission = selected === 'tun' && !!info && !info.tunPermission && connection.phase !== 'connected';
  const unsupported = selected === 'tun' && info?.platform === 'android';
  const state = saving ? '正在保存接管方式' : connection.phase === 'connected' ? `${name}已连接`
    : connection.phase === 'connecting' ? `${name}连接中` : connection.phase === 'disconnecting' ? `${name}断开中` : `${name}未连接`;

  return <div data-testid="connection-mode-selector" data-layout={inline ? 'inline' : 'block'} className={cn('min-w-0', inline ? 'inline-flex w-fit max-w-full flex-wrap items-center gap-x-0.5 gap-y-1' : 'w-full max-w-72', className)}>
    {!compact && !inline && <div className="mb-1 flex h-6 items-center justify-between text-xs text-muted">
      <span className="inline-flex items-center gap-1.5 font-medium"><Network className="size-3.5" aria-hidden />网络设置</span>
      <button type="button" aria-label="网络设置" title="网络设置" onClick={openSettings} className="flex size-6 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"><Settings2 className="size-3.5" /></button>
    </div>}
    <fieldset role="radiogroup" aria-label="网络接管方式" aria-busy={saving} aria-disabled={disabled} disabled={locked} title={active ? '请先断开代理，再切换接管方式' : undefined} className="m-0 min-w-0 border-0 p-0">
      <div className={cn(inline ? 'inline-flex items-center gap-0.5 rounded-md border border-line bg-surface-2 p-0.5' : 'grid grid-cols-2 gap-1.5')}>
        {modes.map(({ value, label, icon: Icon }) => <label key={value} className={cn('relative min-w-0', disabled ? 'cursor-not-allowed' : 'cursor-pointer')}>
          <input className="peer sr-only" type="radio" aria-label={label} name={`connection-mode-${id}`} value={value} checked={selected === value} disabled={saving && selected !== value} onChange={() => void select(value)} />
          <span className={cn('flex min-w-0 items-center justify-center rounded-md border font-medium transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent', inline ? 'h-6 gap-0.5 px-1 text-xs' : 'h-8 gap-1.5 px-2 text-[13px] max-sm:h-9', selected === value ? 'border-accent bg-accent text-accent-fg' : 'border-transparent bg-surface-2 text-muted', !disabled && selected !== value && 'hover:border-line-strong hover:text-fg')}>
            <Icon className={cn('shrink-0', inline ? 'size-3' : 'size-3.5')} aria-hidden /><span className="whitespace-nowrap">{inline && value === 'tun' ? 'TUN' : label}</span>{inline && value === 'tun' && <small className="whitespace-nowrap text-[10px] font-normal">虚拟网卡</small>}{!inline && <Check className={cn('size-3 shrink-0', selected !== value && 'invisible')} aria-hidden />}
          </span>
        </label>)}
      </div>
    </fieldset>
    {inline && <>
      <button type="button" aria-label="网络设置" title="网络设置" onClick={openSettings} className="flex size-6 shrink-0 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg focus-visible:outline-2 focus-visible:outline-accent">{saving ? <Loader2 className="size-3 spin" /> : <Settings2 className="size-3" />}</button>
      {needsPermission && !unsupported && <button type="button" aria-label="TUN 授权设置" title="在设置中申请 TUN 权限，仍需系统管理员确认" onClick={openSettings} className="inline-flex h-6 shrink-0 items-center gap-1 text-xs text-warn underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-accent"><ShieldAlert className="size-3" aria-hidden />授权</button>}
      {unsupported && <span className="text-xs text-warn">暂不支持</span>}
    </>}
    {!compact && <div data-testid="connection-mode-state" aria-live="polite" className={inline ? 'sr-only' : 'mt-1 flex min-h-5 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted max-sm:justify-center'}>
      {saving ? <Loader2 className="size-3 spin" aria-hidden /> : <span className={cn('size-1.5 shrink-0 rounded-full', connection.phase === 'connected' ? 'bg-good' : 'bg-subtle')} aria-hidden />}
      <span>{state}</span>
      {(needsPermission || unsupported) && <span className="inline-flex items-center gap-1 text-warn"><ShieldAlert className="size-3" aria-hidden />{unsupported ? '此平台暂未支持' : '需要授权'}</span>}
    </div>}
  </div>;
}
