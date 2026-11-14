// 代理/策略组派生数据

import { create } from 'zustand';
import type { ProxyItem } from './types';

const GROUP_TYPES = new Set(['Selector', 'URLTest', 'Fallback', 'LoadBalance', 'Relay', 'Smart']);

export const isGroup = (p?: ProxyItem) => !!p && (GROUP_TYPES.has(p.type) || Array.isArray(p.all));

/** 按配置顺序返回策略组（GLOBAL.all 保留了配置中的顺序） */
export function orderedGroups(proxies: Record<string, ProxyItem>, includeGlobal = false): ProxyItem[] {
  const global = proxies.GLOBAL;
  const order = global?.all ?? Object.keys(proxies);
  const groups = order.map((n) => proxies[n]).filter((p) => isGroup(p) && !p.hidden);
  const seen = new Set(groups.map((g) => g.name));
  for (const p of Object.values(proxies)) if (isGroup(p) && !seen.has(p.name) && p.name !== 'GLOBAL' && !p.hidden) groups.push(p);
  if (includeGlobal && global) groups.push(global);
  return groups;
}

/** 沿 now 字段解析到最终节点：组 → 子组 → 节点 */
export function resolveChain(proxies: Record<string, ProxyItem>, name: string): string[] {
  const chain: string[] = [];
  let cur: string | undefined = name;
  const seen = new Set<string>();
  while (cur && !seen.has(cur) && chain.length < 10) {
    seen.add(cur);
    chain.push(cur);
    const p: ProxyItem | undefined = proxies[cur];
    cur = isGroup(p) ? p?.now : undefined;
  }
  return chain;
}

/** 节点的 dialer-proxy 前置链（前置组再解析到节点） */
export function dialerChain(proxies: Record<string, ProxyItem>, node: string): string[] {
  const d = proxies[node]?.['dialer-proxy'];
  if (!d) return [];
  return resolveChain(proxies, d);
}

/** 当前出口及所有前置跳的身份，用于出口查询失效；不受测速历史刷新影响。 */
export function proxyRouteKey(proxies: Record<string, ProxyItem>, name: string): string {
  const seen = new Set<string>();
  const visit = (current: string, depth: number): unknown => {
    if (seen.has(current) || depth >= 32) return current;
    seen.add(current);
    const p = proxies[current];
    return [current, p?.type, p?.['provider-name'], p?.now ? visit(p.now, depth + 1) : null,
      p?.['dialer-proxy'] ? visit(p['dialer-proxy'], depth + 1) : null];
  };
  return JSON.stringify(visit(name, 0));
}

export function mainGroup(proxies: Record<string, ProxyItem>): ProxyItem | undefined {
  const groups = orderedGroups(proxies).filter((g) => g.type === 'Selector');
  return groups.find((g) => /节点选择|Proxy|PROXY|代理|🚀/.test(g.name)) ?? groups[0];
}

export const GROUP_TYPE_LABEL: Record<string, string> = {
  Selector: '手动选择',
  URLTest: '自动测速',
  Fallback: '故障转移',
  LoadBalance: '负载均衡',
  Relay: '链式',
  Smart: '智能',
};

export const PROTOCOL_LABEL: Record<string, string> = {
  Shadowsocks: 'SS',
  ShadowsocksR: 'SSR',
  Vmess: 'VMess',
  Vless: 'VLESS',
  Trojan: 'Trojan',
  Hysteria: 'Hysteria',
  Hysteria2: 'Hysteria2',
  Tuic: 'TUIC',
  WireGuard: 'WireGuard',
  Socks5: 'SOCKS5',
  Http: 'HTTP',
  AnyTLS: 'AnyTLS',
  Ssh: 'SSH',
  Direct: '直连',
  Reject: '拒绝',
};

/** 代理页当前聚焦的策略组（概览页点击跳转用） */
export const useProxyFocus = create<{ group: string; set: (g: string) => void }>((set) => ({ group: '', set: (group) => set({ group }) }));
