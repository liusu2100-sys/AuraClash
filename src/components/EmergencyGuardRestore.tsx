import { RotateCcw, ShieldAlert } from 'lucide-react';
import { useGuard } from '../lib/guard';
import { useProtection } from '../lib/protection';
import { Button } from './ui';

export function EmergencyGuardRestore() {
  const service = useGuard();
  const protection = useProtection();
  if (!protection.status?.strictEnabled && !service.status?.armed && !service.status?.blocked) return null;
  return <aside aria-label="紧急网络恢复" className="fixed right-4 bottom-4 left-4 z-50 mx-auto max-w-xl rounded-md border border-warn/40 bg-surface p-3 shadow-pop">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <span className="inline-flex items-center gap-2 text-xs text-warn"><ShieldAlert className="size-4 shrink-0" />系统网络保护仍需确认</span>
      <Button size="sm" variant="danger" icon={<RotateCcw className="size-3.5" />} loading={service.busy}
        onClick={() => void service.perform('recover').then(protection.refresh)}>紧急恢复网络</Button>
    </div>
    {service.error && <p role="alert" className="mt-2 break-words text-xs leading-5 text-bad">{service.error}</p>}
  </aside>;
}
