import { useCallback, useEffect, useState } from 'react';
import { useApp } from '../store/app';
import type { ProtectionStatus } from './types';

export const protectionPhases = { disabled: '未开启', configured: '规则已配置 · 代理未接管', active: '专用线路已启用', blocked: '等待重新核验 · 规则拒绝', 'recovery-needed': '恢复未完成' } as const;

export function useProtection() {
  const backend = useApp(s => s.backend);
  const [status, setStatus] = useState<ProtectionStatus | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState<'enabling' | 'restoring' | null>(null);
  const refresh = useCallback(async () => {
    if (!backend) return;
    try { setStatus(await backend.protectionStatus()); setError(''); }
    catch { setError('无法读取专用线路状态，请重试'); }
  }, [backend]);
  useEffect(() => {
    let live = true;
    const update = (value: ProtectionStatus) => { if (live) setStatus(value); };
    void backend?.protectionStatus().then(update).catch(() => { if (live) setError('无法读取专用线路状态，请重试'); });
    const stop = backend?.onEvent<ProtectionStatus>('protection-changed', update);
    const timer = setInterval(() => { if (live) void refresh(); }, 5000);
    return () => { live = false; clearInterval(timer); stop?.(); };
  }, [backend, refresh]);
  const toggle = async (node: string, enabled: boolean, strict = status?.strictEnabled ?? false, resetConnections = false) => {
    if (!backend || busy) return;
    setBusy(enabled ? 'enabling' : 'restoring'); setError('');
    try {
      setStatus(enabled ? strict ? await backend.enableProtection(node, true, resetConnections) : await backend.enableProtection(node, false) : await backend.disableProtection());
    } catch (e) {
      setError(String(e));
      try { setStatus(await backend.protectionStatus()); } catch { /* Keep the last confirmed state. */ }
    } finally {
      setBusy(null);
      try { useApp.setState({ settings: await backend.getSettings() }); } catch { /* A later event can refresh settings. */ }
      void useApp.getState().refreshProxies();
      void useApp.getState().refreshRules();
    }
  };
  const disableStrict = async () => {
    if (!backend || busy) return;
    setBusy('restoring'); setError('');
    try { setStatus(await backend.disableStrictProtection()); }
    catch (e) { setError(String(e)); try { setStatus(await backend.protectionStatus()); } catch { /* Preserve confirmed state. */ } }
    finally { setBusy(null); void useApp.getState().refreshRules(); void useApp.getState().refreshProxies(); }
  };
  return { status, busy, error, refresh, toggle, disableStrict };
}
