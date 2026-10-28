// 代理页附加视图：代理集合（proxy-providers）与链式代理构建器

import { useEffect, useMemo, useState } from 'react';
import { ArrowDown, ArrowUp, HeartPulse, Link2, Plus, RefreshCw, Trash2, X } from 'lucide-react';
import { useApp } from '../store/app';
import { Badge, Button, Card, cn, Dialog, Empty, Field, IconButton, Input, LatencyPill, Progress } from '../components/ui';
import { NodeName } from '../components/common';
import { daysUntil, formatBytes, formatRelative, latestDelay } from '../lib/format';
import { isGroup } from '../lib/proxies';
import type { ProviderInfo } from '../lib/types';

export function ProvidersView() {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [list, setList] = useState<ProviderInfo[] | null>(null);
  const [busy, setBusy] = useState<Record<string, string>>({});
  const [open, setOpen] = useState<string | null>(null);

  const load = async () => {
    try {
      setList(await backend!.proxyProviders());
    } catch (e) {
      setList([]);
      toast('error', String(e));
    }
  };
  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backend]);

  const act = async (name: string, kind: 'update' | 'check') => {
    setBusy((b) => ({ ...b, [name]: kind }));
    try {
      if (kind === 'update') await backend!.updateProvider('proxies', name);
      else await backend!.healthcheckProvider(name);
      toast('success', `${name}：${kind === 'update' ? '已更新' : '健康检查完成'}`);
      await load();
      void useApp.getState().refreshProxies();
    } catch (e) {
      toast('error', `${name}：${e}`);
    } finally {
      setBusy((b) => {
        const n = { ...b };
        delete n[name];
        return n;
      });
    }
  };

  if (list === null) return <div className="h-40 rounded-xl shimmer" />;
  if (list.length === 0)
    return (
      <Card>
        <Empty title="当前配置没有代理集合" desc="代理集合（proxy-providers）由订阅配置定义，可单独更新与健康检查" />
      </Card>
    );
  return (
    <div className="space-y-3">
      <div className="flex justify-end">
        <Button size="sm" icon={<RefreshCw className="size-3.5" />} onClick={() => list.forEach((p) => void act(p.name, 'update'))}>
          全部更新
        </Button>
      </div>
      {list.map((p) => {
        const sub = p.subscriptionInfo;
        const used = sub ? sub.Upload + sub.Download : 0;
        const nodes = p.proxies ?? [];
        return (
          <Card key={p.name} className="p-4">
            <div className="flex flex-wrap items-center gap-2">
              <button onClick={() => setOpen(open === p.name ? null : p.name)} className="text-[14px] font-semibold hover:text-accent">
                {p.name}
              </button>
              <Badge>{p.vehicleType}</Badge>
              <Badge tone="accent">{nodes.length} 个节点</Badge>
              <span className="text-xs text-subtle">更新于 {p.updatedAt ? formatRelative(Date.parse(p.updatedAt) / 1000) : '未知'}</span>
              <div className="ml-auto flex gap-1">
                <Button size="sm" variant="ghost" icon={<HeartPulse className="size-3.5" />} loading={busy[p.name] === 'check'} onClick={() => void act(p.name, 'check')}>
                  健康检查
                </Button>
                {p.vehicleType !== 'File' && (
                  <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3.5" />} loading={busy[p.name] === 'update'} onClick={() => void act(p.name, 'update')}>
                    更新
                  </Button>
                )}
              </div>
            </div>
            {sub && sub.Total > 0 && (
              <div className="mt-3 space-y-1">
                <Progress value={used / sub.Total} />
                <div className="flex justify-between text-[11px] text-subtle">
                  <span>
                    已用 {formatBytes(used)} / {formatBytes(sub.Total)}
                  </span>
                  <span>{sub.Expire ? `${daysUntil(sub.Expire)} 天后到期` : '长期有效'}</span>
                </div>
              </div>
            )}
            {open === p.name && (
              <div className="mt-3 grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-1.5 border-t border-line pt-3">
                {nodes.map((n) => (
                  <div key={n.name} className="flex items-center gap-2 rounded-lg bg-surface-2 px-2.5 py-1.5">
                    <NodeName name={n.name} className="min-w-0 flex-1 text-xs" iconClass="size-3.5" />
                    <LatencyPill ms={latestDelay(n.history)} />
                  </div>
                ))}
              </div>
            )}
          </Card>
        );
      })}
    </div>
  );
}

export function ChainDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (v: boolean) => void }) {
  const proxies = useApp((s) => s.proxies);
  const chains = useApp((s) => s.settings?.chains ?? []);
  const { backend, toast, patchSettings, selectProxy, refreshProxies } = useApp.getState();
  const [name, setName] = useState('🔗 自定义链路');
  const [chain, setChain] = useState<string[]>([]);
  const [q, setQ] = useState('');
  const [saving, setSaving] = useState(false);
  // 第一跳可以是策略组；之后的每一跳必须是具体节点（会被复制并注入 dialer-proxy）
  const candidates = useMemo(
    () =>
      Object.values(proxies).filter(
        (p) =>
          !['Direct', 'Reject', 'RejectDrop', 'Compatible', 'Pass'].includes(p.type) &&
          p.name !== 'GLOBAL' &&
          !p.name.includes(' › ') &&
          !chains.some((c) => c.name === p.name) &&
          (chain.length === 0 || !isGroup(p)) &&
          (!q || p.name.toLowerCase().includes(q.toLowerCase())),
      ),
    [proxies, q, chain.length, chains],
  );
  const existing = chains.find((c) => c.name === name);
  useEffect(() => {
    if (open && existing) setChain(existing.proxies);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const move = (i: number, d: -1 | 1) => {
    const n = [...chain];
    [n[i], n[i + d]] = [n[i + d], n[i]];
    setChain(n);
  };
  const save = async (use: boolean) => {
    setSaving(true);
    try {
      await backend!.setRelayChain(name, chain);
      await refreshProxies();
      if (use) {
        await patchSettings({ mode: 'global' });
        await selectProxy('GLOBAL', name);
      }
      toast('success', use ? '链路已生效（全局模式）' : '链路已保存，可在任意策略组或规则中引用');
      onOpenChange(false);
    } catch (e) {
      toast('error', String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      wide
      title="链式代理"
      desc="流量依次经过：本机 → 第 1 跳 → … → 最后一跳 → 目标网站。AuraClash 会为每一跳生成带 dialer-proxy 的节点副本，并创建同名策略组，切换订阅后依然有效"
      footer={
        <>
          {existing && (
            <Button variant="danger" icon={<Trash2 className="size-3.5" />} onClick={() => void backend!.setRelayChain(name, []).then(() => { void refreshProxies(); onOpenChange(false); })}>
              删除链路
            </Button>
          )}
          <Button loading={saving} disabled={chain.length < 2} onClick={() => void save(false)}>
            仅保存
          </Button>
          <Button variant="primary" loading={saving} disabled={chain.length < 2} icon={<Link2 className="size-3.5" />} onClick={() => void save(true)}>
            保存并以全局模式使用
          </Button>
        </>
      }
    >
      <div className="grid grid-cols-2 gap-4 max-md:grid-cols-1">
        <div className="space-y-2">
          <Field label="链路名称">
            <Input value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <div className="text-xs font-medium text-muted">链路顺序（{chain.length} 跳）</div>
          <div className="min-h-40 space-y-1 rounded-xl border border-line p-2">
            {chain.length === 0 && <div className="py-10 text-center text-xs text-subtle">从右侧点击节点加入链路</div>}
            {chain.map((n, i) => (
              <div key={`${n}-${i}`} className="flex items-center gap-2 rounded-lg bg-surface-2 py-1 pr-1 pl-2">
                <span className="num w-4 font-mono text-[11px] text-subtle">{i + 1}</span>
                <NodeName name={n} className="min-w-0 flex-1 text-xs" iconClass="size-3.5" />
                <IconButton label="上移" className="size-6" disabled={i === 0} onClick={() => move(i, -1)}>
                  <ArrowUp className="size-3" />
                </IconButton>
                <IconButton label="下移" className="size-6" disabled={i === chain.length - 1} onClick={() => move(i, 1)}>
                  <ArrowDown className="size-3" />
                </IconButton>
                <IconButton label="移除" className="size-6 hover:text-bad" onClick={() => setChain(chain.filter((_, j) => j !== i))}>
                  <X className="size-3" />
                </IconButton>
              </div>
            ))}
          </div>
          <p className="text-[11px] text-subtle">第一跳可选策略组（如「节点选择」），之后每一跳须为订阅中的具体节点；落地家宽一般放在最后一跳</p>
        </div>
        <div className="space-y-2">
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="搜索节点或策略组" />
          <div className="h-80 space-y-0.5 overflow-auto rounded-xl border border-line p-1.5">
            {candidates.map((p) => (
              <button key={p.name} onClick={() => setChain([...chain, p.name])} className={cn('flex h-8 w-full items-center gap-2 rounded-lg px-2 text-left text-xs hover:bg-surface-2')}>
                <Plus className="size-3 shrink-0 text-subtle" />
                <NodeName name={p.name} className="min-w-0 flex-1" iconClass="size-3.5" />
                {isGroup(p) && <Badge>组</Badge>}
              </button>
            ))}
          </div>
        </div>
      </div>
    </Dialog>
  );
}
