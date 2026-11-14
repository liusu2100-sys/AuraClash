import { Shield } from 'lucide-react';
import { useApp } from '../store/app';
import { useProtection, protectionPhases } from '../lib/protection';

export function ProtectionSummary() {
  const { status } = useProtection();
  const go = useApp(s => s.go);
  if (!status?.enabled) return null;
  return <button type="button" onClick={() => go('safety')} className="col-span-12 flex w-fit max-w-full items-center gap-1.5 text-xs text-muted">
    <Shield className="size-3.5 shrink-0 text-accent" /><span className="truncate">Claude · {protectionPhases[status.phase]}</span>
  </button>;
}
