// 流量统计：本机经内核的流量，按时间、节点、应用、分类、主域名汇总，保存在本机；账号订阅的用量和限额在页面顶部

import { useEffect, useMemo, useState } from 'react';
import { AppWindow, BarChart3, Globe2, Layers, Network, Send, Trash2 } from 'lucide-react';
import { useApp } from '../store/app';
import { Badge, Button, Card, CardHeader, cn, Empty, PageHeader, Segmented, Select, Tooltip } from '../components/ui';
import { NodeName } from '../components/common';
import { CONSENT_LABEL, ConsentDialog } from '../components/panel';
import { TrafficQuota } from '../components/account/traffic';
import { formatBytes, formatRelative } from '../lib/format';
import type { Profile, UsageDimension, UsageResult, UsageValue } from '../lib/types';

type Range = '1d' | '7d' | '30d' | '90d';
const RANGE_DAYS: Record<Range, number> = { '1d': 1, '7d': 7, '30d': 30, '90d': 90 };
const bytes = (v: UsageValue) => v.up + v.down;
const tzOffset = () => -new Date().getTimezoneOffset() * 60;

/** 今天 0 点（本地时区）往前推 days-1 天 */
function rangeStart(range: Range): number {
  const d = new Date();
  d.setHours(0, 0, 0, 0);
  d.setDate(d.getDate() - (RANGE_DAYS[range] - 1));
  return Math.floor(d.getTime() / 1000);
}

interface Data {
  proxyTrend: UsageResult;
  directTrend: UsageResult;
  hours: UsageResult;
  dims: Partial<Record<UsageDimension, UsageResult>>;
}

function useUsage(range: Range, tag: string, tick: number) {
  const backend = useApp((s) => s.backend);
  const [data, setData] = useState<Data | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!backend) return;
    let alive = true;
    const from = rangeStart(range);
    const to = Math.floor(Date.now() / 1000) + 3600;
    const by: UsageDimension = range === '1d' ? 'hour' : 'day';
    const base = { from, to, tag, tz: tzOffset() };
    const dims: UsageDimension[] = ['node', 'process', 'category', 'domain'];
    Promise.all([
      backend.usageQuery({ ...base, by, kind: 'proxy' }),
      backend.usageQuery({ ...base, by, kind: 'direct' }),
      backend.usageQuery({ ...base, by: 'hour' }),
      ...dims.map((d) => backend.usageQuery({ ...base, by: d, kind: 'proxy', limit: 12 })),
    ])
      .then(([proxyTrend, directTrend, hours, ...rest]) => {
        if (!alive) return;
        setData({ proxyTrend, directTrend, hours, dims: Object.fromEntries(dims.map((d, i) => [d, rest[i]])) });
        setError(null);
      })
      .catch((e) => alive && setError(String(e)));
    return () => {
      alive = false;
    };
  }, [backend, range, tag, tick]);
  return { data, error };
}

function StatTile({ label, value, sub, tone }: { label: string; value: number; sub?: string; tone?: string }) {
  const [num, unit] = formatBytes(value).split(' ');
  return (
    <Card className="px-4 py-3">
      <div className="flex items-center gap-1.5 text-xs text-muted">
        {tone && <span className={cn('size-2 rounded-full', tone)} />}
        {label}
      </div>
      <div className="mt-1 flex items-baseline gap-1">
        <span className="num text-2xl font-semibold tracking-tight">{num}</span>
        <span className="text-xs text-muted">{unit}</span>
      </div>
      {sub && <div className="mt-0.5 text-xs text-subtle">{sub}</div>}
    </Card>
  );
}

/** 堆叠柱：代理在下、直连在上，柱间留 2px 间隙 */
function TrendChart({ proxy, direct, range }: { proxy: UsageResult; direct: UsageResult; range: Range }) {
  const [hover, setHover] = useState<number | null>(null);
  const slots = useMemo(() => {
    const step = range === '1d' ? 3600 : 86400;
    const count = range === '1d' ? 24 : RANGE_DAYS[range];
    const start = rangeStart(range);
    const p = new Map(proxy.groups.map((g) => [Number(g.key), g]));
    const d = new Map(direct.groups.map((g) => [Number(g.key), g]));
    return Array.from({ length: count }, (_, i) => {
      const t = start + i * step;
      return { t, proxy: p.get(t) ? bytes(p.get(t)!) : 0, direct: d.get(t) ? bytes(d.get(t)!) : 0 };
    });
  }, [proxy, direct, range]);
  const max = Math.max(1, ...slots.map((s) => s.proxy + s.direct));
  const label = (t: number) => {
    const d = new Date(t * 1000);
    return range === '1d' ? `${d.getHours()}:00` : `${d.getMonth() + 1}/${d.getDate()}`;
  };
  const labelEvery = Math.ceil(slots.length / 8);
  const h = hover !== null ? slots[hover] : null;

  return (
    <div>
      <div className="mb-2 flex items-center gap-4 text-xs text-muted">
        <span className="flex items-center gap-1.5"><span className="size-2 rounded-sm bg-accent" />经代理</span>
        <span className="flex items-center gap-1.5"><span className="size-2 rounded-sm bg-subtle opacity-50" />直连</span>
        <span className="flex-1" />
        <span className="num text-subtle">
          {h ? `${label(h.t)} · 代理 ${formatBytes(h.proxy)} · 直连 ${formatBytes(h.direct)}` : `峰值 ${formatBytes(max)}`}
        </span>
      </div>
      <div className="relative flex h-40 items-end gap-[2px]" onMouseLeave={() => setHover(null)} role="img" aria-label="流量趋势">
        {[0.5, 1].map((f) => (
          <div key={f} className="pointer-events-none absolute inset-x-0 border-t border-dashed border-line" style={{ bottom: `${f * 100}%` }} />
        ))}
        {slots.map((s, i) => (
          <div key={s.t} className="relative flex h-full flex-1 cursor-default flex-col justify-end" onMouseEnter={() => setHover(i)}>
            <div className={cn('flex flex-col justify-end gap-[2px] transition-opacity', hover !== null && hover !== i && 'opacity-50')}>
              {s.direct > 0 && <div className="rounded-t-[4px] bg-subtle opacity-50" style={{ height: `${(s.direct / max) * 160}px` }} />}
              {s.proxy > 0 && <div className={cn('bg-accent', s.direct > 0 ? '' : 'rounded-t-[4px]')} style={{ height: `${Math.max(1, (s.proxy / max) * 160)}px` }} />}
            </div>
          </div>
        ))}
      </div>
      <div className="mt-1 flex gap-[2px] text-[10px] text-subtle">
        {slots.map((s, i) => (
          <div key={s.t} className="num flex-1 overflow-visible text-center whitespace-nowrap">{i % labelEvery === 0 ? label(s.t) : ''}</div>
        ))}
      </div>
    </div>
  );
}

const WEEKDAYS = ['日', '一', '二', '三', '四', '五', '六'];

/** 使用习惯：星期 × 小时 热力图（单色深浅表示流量） */
function HabitHeatmap({ hours }: { hours: UsageResult }) {
  const grid = useMemo(() => {
    const g = Array.from({ length: 7 }, () => new Array<number>(24).fill(0));
    for (const row of hours.groups) {
      const d = new Date(Number(row.key) * 1000);
      g[d.getDay()][d.getHours()] += bytes(row);
    }
    return g;
  }, [hours]);
  const max = Math.max(1, ...grid.flat());
  const peak = useMemo(() => {
    let best = { day: 0, hour: 0, v: 0 };
    grid.forEach((r, day) => r.forEach((v, hour) => v > best.v && (best = { day, hour, v })));
    return best;
  }, [grid]);
  return (
    <div>
      <div className="overflow-x-auto">
        <div className="grid min-w-[480px] gap-[2px]" style={{ gridTemplateColumns: '20px repeat(24, minmax(0, 1fr))' }}>
          {grid.map((row, day) => (
            <div key={day} className="contents">
              <div className="flex items-center text-[10px] text-subtle">{WEEKDAYS[day]}</div>
              {row.map((v, hour) => (
                <Tooltip key={hour} content={`周${WEEKDAYS[day]} ${hour}:00 · ${formatBytes(v)}`}>
                  <div
                    className="aspect-square rounded-[3px]"
                    style={{ background: v ? `color-mix(in srgb, var(--accent) ${12 + (v / max) * 88}%, transparent)` : 'var(--surface-2)' }}
                  />
                </Tooltip>
              ))}
            </div>
          ))}
          <div />
          {Array.from({ length: 24 }, (_, h) => (
            <div key={h} className="num text-center text-[10px] text-subtle">{h % 6 === 0 ? h : ''}</div>
          ))}
        </div>
      </div>
      {peak.v > 0 && <div className="mt-2 text-xs text-muted">最活跃：周{WEEKDAYS[peak.day]} {peak.hour}:00 前后</div>}
    </div>
  );
}

/** 分类名更易读：GeoSite:youtube → youtube */
function categoryLabel(key: string) {
  const [type, payload] = key.split(':');
  if (!payload) return { name: type === 'Match' ? '兜底规则' : type || '未知', hint: '' };
  return { name: payload, hint: type };
}

function TopList({ title, icon, result, render, empty }: { title: string; icon: React.ReactNode; result?: UsageResult; render?: (key: string) => React.ReactNode; empty?: string }) {
  const rows = result?.groups.filter((g) => g.key) ?? [];
  const total = Math.max(1, ...rows.map(bytes));
  return (
    <Card className="flex flex-col">
      <CardHeader title={title} icon={icon} />
      <div className="flex-1 space-y-1.5 px-4 pb-4">
        {rows.length === 0 && <div className="py-6 text-center text-xs text-subtle">{empty ?? '暂无数据'}</div>}
        {rows.map((r) => (
          <div key={r.key} className="group">
            <div className="flex items-center gap-2 text-xs">
              <div className="min-w-0 flex-1 truncate">{render ? render(r.key) : r.key}</div>
              <span className="num shrink-0 text-muted">{formatBytes(bytes(r))}</span>
            </div>
            <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-surface-2">
              <div className="h-full rounded-full bg-accent" style={{ width: `${(bytes(r) / total) * 100}%` }} />
            </div>
          </div>
        ))}
      </div>
    </Card>
  );
}

function PanelCard({ profiles }: { profiles: Profile[] }) {
  const [editing, setEditing] = useState<Profile | null>(null);
  const linked = profiles.filter((p) => p.panel);
  if (!linked.length) return null;
  return (
    <Card>
      <CardHeader title="服务商用量上报" icon={<Send className="size-4" />} desc="以下订阅的服务商支持接收用量统计，只上报经该订阅节点的流量。账号订阅的流量合计用来防止大量下载和上传" />
      <div className="divide-y divide-line px-4 pb-2">
        {linked.map((p) => {
          const l = p.panel!;
          return (
            <div key={p.id} className="flex flex-wrap items-center gap-2 py-2.5 text-xs">
              <span className="font-medium text-fg">{p.name}</span>
              <span className="text-subtle">{l.host}</span>
              <Badge tone={['total', 'basic', 'full'].includes(l.consent) ? 'good' : l.consent === '' ? 'warn' : 'neutral'}>{l.paused ? '已暂停' : CONSENT_LABEL[l.consent]}</Badge>
              {l.lastReportAt > 0 && <span className="text-muted">上次上报 {formatRelative(l.lastReportAt)}</span>}
              {l.lastError && <span className="text-bad">{l.lastError}</span>}
              <span className="flex-1" />
              <Button size="xs" variant="ghost" onClick={() => setEditing(p)}>更改授权</Button>
            </div>
          );
        })}
      </div>
      <ConsentDialog profile={editing} open={!!editing} onOpenChange={(v) => !v && setEditing(null)} />
    </Card>
  );
}

export function Usage() {
  const profiles = useApp((s) => s.profiles);
  const backend = useApp((s) => s.backend);
  const trafficOn = useApp((s) => !!s.account?.traffic?.enabled);
  const { toast } = useApp.getState();
  const [range, setRange] = useState<Range>('7d');
  const [tag, setTag] = useState('');
  const [tick, setTick] = useState(0);
  const { data, error } = useUsage(range, tag, tick);

  // 每分钟刷新一次（内核每秒采样、按小时汇总）
  useEffect(() => {
    const t = setInterval(() => setTick((v) => v + 1), 60_000);
    return () => clearInterval(t);
  }, []);

  const clear = async () => {
    const managed = profiles.filter((p) => p.managed).map((p) => p.id);
    const note = managed.length && trafficOn ? '账号订阅最近 8 天的流量合计会留着上报，不含节点、应用和域名。' : '';
    if (!backend || !confirm(`确定清空本机全部流量统计？此操作不可恢复。${note}`)) return;
    try {
      await backend.usageClear(trafficOn ? managed : []);
      setTick((v) => v + 1);
      toast('success', '已清空流量统计');
    } catch (e) {
      toast('error', String(e));
    }
  };

  const kinds = data?.hours.byKind ?? {};
  const proxy = kinds.proxy ?? { up: 0, down: 0, conns: 0 };
  const direct = kinds.direct ?? { up: 0, down: 0, conns: 0 };
  const reject = kinds.reject ?? { up: 0, down: 0, conns: 0 };
  const empty = data && bytes(proxy) + bytes(direct) === 0;

  return (
    <div className="space-y-4">
      <PageHeader
        title="流量统计"
        desc={trafficOn ? '本机经 AuraClash 的流量，按小时汇总，明细保存在本机（保留 180 天）；账号订阅会上报流量合计，上报内容见页面底部' : '本机经 AuraClash 的流量，按小时汇总，保存在本机（保留 180 天）'}
        actions={
          <>
            <Select value={tag} onChange={(e) => setTag(e.target.value)} className="w-40" aria-label="订阅">
              <option value="">全部订阅</option>
              {profiles.map((p) => (
                <option key={p.id} value={p.id}>{p.name}</option>
              ))}
            </Select>
            <Segmented value={range} onChange={setRange} options={[{ value: '1d', label: '今天' }, { value: '7d', label: '7 天' }, { value: '30d', label: '30 天' }, { value: '90d', label: '90 天' }]} />
            <Button size="md" variant="ghost" icon={<Trash2 className="size-3.5" />} onClick={clear}>清空</Button>
          </>
        }
      />

      <TrafficQuota />

      {error && <Card className="px-4 py-3 text-sm text-bad">读取统计失败：{error}</Card>}

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <StatTile label="经代理" value={bytes(proxy)} sub={`↑ ${formatBytes(proxy.up)} · ↓ ${formatBytes(proxy.down)}`} tone="bg-accent" />
        <StatTile label="直连" value={bytes(direct)} sub={`${direct.conns.toLocaleString()} 个连接`} tone="bg-subtle" />
        <StatTile label="合计" value={bytes(proxy) + bytes(direct)} sub={`${(proxy.conns + direct.conns).toLocaleString()} 个连接`} />
        <Card className="px-4 py-3">
          <div className="text-xs text-muted">已拦截连接</div>
          <div className="num mt-1 text-2xl font-semibold tracking-tight">{reject.conns.toLocaleString()}</div>
          <div className="mt-0.5 text-xs text-subtle">广告、隐私追踪等</div>
        </Card>
      </div>

      {empty ? (
        <Card>
          <Empty icon={<BarChart3 className="size-5" />} title="这段时间还没有流量" desc="开启系统代理或 TUN 后，经过 AuraClash 的流量会自动统计在这里" />
        </Card>
      ) : (
        <>
          <div className="grid grid-cols-12 gap-4">
            <Card className="col-span-12 lg:col-span-7">
              <CardHeader title={range === '1d' ? '今日每小时流量' : '每日流量'} icon={<BarChart3 className="size-4" />} />
              <div className="px-4 pb-4">{data && <TrendChart proxy={data.proxyTrend} direct={data.directTrend} range={range} />}</div>
            </Card>
            <Card className="col-span-12 lg:col-span-5">
              <CardHeader title="使用习惯" desc="按星期与时段汇总的流量" />
              <div className="px-4 pb-4">{data && <HabitHeatmap hours={data.hours} />}</div>
            </Card>
          </div>
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-4">
            <TopList title="节点" icon={<Network className="size-4" />} result={data?.dims.node} render={(k) => <NodeName name={k} />} />
            <TopList title="应用" icon={<AppWindow className="size-4" />} result={data?.dims.process} empty="需在设置中开启进程识别" />
            <TopList
              title="分类"
              icon={<Layers className="size-4" />}
              result={data?.dims.category}
              render={(k) => {
                const c = categoryLabel(k);
                return (
                  <span>
                    {c.name}
                    {c.hint && <span className="ml-1 text-subtle">{c.hint}</span>}
                  </span>
                );
              }}
            />
            <TopList title="主域名" icon={<Globe2 className="size-4" />} result={data?.dims.domain} />
          </div>
        </>
      )}

      <PanelCard profiles={profiles} />
    </div>
  );
}
