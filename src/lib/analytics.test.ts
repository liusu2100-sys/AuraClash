import { describe, expect, it } from 'vitest';
import { aggregateByProcess, matchRuleIndex, registrableDomain, suggestRule, withSpeeds } from './analytics';
import type { Connection, LiveConnection, RuleItem } from './types';

const conn = (id: string, extra: Record<string, unknown> = {}, meta: Record<string, unknown> = {}) =>
  ({ id, download: 0, upload: 0, chains: ['A', 'Proxy'], rule: 'MATCH', rulePayload: '', metadata: { host: '', destinationIP: '1.2.3.4', ...meta }, ...extra }) as unknown as Connection;
const live = (c: Connection, down = 0, up = 0) => ({ ...c, downloadSpeed: down, uploadSpeed: up }) as LiveConnection;
const rule = (index: number, type: string, payload: string, proxy: string, disabled = false) => ({ index, type, payload, proxy, extra: { disabled } }) as unknown as RuleItem;

describe('实时速率', () => {
  it('按时间差计算速率，新连接为 0', () => {
    const prev = new Map([['a', conn('a', { download: 100, upload: 10 })]]);
    const [a, b] = withSpeeds([conn('a', { download: 300, upload: 30 }), conn('b', { download: 999 })], prev, 2000);
    expect([a.downloadSpeed, a.uploadSpeed]).toEqual([100, 10]);
    expect(b.downloadSpeed).toBe(0);
  });

  it('计数回退时不出现负速率，时间差为 0 时不除零', () => {
    const prev = new Map([['a', conn('a', { download: 500 })]]);
    expect(withSpeeds([conn('a', { download: 100 })], prev, 1000)[0].downloadSpeed).toBe(0);
    expect(Number.isFinite(withSpeeds([conn('a', { download: 600 })], prev, 0)[0].downloadSpeed)).toBe(true);
  });
});

describe('按进程聚合', () => {
  it('累加同一进程的数据，主要域名取流量最大的，速率高者在前', () => {
    const list = [
      live(conn('1', { download: 10 }, { process: 'curl', host: 'a.com' }), 1),
      live(conn('2', { download: 90 }, { process: 'chrome', host: 'small.com' }), 5),
      live(conn('3', { download: 500 }, { process: 'chrome', host: 'big.com' }), 7),
    ];
    const [first, second] = aggregateByProcess(list);
    expect(first).toMatchObject({ process: 'chrome', connections: 2, downloadSpeed: 12, totalDownload: 590, topHost: 'big.com' });
    expect(second.process).toBe('curl');
  });

  it('没有进程名时取路径的文件名，再不行归为未知进程', () => {
    expect(aggregateByProcess([live(conn('1', {}, { processPath: 'C:\\Apps\\foo.exe' }))])[0].process).toBe('foo.exe');
    expect(aggregateByProcess([live(conn('2'))])[0].process).toBe('未知进程');
  });
});

describe('定位命中的规则', () => {
  const c = conn('1', { rule: 'DOMAIN', rulePayload: 'a.com', chains: ['A', 'Proxy'] });
  it('类型、内容、策略组都一致时优先', () => {
    expect(matchRuleIndex(c, [rule(1, 'DOMAIN', 'a.com', 'Other'), rule(2, 'DOMAIN', 'a.com', 'Proxy')])).toBe(2);
  });
  it('策略组对不上时退回第一条类型和内容一致的', () => {
    expect(matchRuleIndex(c, [rule(3, 'DOMAIN', 'a.com', 'Other'), rule(4, 'DOMAIN', 'a.com', 'Third')])).toBe(3);
  });
  it('跳过已禁用的规则，找不到时返回 -1', () => {
    expect(matchRuleIndex(c, [rule(5, 'DOMAIN', 'a.com', 'Proxy', true)])).toBe(-1);
  });
});

describe('一键改写规则', () => {
  const c = conn('1', {}, { host: 'www.example.com', destinationIP: '1.2.3.4', process: 'curl' });
  it('各种方式生成对应规则', () => {
    expect(suggestRule(c, 'P', 'domain')).toBe('DOMAIN,www.example.com,P');
    expect(suggestRule(c, 'P', 'suffix')).toBe('DOMAIN-SUFFIX,example.com,P');
    expect(suggestRule(c, 'P', 'process')).toBe('PROCESS-NAME,curl,P');
    expect(suggestRule(c, 'P', 'ip')).toBe('IP-CIDR,1.2.3.4/32,P,no-resolve');
  });
  it('IPv6 用 IP-CIDR6', () => {
    expect(suggestRule(conn('1', {}, { destinationIP: '2001:db8::1' }), 'P', 'ip')).toBe('IP-CIDR6,2001:db8::1/128,P,no-resolve');
  });
  it('缺少所需信息时不生成规则', () => {
    const empty = conn('1', {}, { host: '', destinationIP: '' });
    expect(suggestRule(empty, 'P', 'domain')).toBeNull();
    expect(suggestRule(empty, 'P', 'suffix')).toBeNull();
    expect(suggestRule(empty, 'P', 'process')).toBeNull();
    expect(suggestRule(empty, 'P', 'ip')).toBeNull();
  });
  it('后缀不能退到公共后缀，否则会分流整个 .com.cn 或 .co.uk', () => {
    expect(registrableDomain('www.foo.com.cn')).toBe('foo.com.cn');
    expect(registrableDomain('news.bbc.co.uk')).toBe('bbc.co.uk');
    expect(registrableDomain('a.b.example.com')).toBe('example.com');
    expect(registrableDomain('example.com')).toBe('example.com');
    expect(registrableDomain('foo.com.cn')).toBe('foo.com.cn');
    expect(registrableDomain('localhost')).toBe('localhost');
  });
});
