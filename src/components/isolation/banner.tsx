// 概览页：严格隔离开着时的提示。这时普通代理不可用，要说清楚原因和去哪里关

import { Lock } from 'lucide-react';
import { useApp } from '../../store/app';
import { Button, cn } from '../ui';
import { summary } from '../../lib/isolation';

export function IsolationBanner({ className }: { className?: string }) {
  const status = useApp((s) => s.isolation);
  const go = useApp((s) => s.go);
  if (!status?.enabled) return null;
  const line = summary(status);
  const box = { good: 'border-good/30 bg-good-soft', warn: 'border-warn/30 bg-warn-soft', bad: 'border-bad/30 bg-bad-soft', neutral: 'border-line bg-surface-2' }[line.tone];
  return (
    <div data-testid="isolation-banner" className={cn('flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border px-4 py-3', box, className)}>
      <Lock className="size-4 shrink-0" />
      <div className="min-w-0 flex-1">
        <p className="text-[13px] font-medium">严格隔离：{line.text}</p>
        <p className="mt-0.5 text-xs text-muted">{status.suspendReason ? `${status.suspendReason}。` : ''}隔离开着时普通代理不可用。</p>
      </div>
      <Button size="sm" onClick={() => go('safety')}>查看</Button>
    </div>
  );
}
