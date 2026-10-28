// 全局命令面板（⌘K）：页面跳转、模式切换、节点切换、分流模拟

import { useMemo, useState } from 'react';
import { Command } from 'cmdk';
import * as DialogPrimitive from '@radix-ui/react-dialog';
import { ArrowRight, Gauge, Network, Power, RefreshCw, Route, Search, Zap } from 'lucide-react';
import { useApp } from '../../store/app';
import { NAV } from './Shell';
import { NodeName } from '../common';
import { latestDelay } from '../../lib/format';
import { LatencyPill } from '../ui';
import { setSimulateTarget } from '../../pages/rulesBridge';

const MAIN_GROUP_HINT = /节点选择|Proxy|PROXY|代理/;

export function CommandPalette() {
  const open = useApp((s) => s.paletteOpen);
  const setOpen = useApp((s) => s.setPalette);
  const go = useApp((s) => s.go);
  const proxies = useApp((s) => s.proxies);
  const settings = useApp((s) => s.settings);
  const [q, setQ] = useState('');

  const mainGroup = useMemo(() => {
    const groups = Object.values(proxies).filter((p) => p.type === 'Selector' && p.name !== 'GLOBAL');
    return groups.find((g) => MAIN_GROUP_HINT.test(g.name)) ?? groups[0];
  }, [proxies]);

  const nodes = useMemo(() => (mainGroup?.all ?? []).map((n) => proxies[n]).filter(Boolean), [mainGroup, proxies]);
  const looksLikeTarget = /[a-z0-9-]+\.[a-z]{2,}|^\d+\.\d+\.\d+\.\d+$/i.test(q.trim());

  const run = (fn: () => void) => {
    fn();
    setOpen(false);
    setQ('');
  };
  const st = useApp.getState;

  const item = 'flex h-9 cursor-pointer items-center gap-2.5 rounded-lg px-2.5 text-[13px] text-fg data-[selected=true]:bg-accent-soft data-[selected=true]:text-accent';
  const heading = '[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:pt-2 [&_[cmdk-group-heading]]:pb-1 [&_[cmdk-group-heading]]:text-[11px] [&_[cmdk-group-heading]]:font-medium [&_[cmdk-group-heading]]:text-subtle';

  return (
    <DialogPrimitive.Root open={open} onOpenChange={setOpen}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/35" />
        <DialogPrimitive.Content className="fixed top-[14vh] left-1/2 z-50 w-[calc(100vw-24px)] max-w-[600px] -translate-x-1/2 overflow-hidden rounded-2xl border border-line bg-elevated shadow-pop focus:outline-none">
          <DialogPrimitive.Title className="sr-only">命令面板</DialogPrimitive.Title>
          <DialogPrimitive.Description className="sr-only">搜索并执行操作</DialogPrimitive.Description>
          <Command loop className={heading}>
            <div className="flex items-center gap-2 border-b border-line px-4">
              <Search className="size-4 text-subtle" />
              <Command.Input value={q} onValueChange={setQ} autoFocus placeholder="输入页面、操作或节点名；输入域名可直接模拟分流" className="h-12 flex-1 bg-transparent text-[14px] outline-none placeholder:text-subtle" />
            </div>
            <Command.List className="max-h-[56vh] overflow-y-auto p-2">
              <Command.Empty className="py-8 text-center text-xs text-muted">没有匹配的结果</Command.Empty>
              {looksLikeTarget && (
                <Command.Group heading="分流模拟">
                  <Command.Item
                    value={`simulate ${q}`}
                    className={item}
                    onSelect={() =>
                      run(() => {
                        setSimulateTarget(q.trim());
                        go('rules');
                      })
                    }
                  >
                    <Route className="size-4 text-muted" />
                    模拟 <span className="font-mono">{q.trim()}</span> 会走哪条规则
                    <ArrowRight className="ml-auto size-3.5 text-subtle" />
                  </Command.Item>
                </Command.Group>
              )}
              <Command.Group heading="跳转">
                {NAV.map((n, i) => (
                  <Command.Item key={n.id} value={`go ${n.label} ${n.id}`} className={item} onSelect={() => run(() => go(n.id))}>
                    <n.icon className="size-4 text-muted" />
                    {n.label}
                    <span className="ml-auto font-mono text-[11px] text-subtle">⌘{i + 1}</span>
                  </Command.Item>
                ))}
              </Command.Group>
              <Command.Group heading="操作">
                {(['rule', 'global', 'direct'] as const).map((m) => (
                  <Command.Item key={m} value={`mode ${m} 切换到${{ rule: '规则', global: '全局', direct: '直连' }[m]}模式`} className={item} onSelect={() => run(() => void st().setMode(m))}>
                    <Network className="size-4 text-muted" />
                    切换到{{ rule: '规则', global: '全局', direct: '直连' }[m]}模式
                    {settings?.mode === m && <span className="ml-auto text-[11px] text-accent">当前</span>}
                  </Command.Item>
                ))}
                <Command.Item value="toggle system proxy 系统代理" className={item} onSelect={() => run(() => void st().patchSettings({ systemProxy: !settings?.systemProxy }))}>
                  <Power className="size-4 text-muted" />
                  {settings?.systemProxy ? '关闭' : '开启'}系统代理
                </Command.Item>
                <Command.Item value="toggle tun 虚拟网卡" className={item} onSelect={() => run(() => void st().patchSettings({ tunEnabled: !settings?.tunEnabled }))}>
                  <Gauge className="size-4 text-muted" />
                  {settings?.tunEnabled ? '关闭' : '开启'}虚拟网卡（TUN）
                </Command.Item>
                {mainGroup && (
                  <Command.Item value="test latency 测速 全部节点" className={item} onSelect={() => run(() => void st().testNodes(nodes.map((n) => n.name)))}>
                    <Zap className="size-4 text-muted" />
                    测试「{mainGroup.name}」全部节点延迟
                  </Command.Item>
                )}
                <Command.Item value="restart core 重启内核" className={item} onSelect={() => run(() => void st().backend?.restartCore())}>
                  <RefreshCw className="size-4 text-muted" />
                  重启内核
                </Command.Item>
              </Command.Group>
              {mainGroup && q.length > 0 && (
                <Command.Group heading={`切换「${mainGroup.name}」`}>
                  {nodes.slice(0, 80).map((n) => (
                    <Command.Item key={n.name} value={`node ${n.name}`} className={item} onSelect={() => run(() => void st().selectProxy(mainGroup.name, n.name))}>
                      <NodeName name={n.name} className="flex-1" />
                      {mainGroup.now === n.name && <span className="text-[11px] text-accent">当前</span>}
                      {n.history && <LatencyPill ms={latestDelay(n.history)} />}
                    </Command.Item>
                  ))}
                </Command.Group>
              )}
            </Command.List>
          </Command>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}
