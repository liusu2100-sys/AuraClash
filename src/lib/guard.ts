import { useEffect, useState } from 'react';
import type { GuardStatus } from './types';
import { useApp } from '../store/app';

export function useGuard() {
  const backend = useApp(s => s.backend);
  const [status, setStatus] = useState<GuardStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    const refresh = () => void backend?.guardServiceStatus().then(s => { if (live) setStatus(s); }).catch(() => { if (live) setError('无法确认系统助手状态'); });
    refresh();
    const stop = backend?.onEvent<GuardStatus>('guard-changed', s => { if (live) setStatus(s); });
    const timer = setInterval(refresh, 5000);
    return () => { live = false; stop?.(); clearInterval(timer); };
  }, [backend]);
  const perform = async (action: 'install' | 'recover' | 'uninstall') => {
    if (!backend || busy) return;
    setBusy(true); setError('');
    try {
      const operation = { install: backend.installGuardService, recover: backend.recoverGuardService, uninstall: backend.uninstallGuardService }[action];
      setStatus(await operation());
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  };
  return { status, busy, error, perform };
}
