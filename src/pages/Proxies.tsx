// 代理：策略组列表 + 节点卡片矩阵（延迟迷你图、协议、来源、链式前置、解锁徽章）

import { useEffect, useMemo, useState } from 'react';
import { ArrowDownWideNarrow, Check, Crosshair, LayoutGrid, Link2, List, Pin, Radar, Search, Zap } from 'lucide-react';
import { ChainDialog, ProvidersView } from './ProxyExtras';
import { useApp } from '../store/app';
import { Badge, Button, Card, cn, Empty, IconButton, Input, LatencyPill, PageHeader, Segmented, Tooltip } from '../components/ui';
import { ChainPath, Flag, NodeName, Sparkline, UnlockBadges } from '../components/common';
import { isBuiltinOutbound, latestDelay } from '../lib/format';
import { detectRegion } from '../lib/region';
import { dialerChain, GROUP_TYPE_LABEL, isGroup, orderedGroups, PROTOCOL_LABEL, resolveChain, useProxyFocus } from '../lib/proxies';
import type { ProxyItem } from '../lib/types';

type Sort = 'default' | 'latency' | 'name';

const PIN_KEY = 'aura.pins.v1';
function loadPins(): Record<string, string[]> {
  try {
    return JSON.parse(localStorage.getItem(PIN_KEY) ?? '{}');
  } catch {
    return {};
  }
}

/** 策略组图标：配置中的 icon 字段（URL 或 data URI），没有时退回国旗/Emoji */
function GroupName({ group, className, iconClass }: { group: ProxyItem; className?: string; iconClass?: string }) {
  if (group.icon && /^(https?:|data:image)/.test(group.icon)) {
    return (
      <span className={cn('inline-flex min-w-0 items-center gap-1.5', className)}>
        <img src={group.icon} alt="" className={cn('size-4 shrink-0 rounded object-contain', iconClass)} />
        <span className="truncate">{group.name}</span>
      </span>
    );
  }
  return <NodeName name={group.name} className={className} iconClass={iconClass} />;
}

function GroupList({ groups, active, onPick }: { groups: ProxyItem[]; active: string; onPick: (n: string) => void }) {
  const proxies = useApp((s) => s.proxies);
  return (
    <div className="space-y-0.5 max-lg:flex max-lg:gap-1.5 max-lg:space-y-0 max-lg:overflow-x-auto max-lg:pb-1">
      {groups.map((g) => {
        const chain = resolveChain(proxies, g.name);
        const leaf = chain[chain.length - 1];
        const on = g.name === active;
        return (
          <button
            key={g.name}
            onClick={() => onPick(g.name)}
            className={cn(
              'flex w-full flex-col rounded-lg px-3 py-2 text-left transition-colors max-lg:w-auto max-lg:shrink-0 max-lg:border max-lg:border-line',
              on ? 'bg-accent-soft' : 'hover:bg-surface-2',
            )}
          >
            <GroupName group={g} className={cn('text-[13px]', on ? 'font-medium text-accent' : 'text-fg')} />
            <span className="mt-0.5 flex min-w-0 items-center gap-1 text-[11px] text-subtle max-lg:hidden">
              <span className="shrink-0">{GROUP_TYPE_LABEL[g.type] ?? g.type}</span>
              <span>·</span>
              <NodeName name={leaf ?? ''} iconClass="size-3" className="min-w-0" />
            </span>
          </button>
        );
      })}
    </div>
  );
}

function PinButton({ pinned, onPin }: { pinned: boolean; onPin: () => void }) {
  return (
    <button
      aria-label={pinned ? '取消置顶' : '置顶'}
      onClick={(e) => {
        e.stopPropagation();
        onPin();
      }}
      className={cn('shrink-0 rounded p-0.5 transition-opacity hover:bg-surface-3', pinned ? 'text-accent' : 'text-subtle opacity-0 group-hover:opacity-100 focus:opacity-100 max-md:opacity-60')}
    >
      <Pin className={cn('size-3', pinned && 'fill-current')} />
    </button>
  );
}

/** 近期测速的稳定性（非超时占比）与平均延迟 */
function Stability({ history }: { history: { delay: number }[] }) {
  if (history.length === 0) return <span className="text-[11px] text-subtle">暂无测速记录</span>;
  const ok = history.filter((h) => h.delay > 0);
  const ratio = ok.length / history.length;
  const avg = ok.length ? Math.round(ok.reduce((a, h) => a + h.delay, 0) / ok.length) : 0;
  return (
    <span className="num flex items-center gap-2 text-[11px] text-subtle">
      <span className={cn(ratio >= 0.95 ? 'text-good' : ratio >= 0.8 ? 'text-warn' : 'text-bad')}>稳定 {Math.round(ratio * 100)}%</span>
      {avg > 0 && <span>均值 {avg} ms</span>}
    </span>
  );
}

function NodeCard({ node, group, selected, compact, pinned, onPin }: { node: ProxyItem; group: ProxyItem; selected: boolean; compact: boolean; pinned: boolean; onPin: () => void }) {
  const proxies = useApp((s) => s.proxies);
  const testing = useApp((s) => s.testing.has(node.name));
  const probe = useApp((s) => s.probes[node.name]);
  const probing = useApp((s) => s.probing.has(node.name));
  const { selectProxy, testNodes } = useApp.getState();
  const sub = isGroup(node);
  const leafChain = sub ? resolveChain(proxies, node.name) : [node.name];
  const leaf = proxies[leafChain[leafChain.length - 1]] ?? node;
  const delay = latestDelay(leaf.history);
  const dialer = dialerChain(proxies, leaf.name);
  const canSelect = group.type === 'Selector';

  if (compact) {
    return (
      <div
        role="button"
        data-node={node.name}
        onClick={() => canSelect && void selectProxy(group.name, node.name)}
        className={cn('group flex h-10 items-center gap-3 rounded-lg px-3 transition-colors', canSelect && 'cursor-pointer', selected ? 'bg-accent-soft' : 'hover:bg-surface-2')}
      >
        <span className={cn('flex size-4 shrink-0 items-center justify-center', selected ? 'text-accent' : 'text-transparent')}>
          <Check className="size-3.5" />
        </span>
        <NodeName name={node.name} className={cn('min-w-0 flex-1 text-[13px]', selected && 'font-medium')} />
        <PinButton pinned={pinned} onPin={onPin} />
        {dialer.length > 0 && <Badge tone="up"><Link2 className="size-3" />链式</Badge>}
        <span className="w-16 text-right text-[11px] text-subtle max-sm:hidden">{sub ? GROUP_TYPE_LABEL[node.type] : (PROTOCOL_LABEL[node.type] ?? node.type)}</span>
        <Sparkline values={leaf.history.map((h) => h.delay)} className="h-4 w-14 max-sm:hidden" />
        <button onClick={(e) => { e.stopPropagation(); void testNodes([leaf.name]); }} className="rounded-md">
          {isBuiltinOutbound(leaf.type) ? <Badge>内置</Badge> : <LatencyPill ms={delay} testing={testing} />}
        </button>
      </div>
    );
  }

  return (
    <div
      role="button"
      data-node={node.name}
      tabIndex={0}
      onKeyDown={(e) => e.key === 'Enter' && canSelect && void selectProxy(group.name, node.name)}
      onClick={() => canSelect && void selectProxy(group.name, node.name)}
      className={cn(
        'group relative flex flex-col gap-2.5 rounded-xl border p-3 shadow-card transition-all duration-150',
        sub ? 'bg-surface-2 shadow-[0_4px_0_-1px_var(--surface),0_4px_0_0_var(--border)]' : 'bg-surface',
        canSelect && 'cursor-pointer',
        selected ? 'border-accent ring-2 ring-accent/15' : 'border-line hover:border-line-strong',
      )}
    >
      <div className="flex items-start justify-between gap-2">
        <span className="flex min-w-0 items-center gap-1">
          <NodeName name={node.name} className="min-w-0 text-[13px] font-medium" />
          <PinButton pinned={pinned} onPin={onPin} />
        </span>
        <button
          onClick={(e) => {
            e.stopPropagation();
            void testNodes([leaf.name]);
          }}
          className="-m-0.5 rounded-md p-0.5"
          aria-label="测速"
        >
          {isBuiltinOutbound(leaf.type) ? <Badge>内置</Badge> : <LatencyPill ms={delay} testing={testing} />}
        </button>
      </div>
      <div className="flex flex-wrap items-center gap-1">
        {sub ? (
          <>
            <Badge tone="accent">{GROUP_TYPE_LABEL[node.type] ?? node.type}</Badge>
            <span className="flex min-w-0 items-center gap-1 text-[11px] text-subtle">
              当前 <NodeName name={leaf.name} iconClass="size-3" />
            </span>
          </>
        ) : (
          <>
            <Badge>{PROTOCOL_LABEL[node.type] ?? node.type}</Badge>
            {node['provider-name'] && node['provider-name'] !== 'default' && <Badge>{node['provider-name']}</Badge>}
            {node.udp === false && <Badge tone="warn">无 UDP</Badge>}
          </>
        )}
        {dialer.length > 0 && (
          <Tooltip content={<span>前置：{dialer.join(' → ')}</span>}>
            <span>
              <Badge tone="up">
                <Link2 className="size-3" />
                前置 {dialer[dialer.length - 1].replace(/^\S+\s/, '').slice(0, 10)}
              </Badge>
            </span>
          </Tooltip>
        )}
      </div>
      <div className="flex min-h-[18px] items-end justify-between gap-2 border-t border-line pt-2">
        <div className="min-w-0 flex-1">
          {probing ? (
            <span className="flex items-center gap-1 text-[11px] text-subtle"><Radar className="size-3 spin" />检测中</span>
          ) : probe ? (
            <UnlockBadges results={probe.results} compact max={4} />
          ) : sub ? (
            <span className="text-[11px] text-subtle">{node.all?.length ?? 0} 个成员</span>
          ) : (
            <Stability history={leaf.history} />
          )}
        </div>
        <Sparkline values={leaf.history.map((h) => h.delay)} className="h-[18px] w-16 shrink-0" />
      </div>
    </div>
  );
}

export function Proxies() {
  const proxies = useApp((s) => s.proxies);
  const mode = useApp((s) => s.settings?.mode);
  const probing = useApp((s) => s.probing);
  const { testNodes, probe, refreshProxies } = useApp.getState();
  const focus = useProxyFocus();
  const groups = useMemo(() => orderedGroups(proxies, mode === 'global'), [proxies, mode]);
  const [active, setActive] = useState(focus.group || '');
  const [q, setQ] = useState('');
  const [sort, setSort] = useState<Sort>('default');
  const [view, setView] = useState<'grid' | 'list'>(() => (window.innerWidth < 768 ? 'list' : 'grid'));
  const [region, setRegion] = useState<string>('');
  const [tab, setTab] = useState<'groups' | 'providers'>('groups');
  const [pins, setPins] = useState(loadPins);
  const [chainOpen, setChainOpen] = useState(false);

  useEffect(() => {
    void refreshProxies();
    const t = setInterval(() => void refreshProxies(), 15000);
    return () => clearInterval(t);
  }, [refreshProxies]);

  useEffect(() => {
    if (focus.group) {
      setActive(focus.group);
      focus.set('');
    }
  }, [focus]);

  const group = proxies[active] ?? (mode === 'global' ? proxies.GLOBAL : groups[0]);
  const members = useMemo(() => (group?.all ?? []).map((n) => proxies[n]).filter(Boolean), [group, proxies]);
  const regions = useMemo(() => {
    const m = new Map<string, number>();
    members.forEach((n) => {
      const r = detectRegion(n.name);
      if (r && !isGroup(n)) m.set(r, (m.get(r) ?? 0) + 1);
    });
    return [...m.entries()].sort((a, b) => b[1] - a[1]);
  }, [members]);

  const shown = useMemo(() => {
    let list = members;
    if (q) {
      const k = q.toLowerCase();
      list = list.filter((n) => n.name.toLowerCase().includes(k) || n.type.toLowerCase().includes(k));
    }
    if (region) list = list.filter((n) => detectRegion(n.name) === region);
    if (sort === 'latency') {
      const d = (n: ProxyItem) => latestDelay(n.history) || 99999;
      list = [...list].sort((a, b) => d(a) - d(b));
    } else if (sort === 'name') list = [...list].sort((a, b) => a.name.localeCompare(b.name, 'zh'));
    const pinned = new Set(pins[group?.name ?? ''] ?? []);
    if (pinned.size) list = [...list.filter((n) => pinned.has(n.name)), ...list.filter((n) => !pinned.has(n.name))];
    return list;
  }, [members, q, region, sort, pins, group]);

  const togglePin = (node: string) => {
    if (!group) return;
    const cur = new Set(pins[group.name] ?? []);
    if (cur.has(node)) cur.delete(node);
    else cur.add(node);
    const next = { ...pins, [group.name]: [...cur] };
    setPins(next);
    try {
      localStorage.setItem(PIN_KEY, JSON.stringify(next));
    } catch {
      // 存储不可用
    }
  };
  const locate = () => {
    if (!group?.now) return;
    setQ('');
    setRegion('');
    requestAnimationFrame(() => {
      const el = document.querySelector(`[data-node="${CSS.escape(group.now!)}"]`);
      el?.scrollIntoView({ behavior: 'smooth', block: 'center' });
      el?.animate([{ boxShadow: '0 0 0 3px var(--accent)' }, { boxShadow: '0 0 0 0 transparent' }], { duration: 1200 });
    });
  };

  if (!group) {
    return (
      <>
        <PageHeader title="代理" />
        <Card>
          <Empty icon={<Zap className="size-5" />} title="还没有策略组" desc="导入订阅或使用 AuraSub 聚合生成配置后即可在这里切换节点" action={<Button variant="primary" size="sm" onClick={() => useApp.getState().go('profiles')}>前往订阅</Button>} />
        </Card>
      </>
    );
  }

  const chain = resolveChain(proxies, group.name);
  const leaf = chain[chain.length - 1];
  const dialer = leaf ? dialerChain(proxies, leaf) : [];
  const testable = members.filter((n) => !isGroup(n) && n.type !== 'Direct' && n.type !== 'Reject').map((n) => n.name);
  const groupProbing = testable.some((n) => probing.has(n));

  return (
    <div className="flex gap-5 max-lg:flex-col">
      <aside className="w-56 shrink-0 max-lg:w-full">
        <div className="sticky top-0">
          <Segmented
            size="sm"
            className="mb-3 w-full [&>button]:flex-1 [&>button]:justify-center"
            value={tab}
            onChange={setTab}
            options={[
              { value: 'groups', label: `策略组 · ${groups.length}` },
              { value: 'providers', label: '代理集合' },
            ]}
          />
          {tab === 'groups' && <GroupList groups={groups} active={group.name} onPick={setActive} />}
        </div>
      </aside>
      {tab === 'providers' ? (
        <section className="min-w-0 flex-1">
          <ProvidersView />
        </section>
      ) : (
      <section className="min-w-0 flex-1">
        <div className="mb-4 flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <h1 className="flex items-center gap-2 text-lg font-semibold tracking-tight">
              <GroupName group={group} iconClass="size-5" />
              <Badge>{GROUP_TYPE_LABEL[group.type] ?? group.type}</Badge>
            </h1>
            <div className="mt-1 flex min-w-0 items-center gap-1.5 text-xs text-muted">
              <span className="shrink-0">当前链路</span>
              <ChainPath chain={dialer.length ? [...dialer, ...chain.slice(1)] : chain.slice(1)} />
              {dialer.length > 0 && <Badge tone="up">dialer-proxy</Badge>}
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <IconButton label="定位当前节点" onClick={locate}>
              <Crosshair className="size-4" />
            </IconButton>
            <Button size="sm" icon={<Link2 className="size-3.5" />} onClick={() => setChainOpen(true)}>
              链式代理
            </Button>
            <Button size="sm" icon={<Radar className="size-3.5" />} loading={groupProbing} onClick={() => void probe(testable)}>
              解锁检测
            </Button>
            <Button size="sm" variant="primary" icon={<Zap className="size-3.5" />} onClick={() => void testNodes(testable)}>
              全部测速
            </Button>
          </div>
        </div>

        <div className="mb-3 flex flex-wrap items-center gap-2">
          <Input icon={<Search className="size-3.5" />} value={q} onChange={(e) => setQ(e.target.value)} placeholder={`在 ${members.length} 个成员中搜索`} className="w-56 max-sm:w-full" />
          <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto">
            <button onClick={() => setRegion('')} className={cn('h-7 shrink-0 rounded-md px-2 text-xs', !region ? 'bg-surface-3 text-fg' : 'text-muted hover:text-fg')}>
              全部
            </button>
            {regions.map(([r, n]) => (
              <button key={r} onClick={() => setRegion(region === r ? '' : r)} className={cn('flex h-7 shrink-0 items-center gap-1 rounded-md px-2 text-xs', region === r ? 'bg-surface-3 text-fg' : 'text-muted hover:text-fg')}>
                <Flag code={r} className="size-3.5" />
                <span className="uppercase">{r}</span>
                <span className="text-subtle">{n}</span>
              </button>
            ))}
          </div>
          <Segmented size="sm" value={sort} onChange={setSort} options={[{ value: 'default', label: '默认' }, { value: 'latency', label: <><ArrowDownWideNarrow className="size-3" />延迟</> }, { value: 'name', label: '名称' }]} />
          <Segmented size="sm" value={view} onChange={setView} options={[{ value: 'grid', label: <LayoutGrid className="size-3.5" /> }, { value: 'list', label: <List className="size-3.5" /> }]} />
        </div>

        {shown.length === 0 ? (
          <Card>
            <Empty title="没有匹配的节点" />
          </Card>
        ) : (
          <div className="space-y-5">
            {[
              { title: '策略组', items: shown.filter((n) => isGroup(n)) },
              { title: '节点', items: shown.filter((n) => !isGroup(n)) },
            ]
              .filter((sec) => sec.items.length > 0)
              .map((sec, _i, arr) => (
                <section key={sec.title}>
                  {arr.length > 1 && (
                    <h2 className="mb-2 text-xs font-medium text-subtle">
                      {sec.title} · {sec.items.length}
                    </h2>
                  )}
                  {view === 'grid' ? (
                    <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-3">
                      {sec.items.map((n) => (
                        <NodeCard key={n.name} node={n} group={group} selected={group.now === n.name} compact={false} pinned={(pins[group.name] ?? []).includes(n.name)} onPin={() => togglePin(n.name)} />
                      ))}
                    </div>
                  ) : (
                    <Card className="p-1.5">
                      {sec.items.map((n) => (
                        <NodeCard key={n.name} node={n} group={group} selected={group.now === n.name} compact pinned={(pins[group.name] ?? []).includes(n.name)} onPin={() => togglePin(n.name)} />
                      ))}
                    </Card>
                  )}
                </section>
              ))}
          </div>
        )}
        {group.type !== 'Selector' && <p className="mt-3 text-xs text-subtle">「{GROUP_TYPE_LABEL[group.type] ?? group.type}」类型的策略组由内核自动选择节点，无法手动切换。</p>}
      </section>
      )}
      <ChainDialog open={chainOpen} onOpenChange={setChainOpen} />
    </div>
  );
}
