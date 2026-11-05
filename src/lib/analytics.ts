// 连接数据的派生计算：速率、按进程聚合、规则序号定位

import type { Connection, LiveConnection, RuleItem } from './types';
import { processLabel } from './format';

/** 对比上一次快照计算每条连接的实时速率（字节/秒） */
export function withSpeeds(conns: Connection[], prev: Map<string, Connection>, elapsedMs: number): LiveConnection[] {
  const sec = Math.max(elapsedMs, 1) / 1000;
  return conns.map((c) => {
    const p = prev.get(c.id);
    return {
      ...c,
      downloadSpeed: p ? Math.max(0, (c.download - p.download) / sec) : 0,
      uploadSpeed: p ? Math.max(0, (c.upload - p.upload) / sec) : 0,
    };
  });
}

export interface ProcessStat {
  process: string;
  path?: string;
  connections: number;
  downloadSpeed: number;
  uploadSpeed: number;
  totalDownload: number;
  totalUpload: number;
  topHost: string;
  chains: string[];
}

/** 按发起进程聚合，速率高者在前 */
export function aggregateByProcess(conns: LiveConnection[]): ProcessStat[] {
  const map = new Map<string, ProcessStat & { hostBytes: Map<string, number> }>();
  for (const c of conns) {
    const name = processLabel(c.metadata.process, c.metadata.processPath) || '未知进程';
    let s = map.get(name);
    if (!s) {
      s = {
        process: name,
        path: c.metadata.processPath,
        connections: 0,
        downloadSpeed: 0,
        uploadSpeed: 0,
        totalDownload: 0,
        totalUpload: 0,
        topHost: '',
        chains: c.chains,
        hostBytes: new Map(),
      };
      map.set(name, s);
    }
    s.connections++;
    s.downloadSpeed += c.downloadSpeed;
    s.uploadSpeed += c.uploadSpeed;
    s.totalDownload += c.download;
    s.totalUpload += c.upload;
    const host = c.metadata.host || c.metadata.sniffHost || c.metadata.destinationIP;
    s.hostBytes.set(host, (s.hostBytes.get(host) ?? 0) + c.download + c.upload);
  }
  return [...map.values()]
    .map(({ hostBytes, ...s }) => {
      let best = '';
      let max = -1;
      for (const [h, b] of hostBytes) if (b > max) [best, max] = [h, b];
      return { ...s, topHost: best };
    })
    .sort((a, b) => b.downloadSpeed + b.uploadSpeed - (a.downloadSpeed + a.uploadSpeed) || b.totalDownload - a.totalDownload);
}

/**
 * 根据连接的 rule/rulePayload 与链路末端策略组，定位其命中的规则序号。
 * mihomo 不直接返回序号，这里取类型、内容、目标策略组都一致的第一条。
 */
export function matchRuleIndex(c: Connection, rules: RuleItem[]): number {
  const target = c.chains[c.chains.length - 1];
  let fallback = -1;
  for (const r of rules) {
    if (r.type !== c.rule || r.payload !== c.rulePayload) continue;
    if (r.extra?.disabled) continue;
    if (r.proxy === target) return r.index;
    if (fallback < 0) fallback = r.index;
  }
  return fallback;
}

// 国家顶级域名下常见的二级后缀，如 com.cn、co.uk、or.jp
const SECOND_LEVEL = new Set(['com', 'net', 'org', 'edu', 'gov', 'ac', 'co', 'or', 'ne', 'go']);

/** 取可注册域名。不能只留最后两段，否则 www.a.com.cn 会变成 com.cn，把所有 .com.cn 网站都分流过去 */
export function registrableDomain(host: string): string {
  const parts = host.split('.');
  const tld = parts[parts.length - 1];
  const sld = parts[parts.length - 2];
  const keep = tld?.length === 2 && SECOND_LEVEL.has(sld) ? 3 : 2;
  return parts.length > keep ? parts.slice(-keep).join('.') : host;
}

/** 生成“一键改写”用的规则：优先域名后缀，其次 IP，最后进程 */
export function suggestRule(c: Connection, target: string, by: 'domain' | 'suffix' | 'process' | 'ip'): string | null {
  const host = c.metadata.host || c.metadata.sniffHost;
  switch (by) {
    case 'domain':
      return host ? `DOMAIN,${host},${target}` : null;
    case 'suffix': {
      if (!host) return null;
      return `DOMAIN-SUFFIX,${registrableDomain(host)},${target}`;
    }
    case 'process': {
      const p = processLabel(c.metadata.process, c.metadata.processPath);
      return p ? `PROCESS-NAME,${p},${target}` : null;
    }
    case 'ip': {
      const ip = c.metadata.destinationIP;
      if (!ip) return null;
      return ip.includes(':') ? `IP-CIDR6,${ip}/128,${target},no-resolve` : `IP-CIDR,${ip}/32,${target},no-resolve`;
    }
  }
}
