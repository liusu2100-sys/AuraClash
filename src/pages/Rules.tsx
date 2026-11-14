// 规则与覆写：分流模拟器、我的规则、覆写模块、当前生效规则（含来源与命中统计）

import { useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, ArrowUp, Blocks, CircleDot, FlaskConical, Plus, RefreshCw, Route, Search, Trash2 } from 'lucide-react';
import { formatRelative } from '../lib/format';
import { useApp } from '../store/app';
import { Badge, Button, Card, CardHeader, cn, Empty, IconButton, Input, PageHeader, Segmented, Switch } from '../components/ui';
import { ChainPath } from '../components/common';
import { useSimulateTarget } from './rulesBridge';
import type { MixinInfo, ProviderInfo, SimulateResult } from '../lib/types';

function Simulator() {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const bridge = useSimulateTarget();
  const [target, setTarget] = useState(bridge.target || 'https://claude.ai/chats');
  const [process, setProcess] = useState(bridge.process);
  const [network, setNetwork] = useState<'tcp' | 'udp'>('tcp');
  const [resolve, setResolve] = useState(false);
  const [res, setRes] = useState<SimulateResult | null>(null);
  const [busy, setBusy] = useState(false);

  const run = async (t = target, p = process) => {
    if (!backend || !t.trim()) return;
    setBusy(true);
    try {
      setRes(await backend.simulate(t, { network, process: p || undefined, resolve }));
    } catch (e) {
      toast('error', `模拟失败：${e}`);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    if (bridge.nonce > 0 && bridge.target) {
      setTarget(bridge.target);
      setProcess(bridge.process);
      void run(bridge.target, bridge.process);
    }
    // 仅在外部跳转时触发
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bridge.nonce]);

  return (
    <Card className="col-span-12 xl:col-span-7">
      <CardHeader icon={<FlaskConical className="size-4" />} title="分流模拟器" desc="输入网址、域名或 IP，在内核中复现规则匹配过程（不产生真实连接，不计入命中统计）" />
      <div className="space-y-3 px-4 pb-4">
        <form
          className="flex gap-2 max-sm:flex-col"
          onSubmit={(e) => {
            e.preventDefault();
            void run();
          }}
        >
          <Input value={target} onChange={(e) => setTarget(e.target.value)} placeholder="https://example.com 或 1.1.1.1" className="flex-1 font-mono text-xs" />
          <Input value={process} onChange={(e) => setProcess(e.target.value)} placeholder="进程名（可选）" className="w-36 max-sm:w-full" />
          <Button type="submit" variant="primary" loading={busy} icon={<Route className="size-4" />}>
            模拟
          </Button>
        </form>
        <div className="flex flex-wrap items-center gap-4 text-xs text-muted">
          <Segmented size="sm" value={network} onChange={setNetwork} options={[{ value: 'tcp', label: 'TCP' }, { value: 'udp', label: 'UDP' }]} />
          <label className="flex items-center gap-2">
            <Switch checked={resolve} onChange={setResolve} />
            遇到 IP 规则时真实解析域名
          </label>
        </div>
        {res && (
          <div className="rounded-xl border border-line bg-surface-2 p-3">
            <ol className="relative space-y-3 border-l border-line-strong pl-5">
              {res.steps.map((s, i) => (
                <li key={i} className="relative">
                  <span className={cn('absolute top-1 -left-[25px] flex size-2.5 rounded-full ring-4 ring-surface-2', s.kind === 'outbound' ? 'bg-good' : s.kind === 'rule' ? 'bg-accent' : 'bg-subtle')} />
                  <div className="text-[12.5px] font-medium">{s.title}</div>
                  <div className="mt-0.5 font-mono text-[11.5px] break-all text-muted">{s.detail}</div>
                </li>
              ))}
            </ol>
            <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-line pt-3 text-xs">
              <span className="text-subtle">出口</span>
              <ChainPath chain={[...(res.dialer ?? []).slice(-1), ...res.chain.slice(-1)]} />
              {res.dialer && res.dialer.length > 0 && <Badge tone="up">链式</Badge>}
              <span className="ml-auto text-subtle">{res.durationMs.toFixed(2)} ms</span>
            </div>
          </div>
        )}
      </div>
    </Card>
  );
}

function UserRules() {
  const settings = useApp((s) => s.settings);
  const { backend, toast, refreshRules } = useApp.getState();
  const [draft, setDraft] = useState('');
  const rules = settings?.userRules ?? [];
  const save = async (next: string[]) => {
    try {
      const s = await backend!.setUserRules(next);
      useApp.setState({ settings: s });
      void refreshRules();
    } catch (e) {
      toast('error', String(e));
    }
  };
  const add = async () => {
    if (!draft.trim()) return;
    try {
      const s = await backend!.addUserRule(draft);
      useApp.setState({ settings: s });
      setDraft('');
      void refreshRules();
    } catch (e) {
      toast('error', String(e));
    }
  };
  const move = (i: number, d: -1 | 1) => {
    const next = [...rules];
    [next[i], next[i + d]] = [next[i + d], next[i]];
    void save(next);
  };
  return (
    <Card className="col-span-12 xl:col-span-5">
      <CardHeader icon={<CircleDot className="size-4" />} title="我的规则" desc="优先级最高，订阅更新不会覆盖；连接页的「一键改写」也会写到这里" />
      <div className="space-y-2 px-4 pb-4">
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
        >
          <Input value={draft} onChange={(e) => setDraft(e.target.value)} placeholder="DOMAIN-SUFFIX,example.com,DIRECT" className="flex-1 font-mono text-xs" />
          <Button type="submit" icon={<Plus className="size-4" />} disabled={!draft.trim()}>
            添加
          </Button>
        </form>
        {rules.length === 0 ? (
          <div className="py-6 text-center text-xs text-subtle">暂无自定义规则</div>
        ) : (
          <div className="max-h-[300px] space-y-1 overflow-auto">
            {rules.map((r, i) => (
              <div key={r} className="group flex items-center gap-2 rounded-lg bg-surface-2 py-1 pr-1 pl-2.5">
                <span className="num w-5 shrink-0 font-mono text-[11px] text-subtle">{i + 1}</span>
                <span className="min-w-0 flex-1 truncate font-mono text-xs">{r}</span>
                <div className="flex opacity-0 transition-opacity group-hover:opacity-100 max-md:opacity-100">
                  <IconButton label="上移" disabled={i === 0} onClick={() => move(i, -1)} className="size-6">
                    <ArrowUp className="size-3.5" />
                  </IconButton>
                  <IconButton label="下移" disabled={i === rules.length - 1} onClick={() => move(i, 1)} className="size-6">
                    <ArrowDown className="size-3.5" />
                  </IconButton>
                  <IconButton label="删除" onClick={() => void save(rules.filter((_, j) => j !== i))} className="size-6 hover:text-bad">
                    <Trash2 className="size-3.5" />
                  </IconButton>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </Card>
  );
}

function Mixins() {
  const backend = useApp((s) => s.backend);
  const settings = useApp((s) => s.settings);
  const patchSettings = useApp((s) => s.patchSettings);
  const [list, setList] = useState<MixinInfo[]>([]);
  useEffect(() => {
    void backend?.listMixins().then(setList);
  }, [backend]);
  const enabled = new Set(settings?.mixins ?? []);
  const toggle = (id: string, on: boolean) => {
    const next = on ? [...enabled, id] : [...enabled].filter((x) => x !== id);
    void patchSettings({ mixins: next });
  };
  return (
    <div className="col-span-12">
      <div className="mb-2 flex items-center gap-2">
        <Blocks className="size-4 text-muted" />
        <h2 className="text-[13px] font-semibold">覆写模块</h2>
        <span className="text-xs text-subtle">零代码开关，叠加在任何订阅之上，切换后立即热重载</span>
      </div>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-3">
        {list.map((m) => (
          <label key={m.id} className={cn('flex cursor-pointer flex-col gap-2 rounded-[var(--radius-card)] border bg-surface p-3.5 shadow-card transition-colors', enabled.has(m.id) ? 'border-accent/50' : 'border-line hover:border-line-strong')}>
            <div className="flex items-center justify-between gap-2">
              <span className="text-[13px] font-medium">{m.name}</span>
              <Switch checked={enabled.has(m.id)} onChange={(v) => toggle(m.id, v)} />
            </div>
            <p className="text-xs leading-relaxed text-muted">{m.description}</p>
            <Badge className="self-start">{m.category}</Badge>
          </label>
        ))}
      </div>
    </div>
  );
}

function RuleProviders() {
  const backend = useApp((s) => s.backend);
  const toast = useApp((s) => s.toast);
  const [list, setList] = useState<ProviderInfo[]>([]);
  const [busy, setBusy] = useState<Set<string>>(new Set());
  const load = async () => {
    try {
      setList(await backend!.ruleProviders());
    } catch {
      setList([]);
    }
  };
  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backend]);
  const update = async (names: string[]) => {
    setBusy(new Set(names));
    const results = await Promise.allSettled(names.map((n) => backend!.updateProvider('rules', n)));
    const failed = results.map((r, i) => (r.status === 'rejected' ? `${names[i]}：${r.reason}` : null)).filter(Boolean);
    if (failed.length) toast('error', `更新失败：${failed.join('；')}`);
    else toast('success', `已更新 ${names.length} 个规则集合`);
    setBusy(new Set());
    void load();
  };
  if (list.length === 0) return null;
  return (
    <Card className="col-span-12">
      <CardHeader
        title={`规则集合 · ${list.length}`}
        desc="订阅中通过 rule-providers 引用的远程规则集，可单独更新"
        actions={
          <Button size="sm" icon={<RefreshCw className="size-3.5" />} loading={busy.size > 1} onClick={() => void update(list.filter((p) => p.vehicleType !== 'File').map((p) => p.name))}>
            全部更新
          </Button>
        }
      />
      <div className="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-2 px-4 pb-4">
        {list.map((p) => (
          <div key={p.name} className="flex items-center gap-3 rounded-xl border border-line p-3">
            <div className="min-w-0 flex-1">
              <div className="truncate text-[13px] font-medium">{p.name}</div>
              <div className="mt-0.5 text-[11px] text-subtle">
                {p.behavior} · {p.ruleCount?.toLocaleString()} 条 · {p.vehicleType} · {p.updatedAt ? formatRelative(Date.parse(p.updatedAt) / 1000) : ''}
              </div>
            </div>
            {p.vehicleType !== 'File' && (
              <IconButton label="更新" onClick={() => void update([p.name])}>
                <RefreshCw className={cn('size-3.5', busy.has(p.name) && 'spin')} />
              </IconButton>
            )}
          </div>
        ))}
      </div>
    </Card>
  );
}

const ORIGIN_LABEL = { protection: '保护', user: '我的', mixin: '覆写', profile: '配置', extend: '扩展', script: '脚本' };

function ActiveRules() {
  const rules = useApp((s) => s.rules);
  const sources = useApp((s) => s.ruleSources);
  const refreshRules = useApp((s) => s.refreshRules);
  const [q, setQ] = useState('');
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    void refreshRules();
  }, [refreshRules]);
  const shown = useMemo(() => {
    const k = q.toLowerCase();
    return rules.filter((r) => !k || `${r.type},${r.payload},${r.proxy}`.toLowerCase().includes(k));
  }, [rules, q]);
  const virt = useVirtualizer({ count: shown.length, getScrollElement: () => ref.current, estimateSize: () => 36, overscan: 15 });
  return (
    <Card className="col-span-12">
      <CardHeader title={`当前生效规则 · ${rules.length} 条`} desc="自上而下依次匹配，首条命中即生效" actions={<Input icon={<Search className="size-3.5" />} value={q} onChange={(e) => setQ(e.target.value)} placeholder="搜索规则" className="w-56" />} />
      <div ref={ref} className="h-[420px] overflow-auto border-t border-line">
        {shown.length === 0 ? (
          <Empty title="没有规则" />
        ) : (
          <div style={{ height: virt.getTotalSize(), position: 'relative' }}>
            {virt.getVirtualItems().map((vi) => {
              const r = shown[vi.index];
              const src = sources[r.index];
              return (
                <div key={r.index} className="absolute inset-x-0 flex items-center gap-3 border-b border-line/60 px-4 text-xs" style={{ top: vi.start, height: vi.size }}>
                  <span className="num w-10 shrink-0 font-mono text-subtle">{r.index + 1}</span>
                  <span className="w-28 shrink-0 truncate font-mono text-muted max-sm:w-20">{r.type}</span>
                  <span className="min-w-0 flex-1 truncate font-mono">{r.payload || '—'}</span>
                  <span className="w-36 shrink-0 truncate max-sm:hidden">{r.proxy}</span>
                  {src && (
                    <Badge tone={src.origin === 'user' ? 'accent' : src.origin === 'mixin' ? 'up' : src.origin === 'profile' ? 'neutral' : 'warn'} className="w-24 justify-center max-md:hidden">
                      {ORIGIN_LABEL[src.origin]}
                      {src.line ? ` L${src.line}` : ''}
                    </Badge>
                  )}
                  <span className="num w-14 shrink-0 text-right font-mono text-subtle max-sm:hidden">{r.extra?.hitCount ?? ''}</span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </Card>
  );
}

export function Rules() {
  return (
    <>
      <PageHeader title="规则与覆写" desc="所有改动都叠加在订阅之上，订阅更新后依然有效" />
      <div className="grid grid-cols-12 gap-4">
        <Simulator />
        <UserRules />
        <Mixins />
        <RuleProviders />
        <ActiveRules />
      </div>
    </>
  );
}
