// 连接：流向图（进程 → 规则 → 出口）+ 虚拟滚动连接表 + 规则回溯抽屉（一键改写分流）

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { Cable, Pause, Play, Route, Search, Wand2, X, XCircle } from 'lucide-react';
import { useApp } from '../store/app';
import { Badge, Button, Card, cn, Empty, Field, IconButton, Input, PageHeader, Segmented, Select, Sheet } from '../components/ui';
import { ChainPath, NodeName } from '../components/common';
import { formatBytes, formatDuration, formatSpeed, processLabel } from '../lib/format';
import { matchRuleIndex, suggestRule } from '../lib/analytics';
import { orderedGroups } from '../lib/proxies';
import { setSimulateTarget } from './rulesBridge';
import type { LiveConnection } from '../lib/types';

const hostOf = (c: LiveConnection) => c.metadata.host || c.metadata.sniffHost || c.metadata.destinationIP;
const ruleText = (c: LiveConnection) => (c.rulePayload ? `${c.rule}(${c.rulePayload})` : c.rule || '—');

// ===== 流向图 =====
function useWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [w, setW] = useState(800);
  useLayoutEffect(() => {
    if (!ref.current) return;
    const ro = new ResizeObserver(([e]) => setW(e.contentRect.width));
    ro.observe(ref.current);
    return () => ro.disconnect();
  }, []);
  return [ref, w] as const;
}

function FlowMap({ conns }: { conns: LiveConnection[] }) {
  const [ref, width] = useWidth<HTMLDivElement>();
  const H = 176;
  const data = useMemo(() => {
    const weight = (c: LiveConnection) => c.downloadSpeed + c.uploadSpeed + 512;
    const top = (key: (c: LiveConnection) => string, n: number) => {
      const m = new Map<string, number>();
      conns.forEach((c) => m.set(key(c), (m.get(key(c)) ?? 0) + weight(c)));
      const keep = new Set([...m.entries()].sort((a, b) => b[1] - a[1]).slice(0, n).map(([k]) => k));
      return (c: LiveConnection) => (keep.has(key(c)) ? key(c) : '其他');
    };
    const pKey = top((c) => processLabel(c.metadata.process, c.metadata.processPath) || '未知进程', 5);
    const rKey = top((c) => ruleText(c), 5);
    const eKey = top((c) => c.chains[0] ?? 'DIRECT', 5);
    const cols = [new Map<string, number>(), new Map<string, number>(), new Map<string, number>()];
    const links = [new Map<string, number>(), new Map<string, number>()];
    for (const c of conns) {
      const w = weight(c);
      const ks = [pKey(c), rKey(c), eKey(c)];
      ks.forEach((k, i) => cols[i].set(k, (cols[i].get(k) ?? 0) + w));
      links[0].set(`${ks[0]}\u0000${ks[1]}`, (links[0].get(`${ks[0]}\u0000${ks[1]}`) ?? 0) + w);
      links[1].set(`${ks[1]}\u0000${ks[2]}`, (links[1].get(`${ks[1]}\u0000${ks[2]}`) ?? 0) + w);
    }
    return { cols, links };
  }, [conns]);

  if (conns.length === 0) return null;
  const total = [...data.cols[0].values()].reduce((a, b) => a + b, 0) || 1;
  const colW = Math.min(190, width * 0.24);
  const gap = 4;
  const xs = [0, (width - colW) / 2, width - colW];
  // 计算每列节点的纵向位置
  const layout = data.cols.map((col) => {
    const entries = [...col.entries()].sort((a, b) => (a[0] === '其他' ? 1 : b[0] === '其他' ? -1 : b[1] - a[1]));
    const usable = H - gap * (entries.length - 1);
    let y = 0;
    const pos = new Map<string, { y: number; h: number; out: number; in: number }>();
    for (const [k, v] of entries) {
      const h = Math.max(18, (v / total) * usable);
      pos.set(k, { y, h, out: y, in: y });
      y += h + gap;
    }
    // 若最小高度导致溢出，整体缩放
    const scale = Math.min(1, H / Math.max(y - gap, 1));
    pos.forEach((p) => {
      p.y *= scale;
      p.h *= scale;
      p.out = p.y;
      p.in = p.y;
    });
    return pos;
  });
  const colors = ['var(--accent)', 'var(--down)'];
  const paths: React.ReactNode[] = [];
  data.links.forEach((lm, li) => {
    [...lm.entries()]
      .sort((a, b) => b[1] - a[1])
      .forEach(([key, v]) => {
        const [a, b] = key.split('\u0000');
        const A = layout[li].get(a)!;
        const B = layout[li + 1].get(b)!;
        const hA = (v / (data.cols[li].get(a) ?? 1)) * A.h;
        const hB = (v / (data.cols[li + 1].get(b) ?? 1)) * B.h;
        const x0 = xs[li] + colW;
        const x1 = xs[li + 1];
        const mx = (x0 + x1) / 2;
        const y0 = A.out;
        const y1 = B.in;
        A.out += hA;
        B.in += hB;
        paths.push(
          <path
            key={`${li}-${key}`}
            d={`M${x0},${y0} C${mx},${y0} ${mx},${y1} ${x1},${y1} L${x1},${y1 + hB} C${mx},${y1 + hB} ${mx},${y0 + hA} ${x0},${y0 + hA} Z`}
            fill={colors[li]}
            opacity={0.16}
          />,
        );
      });
  });
  const titles = ['发起进程', '命中规则', '出口节点'];
  return (
    <Card className="mb-4 p-4">
      <div ref={ref} className="relative" style={{ height: H + 22 }}>
        <div className="absolute inset-x-0 top-0 flex justify-between text-[11px] text-subtle">
          {titles.map((t, i) => (
            <span key={t} style={{ width: colW, textAlign: i === 2 ? 'right' : i === 1 ? 'center' : 'left' }}>
              {t}
            </span>
          ))}
        </div>
        <svg width={width} height={H} className="absolute top-[22px] left-0 overflow-visible">
          {paths}
        </svg>
        {layout.map((pos, ci) =>
          [...pos.entries()].map(([k, p]) => (
            <div
              key={`${ci}-${k}`}
              className="absolute flex items-center overflow-hidden rounded-md border border-line bg-surface-2 px-2 text-[11.5px]"
              style={{ left: xs[ci], top: p.y + 22, width: colW, height: Math.max(p.h, 16) }}
              title={k}
            >
              {ci === 2 ? <NodeName name={k} iconClass="size-3.5" /> : <span className={cn('truncate', ci === 1 && 'font-mono text-[11px]')}>{k}</span>}
            </div>
          )),
        )}
      </div>
    </Card>
  );
}

// ===== 规则回溯抽屉 =====
function TraceSheet({ conn, onClose }: { conn: LiveConnection | null; onClose: () => void }) {
  const rules = useApp((s) => s.rules);
  const sources = useApp((s) => s.ruleSources);
  const proxies = useApp((s) => s.proxies);
  const { backend, toast, go, refreshRules } = useApp.getState();
  const [by, setBy] = useState<'suffix' | 'domain' | 'process' | 'ip'>('suffix');
  const [target, setTarget] = useState('DIRECT');
  const [busy, setBusy] = useState(false);
  const targets = useMemo(() => ['DIRECT', 'REJECT', ...orderedGroups(proxies).map((g) => g.name)], [proxies]);

  useEffect(() => {
    if (!conn) return;
    setBy(conn.metadata.host || conn.metadata.sniffHost ? 'suffix' : conn.metadata.process ? 'process' : 'ip');
    setTarget(conn.chains[conn.chains.length - 1] === 'DIRECT' ? targets[2] ?? 'DIRECT' : 'DIRECT');
  }, [conn, targets]);

  if (!conn) return <Sheet open={false} onOpenChange={onClose} title="">{null}</Sheet>;
  const idx = matchRuleIndex(conn, rules);
  const src = idx >= 0 ? sources[idx] : undefined;
  const rule = idx >= 0 ? rules[idx] : undefined;
  const m = conn.metadata;
  const preview = suggestRule(conn, target, by);

  const apply = async () => {
    if (!backend || !preview) return;
    setBusy(true);
    try {
      await backend.addUserRule(preview);
      toast('success', '规则已置顶并热重载，新连接立即生效');
      await refreshRules();
      if (by !== 'process') await backend.closeConnection(conn.id).catch(() => undefined);
      onClose();
    } catch (e) {
      toast('error', String(e));
    } finally {
      setBusy(false);
    }
  };

  const meta: [string, string | undefined][] = [
    ['目标', `${hostOf(conn)}:${m.destinationPort}`],
    ['目标 IP', m.destinationIP || m.remoteDestination],
    ['嗅探域名', m.sniffHost],
    ['来源', `${m.sourceIP}:${m.sourcePort}`],
    ['网络', `${m.network.toUpperCase()} · 入站 ${m.type}`],
    ['DNS 模式', m.dnsMode],
    ['进程', processLabel(m.process, m.processPath)],
    ['进程路径', m.processPath],
    ['流量', `↓ ${formatBytes(conn.download)}  ↑ ${formatBytes(conn.upload)}`],
    ['持续', formatDuration(conn.start)],
  ];

  return (
    <Sheet
      open
      onOpenChange={(v) => !v && onClose()}
      title={hostOf(conn)}
      desc={processLabel(m.process, m.processPath) || '未知进程'}
      footer={
        <>
          <Button
            icon={<Route className="size-3.5" />}
            onClick={() => {
              setSimulateTarget(`${hostOf(conn)}:${m.destinationPort}`, m.process ?? '');
              go('rules');
            }}
          >
            模拟分流
          </Button>
          <Button
            variant="danger"
            icon={<XCircle className="size-3.5" />}
            onClick={() => {
              void backend?.closeConnection(conn.id);
              onClose();
            }}
          >
            断开连接
          </Button>
        </>
      }
    >
      <div className="space-y-5">
        <section>
          <h3 className="mb-2 text-xs font-medium text-subtle">规则命中</h3>
          <div className="rounded-xl border border-line bg-surface-2 p-3">
            {rule ? (
              <>
                <div className="flex items-center gap-2">
                  <Badge tone="accent" mono>#{idx + 1}</Badge>
                  <span className="font-mono text-[12.5px] break-all">
                    {rule.type}
                    {rule.payload && `,${rule.payload}`},{rule.proxy}
                  </span>
                </div>
                <div className="mt-2 text-xs text-muted">
                  {src?.origin === 'user' && '来自「我的规则」（由 AuraClash 覆写置顶）'}
                  {src?.origin === 'mixin' && `来自覆写模块「${src.label}」`}
                  {src?.origin === 'profile' && `来自配置「${src.label}」${src.line ? `第 ${src.line} 行` : ''}`}
                  {!src && '来源未知（规则列表尚未刷新）'}
                  {rule.extra && <span className="ml-2 text-subtle">累计命中 {rule.extra.hitCount} 次</span>}
                </div>
              </>
            ) : (
              <div className="text-xs text-muted">
                {conn.rule ? `${ruleText(conn)}（未在当前规则列表中找到对应行）` : '全局/直连模式下不经过规则匹配'}
              </div>
            )}
            <div className="mt-3 border-t border-line pt-3 text-xs">
              <div className="mb-1 text-subtle">实际链路</div>
              <ChainPath chain={[...conn.chains].reverse()} />
            </div>
          </div>
        </section>

        <section>
          <h3 className="mb-2 flex items-center gap-1.5 text-xs font-medium text-subtle">
            <Wand2 className="size-3.5" />
            一键改写分流
          </h3>
          <div className="space-y-3 rounded-xl border border-line p-3">
            <Field label="按什么匹配">
              <Segmented
                size="sm"
                value={by}
                onChange={setBy}
                options={[
                  { value: 'suffix', label: '主域名' },
                  { value: 'domain', label: '完整域名' },
                  { value: 'process', label: '进程' },
                  { value: 'ip', label: 'IP' },
                ]}
              />
            </Field>
            <Field label="改走">
              <Select value={target} onChange={(e) => setTarget(e.target.value)}>
                {targets.map((t) => (
                  <option key={t} value={t}>
                    {t === 'DIRECT' ? 'DIRECT（直连）' : t === 'REJECT' ? 'REJECT（拦截）' : t}
                  </option>
                ))}
              </Select>
            </Field>
            <div className="rounded-lg bg-surface-2 px-3 py-2 font-mono text-xs break-all text-muted">{preview ?? '该连接缺少此类信息，无法生成规则'}</div>
            <Button variant="primary" className="w-full" disabled={!preview} loading={busy} onClick={() => void apply()}>
              添加到「我的规则」并立即生效
            </Button>
          </div>
        </section>

        <section>
          <h3 className="mb-2 text-xs font-medium text-subtle">连接详情</h3>
          <dl className="divide-y divide-line rounded-xl border border-line">
            {meta
              .filter(([, v]) => v)
              .map(([k, v]) => (
                <div key={k} className="flex gap-3 px-3 py-2 text-xs">
                  <dt className="w-16 shrink-0 text-subtle">{k}</dt>
                  <dd className="selectable min-w-0 font-mono break-all">{v}</dd>
                </div>
              ))}
          </dl>
        </section>
      </div>
    </Sheet>
  );
}

// ===== 连接表 =====
const COLS = 'grid-cols-[minmax(180px,2.2fr)_minmax(110px,1fr)_minmax(140px,1.3fr)_minmax(150px,1.5fr)_84px_84px_76px_72px_32px]';

export function Connections() {
  const live = useApp((s) => s.conns);
  const closed = useApp((s) => s.closed);
  const paused = useApp((s) => s.connsPaused);
  const rules = useApp((s) => s.rules);
  const { setConnsPaused, backend, refreshRules, toast } = useApp.getState();
  const [tab, setTab] = useState<'active' | 'closed'>('active');
  const [q, setQ] = useState('');
  const [sort, setSort] = useState<'speed' | 'total' | 'time'>('speed');
  const [selected, setSelected] = useState<string | null>(null);
  const parentRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (rules.length === 0) void refreshRules();
  }, [rules.length, refreshRules]);

  const list = useMemo(() => {
    let l = tab === 'active' ? live : closed;
    if (q) {
      const k = q.toLowerCase();
      l = l.filter((c) => [hostOf(c), c.metadata.process, c.rule, c.rulePayload, ...c.chains].some((v) => v?.toLowerCase().includes(k)));
    }
    const arr = [...l];
    if (sort === 'speed') arr.sort((a, b) => b.downloadSpeed + b.uploadSpeed - (a.downloadSpeed + a.uploadSpeed) || b.download - a.download);
    else if (sort === 'total') arr.sort((a, b) => b.download + b.upload - (a.download + a.upload));
    else arr.sort((a, b) => Date.parse(b.start) - Date.parse(a.start));
    return arr;
  }, [tab, live, closed, q, sort]);

  const virt = useVirtualizer({ count: list.length, getScrollElement: () => parentRef.current, estimateSize: () => 44, overscan: 12 });
  const current = selected ? (live.find((c) => c.id === selected) ?? closed.find((c) => c.id === selected) ?? null) : null;
  const now = Date.now();

  return (
    <>
      <PageHeader
        title="连接"
        desc="点击任意连接查看它命中了哪条规则、来自哪个文件，并可一键改写分流"
        actions={
          <>
            <Button size="sm" variant="ghost" icon={paused ? <Play className="size-3.5" /> : <Pause className="size-3.5" />} onClick={() => setConnsPaused(!paused)}>
              {paused ? '继续' : '暂停'}
            </Button>
            <Button
              size="sm"
              variant="danger"
              icon={<X className="size-3.5" />}
              onClick={() => {
                void backend?.closeAllConnections();
                toast('info', '已断开全部连接');
              }}
            >
              全部断开
            </Button>
          </>
        }
      />
      {tab === 'active' && <div className="max-md:hidden"><FlowMap conns={live} /></div>}
      <Card className="flex flex-col overflow-hidden">
        <div className="flex flex-wrap items-center gap-2 border-b border-line p-3">
          <Segmented size="sm" value={tab} onChange={setTab} options={[{ value: 'active', label: `活动 ${live.length}` }, { value: 'closed', label: `已关闭 ${closed.length}` }]} />
          <Input icon={<Search className="size-3.5" />} value={q} onChange={(e) => setQ(e.target.value)} placeholder="主机、进程、规则或节点" className="w-64 max-sm:w-full" />
          <div className="ml-auto">
            <Segmented size="sm" value={sort} onChange={setSort} options={[{ value: 'speed', label: '速率' }, { value: 'total', label: '流量' }, { value: 'time', label: '最新' }]} />
          </div>
        </div>
        <div className={cn('grid gap-3 border-b border-line px-4 py-2 text-[11px] text-subtle max-lg:hidden', COLS)}>
          <span>主机</span>
          <span>进程</span>
          <span>规则</span>
          <span>链路</span>
          <span className="text-right">下载速率</span>
          <span className="text-right">上传速率</span>
          <span className="text-right">流量</span>
          <span className="text-right">时长</span>
          <span />
        </div>
        <div ref={parentRef} className="h-[calc(100vh-430px)] min-h-[320px] overflow-auto max-md:h-[calc(100vh-260px)]">
          {list.length === 0 ? (
            <Empty icon={<Cable className="size-5" />} title={q ? '没有匹配的连接' : '暂无连接'} />
          ) : (
            <div style={{ height: virt.getTotalSize(), position: 'relative' }}>
              {virt.getVirtualItems().map((vi) => {
                const c = list[vi.index];
                return (
                  <div
                    key={c.id}
                    onClick={() => setSelected(c.id)}
                    className={cn(
                      'absolute inset-x-0 grid cursor-pointer items-center gap-3 border-b border-line/60 px-4 text-xs hover:bg-surface-2 max-lg:grid-cols-[1fr_auto] max-lg:gap-1',
                      COLS,
                      selected === c.id && 'bg-accent-soft',
                    )}
                    style={{ top: vi.start, height: vi.size }}
                  >
                    <div className="min-w-0">
                      <div className="truncate font-medium">{hostOf(c)}<span className="text-subtle">:{c.metadata.destinationPort}</span></div>
                      <div className="hidden truncate text-[11px] text-subtle max-lg:block">{processLabel(c.metadata.process, c.metadata.processPath)} · {c.chains[0]}</div>
                    </div>
                    <span className="truncate text-muted max-lg:hidden">{processLabel(c.metadata.process, c.metadata.processPath) || '—'}</span>
                    <span className="truncate font-mono text-[11px] text-muted max-lg:hidden">{ruleText(c)}</span>
                    <span className="min-w-0 truncate max-lg:hidden">
                      <NodeName name={c.chains[0] ?? '—'} iconClass="size-3.5" />
                    </span>
                    <span className="num text-right font-mono text-down max-lg:hidden">{c.downloadSpeed ? formatSpeed(c.downloadSpeed) : '—'}</span>
                    <span className="num text-right font-mono text-up max-lg:hidden">{c.uploadSpeed ? formatSpeed(c.uploadSpeed) : '—'}</span>
                    <span className="num text-right font-mono text-muted max-lg:text-[11px]">{formatBytes(c.download + c.upload)}</span>
                    <span className="num text-right font-mono text-subtle max-lg:hidden">{formatDuration(c.start, now)}</span>
                    <span className="max-lg:hidden">
                      {tab === 'active' && (
                        <IconButton
                          label="断开"
                          className="size-6 hover:text-bad"
                          onClick={(e) => {
                            e.stopPropagation();
                            void backend?.closeConnection(c.id);
                          }}
                        >
                          <X className="size-3.5" />
                        </IconButton>
                      )}
                    </span>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </Card>
      <TraceSheet conn={current} onClose={() => setSelected(null)} />
    </>
  );
}
