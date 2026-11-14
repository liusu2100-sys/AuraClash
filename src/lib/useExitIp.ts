import { useEffect, useState } from 'react';
import type { Backend } from './backend';
import type { IPInfo } from './types';

/** 只展示与当前链路和配置匹配的结果；旧查询晚返回时不会覆盖新出口。 */
export function useExitIp(backend: Backend | null, running: boolean, proxy: string, route: string) {
  const [refreshId, setRefreshId] = useState(0);
  const request = JSON.stringify([proxy, route, refreshId]);
  const [state, setState] = useState<{ backend: Backend; request: string; info: IPInfo | null; loading: boolean } | null>(null);

  useEffect(() => {
    if (!backend || !running) {
      setState(null);
      return;
    }
    let active = true;
    setState({ backend, request, info: null, loading: true });
    void backend.ipInfo(proxy).then(
      (info) => active && setState({ backend, request, info, loading: false }),
      () => active && setState({ backend, request, info: null, loading: false }),
    );
    return () => { active = false; };
  }, [backend, running, proxy, request]);

  const current = running && state?.backend === backend && state.request === request ? state : null;
  return {
    info: current?.info ?? null,
    loading: !!backend && running && (current?.loading ?? true),
    refresh: () => setRefreshId((id) => id + 1),
  };
}
