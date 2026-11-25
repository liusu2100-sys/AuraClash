// 账号流量：用量和限额、快用完和用完时的提醒

import { Gauge, TriangleAlert } from 'lucide-react';
import { useApp } from '../../store/app';
import { Badge, Card, cn, Progress } from '../ui';
import { formatBytes } from '../../lib/format';
import { formatRemaining } from '../../lib/account';
import type { AccountTraffic, TrafficPeriod, TrafficState } from '../../lib/types';

const TONE: Record<TrafficState, 'accent' | 'warn' | 'bad'> = { off: 'accent', ok: 'accent', near: 'warn', over: 'bad' };

const until = (at: number) => formatRemaining(at - Date.now() / 1000);
const clock = (at: number) => new Date(at * 1000).toLocaleString(undefined, { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });

/** 有限额才值得占地方显示 */
export const hasQuota = (t?: AccountTraffic | null): t is AccountTraffic => !!t?.enabled && (t.day.limit > 0 || t.month.limit > 0);

export function QuotaBar({ label, period, className }: { label: string; period: TrafficPeriod; className?: string }) {
  const ratio = period.limit > 0 ? period.used / period.limit : 0;
  return (
    <div className={className}>
      <div className="flex items-baseline justify-between gap-2 text-xs">
        <span className="text-muted">{label}</span>
        <span className="num">
          <span className={cn('font-medium', period.state === 'over' ? 'text-bad' : period.state === 'near' ? 'text-warn' : 'text-fg')}>{formatBytes(period.used)}</span>
          <span className="text-subtle">{period.limit > 0 ? ` / ${formatBytes(period.limit)}` : ' · 不限'}</span>
        </span>
      </div>
      {period.limit > 0 && (
        <>
          <div className="mt-1.5" role="progressbar" aria-label={`${label}流量`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.min(100, Math.round(ratio * 100))}>
            <Progress value={ratio} tone={TONE[period.state]} />
          </div>
          <div className="num mt-1 flex justify-between text-[11px] text-subtle">
            <span>{Math.floor(ratio * 100)}%</span>
            <span>{until(period.resetAt)}后重置</span>
          </div>
        </>
      )}
    </div>
  );
}

function stateBadge(t: AccountTraffic) {
  if (t.paused) return <Badge tone="bad">已暂停</Badge>;
  if (t.passUntil) return <Badge tone="good">已放行到 {clock(t.passUntil)}</Badge>;
  if (t.state === 'over') return <Badge tone="bad">已超限额</Badge>;
  if (t.state === 'near') return <Badge tone="warn">快用完了</Badge>;
  return <Badge tone="good">正常</Badge>;
}

/** 流量统计页顶部的账号用量 */
export function TrafficQuota() {
  const traffic = useApp((s) => s.account?.traffic);
  if (!hasQuota(traffic)) return null;
  return (
    <Card className="px-4 py-3.5" data-testid="traffic-quota">
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <Gauge className="size-4 text-muted" />
        <span className="text-[13px] font-semibold">账号流量</span>
        {stateBadge(traffic)}
        <span className="text-xs text-subtle">上传和下载合计，所有 AuraClash 设备一起算</span>
      </div>
      <div className="grid gap-x-8 gap-y-4 sm:grid-cols-2">
        <QuotaBar label="今日" period={traffic.day} />
        <QuotaBar label="本月" period={traffic.month} />
      </div>
      <p className="mt-3 text-[11px] text-subtle">{traffic.action === 'pause' ? '用完后会暂停代理，到重置时间自动恢复。' : '用完后会提醒，不会断开代理。'}</p>
    </Card>
  );
}

/** 概览页：快用完、用完时的横幅 */
export function TrafficBanner({ className }: { className?: string }) {
  const traffic = useApp((s) => s.account?.traffic);
  const go = useApp((s) => s.go);
  if (!hasQuota(traffic) || (traffic.state !== 'near' && traffic.state !== 'over') || traffic.passUntil) return null;
  const name = traffic.day.state === traffic.state ? '今日' : '本月';
  const period = name === '今日' ? traffic.day : traffic.month;
  const bad = traffic.state === 'over';
  return (
    <div className={cn('flex flex-wrap items-center gap-3 rounded-[var(--radius-card)] border px-4 py-3', bad ? 'border-bad/30 bg-bad-soft' : 'border-warn/30 bg-warn-soft', className)} role="status" data-testid="traffic-banner">
      <TriangleAlert className={cn('size-4 shrink-0', bad ? 'text-bad' : 'text-warn')} />
      <div className="min-w-0 flex-1 text-[13px]">
        <span className="font-medium">{traffic.paused ? `${name}流量已用完，代理已暂停` : bad ? `${name}流量已超出限额` : `${name}流量快用完了`}</span>
        <span className="num ml-2 text-xs text-muted">
          {formatBytes(period.used)} / {formatBytes(period.limit)}，{until(period.resetAt)}后{traffic.paused ? '自动恢复' : '重置'}
        </span>
      </div>
      <button type="button" className="shrink-0 text-xs text-accent hover:underline" onClick={() => go('usage')}>查看用量</button>
    </div>
  );
}
