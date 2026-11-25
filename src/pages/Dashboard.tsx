// 概览：出口状态、实时流量、进程流量、快捷开关、策略组速览

import { useMemo, useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { ArrowDown, ArrowUp, ChevronRight, Link2, Pin, Radar, RefreshCw, Shield, Zap } from 'lucide-react';
import { useApp } from '../store/app';
import { ProxyConnectionPanel } from '../components/ProxyConnection';
import { Badge, Button, Card, CardHeader, cn, Empty, LatencyPill, Progress, Segmented, Tooltip } from '../components/ui';
import { ChainPath, Flag, NodeName, Sparkline, TrafficChart, UnlockBadges } from '../components/common';
import { daysUntil, isBuiltinOutbound, formatBytes, formatRelative, formatSpeed, latestDelay, splitBytes } from '../lib/format';
import { aggregateByProcess } from '../lib/analytics';
import { dialerChain, mainGroup, orderedGroups, PROTOCOL_LABEL, proxyRouteKey, resolveChain, useProxyFocus } from '../lib/proxies';
import { useExitIp } from '../lib/useExitIp';
import type { ProxyMode } from '../lib/types';
import { ExpiryBanner } from '../components/Notices';
import { AccountOnboarding } from '../components/account/onboarding';
import { TrafficBanner } from '../components/account/traffic';
import { IsolationBanner } from '../components/isolation/banner';
import { UpdateBanner } from '../components/AppUpdate';
import { ProtectionSummary } from '../components/ProtectionSummary';

function ExitCard() {
  const proxies = useApp((s) => s.proxies);
  const profiles = useApp((s) => s.profiles);
  const running = useApp((s) => s.status.running);
  const probes = useApp((s) => s.probes);
  const testing = useApp((s) => s.testing);
  const probing = useApp((s) => s.probing);
  const mode = useApp((s) => s.settings?.mode);
  const connectedGroup = useApp((s) => s.connection.phase === 'connected' ? s.connection.group : '');
  const connectedNode = useApp((s) => s.connection.node);
  const { testNodes, probe, go } = useApp.getState();
  const group = connectedGroup.startsWith('__AURA_CLAUDE_') ? proxies[connectedGroup] : mode === 'global' ? proxies.GLOBAL : mode === 'direct' ? proxies.DIRECT : mainGroup(proxies);
  const chain = group ? resolveChain(proxies, group.name) : [];
  const leaf = chain[chain.length - 1];
  const node = leaf ? proxies[leaf] : undefined;
  const dialer = leaf ? dialerChain(proxies, leaf) : [];

  if (!group || !node) {
    const waiting = profiles.length > 0 && Object.keys(proxies).length === 0;
    return (
      <Card className="col-span-12 lg:col-span-5">
        <Empty
          icon={<Radar className="size-5" />}
          title={waiting ? '正在读取节点' : '暂无出口'}
          desc={waiting ? '订阅已导入，节点列表马上显示' : '导入订阅后，这里会显示当前流量走的节点与解锁情况'}
          action={waiting ? undefined : <Button size="sm" variant="primary" onClick={() => go('profiles')}>导入订阅</Button>}
        />
      </Card>
    );
  }
  const delay = latestDelay(node.history);
  return (
    <Card className="col-span-12 flex flex-col lg:col-span-5">
      <CardHeader
        title="当前出口"
        desc={<span className="inline-flex flex-wrap items-center gap-1">经「{group.name}」<ChevronRight className="size-3 shrink-0" />{Math.max(chain.length - 1, 0)} 层解析</span>}
        actions={
          <>
            <Button size="sm" variant="ghost" icon={<Zap className="size-3.5" />} loading={testing.has(leaf)} onClick={() => void testNodes([leaf])}>
              测速
            </Button>
            <Button size="sm" variant="ghost" icon={<Radar className="size-3.5" />} loading={probing.has(leaf)} onClick={() => void probe([leaf])}>
              检测解锁
            </Button>
          </>
        }
      />
      <div className="flex flex-1 flex-col justify-between gap-4 px-4 pb-4">
        <div>
          <div className="flex items-center gap-3">
            <NodeName name={connectedGroup.startsWith('__AURA_CLAUDE_') ? connectedNode : leaf} className="text-[19px] font-semibold tracking-tight" iconClass="size-6" />
            <LatencyPill ms={delay} testing={testing.has(leaf)} />
          </div>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            <Badge>{PROTOCOL_LABEL[node.type] ?? node.type}</Badge>
            {node.udp && <Badge>UDP</Badge>}
            {node['provider-name'] && <Badge tone="accent">{node['provider-name']}</Badge>}
            {dialer.length > 0 && (
              <Badge tone="up">
                <Link2 className="size-3" />
                链式代理
              </Badge>
            )}
          </div>
        </div>
        <LatencyTrend history={node.history} />
        <div className="space-y-2.5 rounded-xl bg-surface-2 p-3">
          <div className="flex items-start gap-2 text-xs">
            <span className="w-10 shrink-0 text-subtle">链路</span>
            <span className="min-w-0 text-muted">
              <ChainPath chain={dialer.length ? [...dialer.slice(-1), leaf] : chain.slice(1)} />
              {dialer.length > 0 && <span className="ml-1 text-subtle">（前置 → 落地）</span>}
            </span>
          </div>
          <ExitIp group={group.name} />
          <div className="flex items-start gap-2 text-xs">
            <span className="w-10 shrink-0 text-subtle">解锁</span>
            {probes[leaf] ? <UnlockBadges results={probes[leaf].results} /> : <span className="text-subtle">{running ? '尚未检测，点击右上角「检测解锁」' : '内核未启动，暂时无法检测解锁'}</span>}
          </div>
        </div>
      </div>
    </Card>
  );
}

/** 出口 IP 随节点、前置链、运行模式和配置版本重新查询。 */
function ExitIp({ group }: { group: string }) {
  const backend = useApp((s) => s.backend);
  const running = useApp((s) => s.status.running);
  const proxies = useApp((s) => s.proxies);
  const configRevision = useApp((s) => s.configRevision);
  const mode = useApp((s) => s.settings?.mode);
  const route = JSON.stringify([proxyRouteKey(proxies, group), configRevision, mode]);
  const { info, loading, refresh } = useExitIp(backend, running, group, route);
  return (
    <div className="flex items-center gap-2 text-xs">
      <span className="w-10 shrink-0 text-subtle">IP</span>
      {info ? (
        <span className="flex min-w-0 items-center gap-1.5 text-muted">
          <Flag code={info.countryCode || null} className="size-3.5" />
          <span className="selectable font-mono text-fg">{info.ip}</span>
          <span className="truncate">
            {[info.city, info.country].filter(Boolean).join(', ')} · {info.asn} {info.org}
          </span>
          {(info.isDatacenter || info.type === 'hosting') && <Badge tone="warn">机房</Badge>}
        </span>
      ) : (
        <span className="text-subtle">{loading ? '查询中…' : running ? '暂无' : '内核未启动'}</span>
      )}
      <button aria-label="刷新出口 IP" onClick={refresh} className="ml-auto rounded p-0.5 text-subtle hover:text-fg">
        <RefreshCw className={cn('size-3', loading && 'spin')} />
      </button>
    </div>
  );
}

/** 出口节点近期延迟趋势 */
function LatencyTrend({ history }: { history: { delay: number }[] }) {
  if (history.length < 2) return null;
  const ok = history.filter((h) => h.delay > 0).map((h) => h.delay);
  const avg = ok.length ? Math.round(ok.reduce((a, b) => a + b, 0) / ok.length) : 0;
  const stable = Math.round((ok.length / history.length) * 100);
  return (
    <div className="flex items-end gap-4">
      <Sparkline values={history.map((h) => h.delay)} className="h-10 min-w-0 flex-1" />
      <div className="num shrink-0 space-y-0.5 text-right font-mono text-[11px] text-subtle">
        <div>
          均值 <span className="text-fg">{avg || '—'}</span> ms
        </div>
        <div>
          稳定 <span className={cn(stable >= 95 ? 'text-good' : stable >= 80 ? 'text-warn' : 'text-bad')}>{stable}%</span>
        </div>
        <div>
          最低 <span className="text-fg">{ok.length ? Math.min(...ok) : '—'}</span> ms
        </div>
      </div>
    </div>
  );
}

function TrafficCard() {
  const traffic = useApp((s) => s.traffic);
  const totals = useApp((s) => s.totals);
  const conns = useApp((s) => s.conns);
  const memory = useApp((s) => s.memory);
  const running = useApp((s) => s.status.running);
  const down = traffic.down[traffic.down.length - 1];
  const up = traffic.up[traffic.up.length - 1];
  const peak = Math.max(...traffic.down);
  const [dv, du] = splitBytes(down);
  const [uv, uu] = splitBytes(up);
  const tcp = conns.filter((c) => c.metadata.network === 'tcp').length;
  return (
    <Card className="col-span-12 flex flex-col overflow-hidden lg:col-span-7">
      <div className="flex flex-wrap items-end gap-x-8 gap-y-2 px-4 pt-3.5">
        <div>
          <div className="flex items-center gap-1 text-xs text-muted">
            <ArrowDown className="size-3.5 text-down" />
            下载
          </div>
          <div className="num font-mono text-[26px] leading-tight font-semibold tracking-tight">
            {dv}
            <span className="ml-1 text-sm font-medium text-muted">{du}/s</span>
          </div>
        </div>
        <div>
          <div className="flex items-center gap-1 text-xs text-muted">
            <ArrowUp className="size-3.5 text-up" />
            上传
          </div>
          <div className="num font-mono text-[26px] leading-tight font-semibold tracking-tight">
            {uv}
            <span className="ml-1 text-sm font-medium text-muted">{uu}/s</span>
          </div>
        </div>
        <div className="ml-auto grid grid-cols-3 gap-5 pb-1 text-xs max-sm:ml-0 max-sm:w-full">
          <Stat label="本次下载" value={formatBytes(totals.down)} />
          <Stat label="连接" value={`${conns.length}`} hint={`TCP ${tcp} · UDP ${conns.length - tcp}`} />
          <Stat label="内核内存" value={memory ? `${(memory / 1048576).toFixed(1)} MB` : running ? '—' : '未启动'} />
        </div>
      </div>
      <div className="relative mt-2 min-h-[132px] flex-1">
        <TrafficChart down={traffic.down} up={traffic.up} />
        <span className="num pointer-events-none absolute top-1 right-3 font-mono text-[10.5px] text-subtle">峰值 {formatSpeed(peak)}</span>
      </div>
    </Card>
  );
}

function Stat({ label, value, hint }: { label: string; value: string; hint?: string }) {
  return (
    <Tooltip content={hint}>
      <div>
        <div className="text-subtle">{label}</div>
        <div className="num mt-0.5 font-mono text-[13px] font-medium text-fg">{value}</div>
      </div>
    </Tooltip>
  );
}

function BindMenu({ process }: { process: string }) {
  const proxies = useApp((s) => s.proxies);
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [open, setOpen] = useState(false);
  const targets = useMemo(() => ['DIRECT', ...orderedGroups(proxies).map((g) => g.name)], [proxies]);
  const bind = async (target: string) => {
    setOpen(false);
    try {
      await backend?.addUserRule(`PROCESS-NAME,${process},${target}`);
      toast('success', `已将 ${process} 绑定到「${target}」，规则已置顶并热重载`);
      void useApp.getState().refreshRules();
      void useApp.getState().backend?.getSettings().then((s) => useApp.setState({ settings: s }));
    } catch (e) {
      toast('error', String(e));
    }
  };
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button className="flex h-6 items-center gap-1 rounded-md px-1.5 text-[11px] text-subtle opacity-0 transition-opacity group-hover:opacity-100 hover:bg-surface-3 hover:text-fg focus:opacity-100 max-md:opacity-100">
          <Pin className="size-3" />
          <span className="max-sm:hidden">绑定出口</span>
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content align="end" sideOffset={4} className="z-50 max-h-72 w-56 overflow-auto rounded-xl border border-line bg-elevated p-1 shadow-pop">
          <div className="px-2 py-1.5 text-[11px] text-subtle">将 {process} 的所有流量固定走：</div>
          {targets.map((t) => (
            <button key={t} onClick={() => void bind(t)} className="flex h-8 w-full items-center rounded-lg px-2 text-left text-[13px] hover:bg-surface-2">
              <NodeName name={t} />
            </button>
          ))}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

function ProcessCard() {
  const conns = useApp((s) => s.conns);
  const stats = useMemo(() => aggregateByProcess(conns).slice(0, 6), [conns]);
  const max = Math.max(...stats.map((s) => s.downloadSpeed + s.uploadSpeed), 1);
  const go = useApp((s) => s.go);
  return (
    <Card className="col-span-12 lg:col-span-7">
      <CardHeader
        title="应用流量"
        desc="按发起进程实时聚合，可将任意应用一键绑定到指定出口"
        actions={<Button size="sm" variant="ghost" onClick={() => go('connections')}>全部连接<ChevronRight className="size-3.5" /></Button>}
      />
      <div className="px-2 pb-2">
        {stats.length === 0 && <Empty title="暂无活动连接" desc="开启系统代理或 TUN 后，经过 AuraClash 的应用会出现在这里" />}
        {stats.map((s) => {
          const target = s.chains[s.chains.length - 1];
          const exit = s.chains[0];
          return (
            <div key={s.process} className="group flex items-center gap-3 rounded-lg px-2 py-2 hover:bg-surface-2">
              <div className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-surface-3 text-[11px] font-semibold text-muted uppercase">{s.process.replace(/[^a-z0-9]/gi, '').slice(0, 2) || '?'}</div>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="truncate text-[13px] font-medium">{s.process}</span>
                  <span className="shrink-0 text-[11px] whitespace-nowrap text-subtle max-sm:hidden">{s.connections} 个连接</span>
                </div>
                <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-[11px] text-subtle">
                  <span className="truncate font-mono">{s.topHost}</span>
                  {target && (
                    <>
                      <span>·</span>
                      <span className="flex min-w-0 shrink items-center gap-1 truncate">
                        <span className="truncate">{target}</span>
                        {exit && exit !== target && (
                          <>
                            <span>→</span>
                            <NodeName name={exit} iconClass="size-3" />
                          </>
                        )}
                      </span>
                    </>
                  )}
                </div>
                <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-surface-3">
                  <div className="h-full rounded-full bg-down transition-[width] duration-700" style={{ width: `${((s.downloadSpeed + s.uploadSpeed) / max) * 100}%` }} />
                </div>
              </div>
              <div className="num w-[84px] shrink-0 text-right font-mono text-xs max-sm:w-[72px] max-sm:text-[11px]">
                <div className="text-down">↓ {formatSpeed(s.downloadSpeed)}</div>
                <div className="text-subtle">共 {formatBytes(s.totalDownload)}</div>
              </div>
              <BindMenu process={s.process} />
            </div>
          );
        })}
      </div>
    </Card>
  );
}

function ControlCard() {
  const settings = useApp((s) => s.settings);
  const profiles = useApp((s) => s.profiles);
  const { setMode, go, backend, toast } = useApp.getState();
  const [updating, setUpdating] = useState(false);
  if (!settings) return null;
  const profile = profiles.find((p) => p.id === settings.activeProfile);
  const ui = profile?.userinfo;
  const used = ui ? ui.upload + ui.download : 0;
  const ratio = ui && ui.total ? used / ui.total : 0;
  const days = ui ? daysUntil(ui.expire) : null;

  return (
    <Card className="col-span-12 flex flex-col lg:col-span-5">
      <CardHeader title="控制中心" actions={<Button size="xs" variant="ghost" icon={<Shield className="size-3.5" />} onClick={() => go('safety')}>安全工具</Button>} />
      <div className="space-y-1 px-4">
        <div className="flex items-center justify-between py-1.5">
          <span className="text-[13px]">代理模式</span>
          <Segmented value={settings.mode} onChange={(m: ProxyMode) => void setMode(m)} options={[{ value: 'rule', label: '规则' }, { value: 'global', label: '全局' }, { value: 'direct', label: '直连' }]} />
        </div>
        <GroupQuickList />
      </div>
      <div className="mt-auto border-t border-line px-4 py-3">
        {profile ? (
          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2">
              <button onClick={() => go('profiles')} className="min-w-0 truncate text-left text-[13px] font-medium hover:text-accent">
                {profile.name}
              </button>
              <Button
                size="xs"
                variant="ghost"
                loading={updating}
                onClick={async () => {
                  setUpdating(true);
                  try {
                    await backend?.updateProfile(profile.id);
                    toast('success', '订阅已更新');
                    void useApp.getState().refreshProxies();
                  } catch (e) {
                    toast('error', String(e));
                  } finally {
                    setUpdating(false);
                  }
                }}
              >
                更新
              </Button>
            </div>
            {ui && ui.total > 0 && <Progress value={ratio} tone={ratio > 0.9 ? 'bad' : ratio > 0.7 ? 'warn' : 'accent'} />}
            <div className="flex justify-between text-[11px] text-subtle">
              <span>{ui && ui.total > 0 ? `已用 ${formatBytes(used)} / ${formatBytes(ui.total)}` : `${profile.nodeCount} 个节点`}</span>
              <span>{days !== null ? (days >= 0 ? `${days} 天后到期` : '已到期') : `更新于 ${formatRelative(profile.updatedAt)}`}</span>
            </div>
          </div>
        ) : (
          <Button size="sm" variant="soft" className="w-full" onClick={() => go('profiles')}>
            导入第一个订阅
          </Button>
        )}
      </div>
    </Card>
  );
}

function GroupQuickList() {
  const proxies = useApp((s) => s.proxies);
  const testing = useApp((s) => s.testing);
  const go = useApp((s) => s.go);
  const focus = useProxyFocus((s) => s.set);
  const groups = orderedGroups(proxies).filter((g) => g.type === 'Selector').slice(0, 6);
  if (groups.length === 0) return null;
  return (
    <div className="pt-2">
      <div className="pb-1 text-[11px] text-subtle">策略组</div>
      {groups.map((g) => {
        const chain = resolveChain(proxies, g.name);
        const leaf = chain[chain.length - 1];
        return (
          <button
            key={g.name}
            onClick={() => {
              focus(g.name);
              go('proxies');
            }}
            className="-mx-2 flex h-9 w-[calc(100%+16px)] items-center gap-2 rounded-lg px-2 text-left hover:bg-surface-2"
          >
            <NodeName name={g.name} className="w-28 shrink-0 text-xs text-muted" iconClass="size-3.5" />
            <ChevronRight className="size-3 shrink-0 text-subtle" />
            <NodeName name={leaf ?? '—'} className="min-w-0 flex-1 text-[13px]" iconClass="size-3.5" />
            {leaf && proxies[leaf]?.history && !isBuiltinOutbound(proxies[leaf].type) && <LatencyPill ms={latestDelay(proxies[leaf].history)} testing={testing.has(leaf)} />}
          </button>
        );
      })}
    </div>
  );
}


export function Dashboard() {
  return (
    <div className="grid grid-cols-12 gap-4">
      <UpdateBanner className="col-span-12" />
      <ExpiryBanner className="col-span-12" />
      <IsolationBanner className="col-span-12" />
      <TrafficBanner className="col-span-12" />
      <AccountOnboarding className="col-span-12" />
      <ProxyConnectionPanel />
      <ProtectionSummary />
      <ExitCard />
      <TrafficCard />
      <ProcessCard />
      <ControlCard />
    </div>
  );
}
