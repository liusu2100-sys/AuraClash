import { describe, expect, it } from 'vitest';
import { dialerChain, isGroup, mainGroup, orderedGroups, proxyRouteKey, resolveChain } from './proxies';
import type { ProxyItem } from './types';

const item = (name: string, type: string, extra: Partial<ProxyItem> = {}): ProxyItem => ({ name, type, history: [], ...extra });
const table = (...list: ProxyItem[]) => Object.fromEntries(list.map((p) => [p.name, p]));

describe('策略组', () => {
  it('按 GLOBAL 的顺序排列，隐藏组不显示，遗漏的组补在后面', () => {
    const p = table(
      item('GLOBAL', 'Selector', { all: ['Auto', 'A', 'Hidden', 'Main'] }),
      item('Main', 'Selector', { all: ['A'] }),
      item('Auto', 'URLTest', { all: ['A'] }),
      item('Hidden', 'Selector', { all: ['A'], hidden: true }),
      item('Extra', 'Fallback', { all: ['A'] }),
      item('A', 'Shadowsocks'),
    );
    expect(orderedGroups(p).map((g) => g.name)).toEqual(['Auto', 'Main', 'Extra']);
    expect(orderedGroups(p, true).map((g) => g.name)).toEqual(['Auto', 'Main', 'Extra', 'GLOBAL']);
  });

  it('带 all 字段的未知类型也算组，普通节点和空值不算', () => {
    expect(isGroup(item('X', 'Future', { all: [] }))).toBe(true);
    expect(isGroup(item('A', 'Vmess'))).toBe(false);
    expect(isGroup(undefined)).toBe(false);
  });

  it('主策略组优先取名称像「节点选择」的手动组，否则取第一个手动组', () => {
    const named = table(item('流媒体', 'Selector', { all: [] }), item('🚀 节点选择', 'Selector', { all: [] }));
    expect(mainGroup(named)?.name).toBe('🚀 节点选择');
    const plain = table(item('Auto', 'URLTest', { all: [] }), item('流媒体', 'Selector', { all: [] }));
    expect(mainGroup(plain)?.name).toBe('流媒体');
    expect(mainGroup(table(item('A', 'Vmess')))).toBeUndefined();
  });
});

describe('链路解析', () => {
  it('出口身份包含嵌套组和所有前置跳，但忽略延迟采样', () => {
    const p = table(item('G', 'Selector', { now: 'Land', all: [] }), item('Land', 'Vless', { 'dialer-proxy': 'Jump' }),
      item('Jump', 'Selector', { now: 'A', all: [] }), item('A', 'Trojan'), item('B', 'Trojan'));
    const before = proxyRouteKey(p, 'G');
    p.A.history = [{ delay: 99, time: 'now' }];
    expect(proxyRouteKey(p, 'G')).toBe(before);
    p.Jump.now = 'B';
    expect(proxyRouteKey(p, 'G')).not.toBe(before);
    p.B['dialer-proxy'] = 'G';
    expect(() => proxyRouteKey(p, 'G')).not.toThrow();
  });
  it('沿 now 解析到最终节点', () => {
    const p = table(item('G', 'Selector', { now: 'Sub', all: [] }), item('Sub', 'URLTest', { now: 'A', all: [] }), item('A', 'Trojan'));
    expect(resolveChain(p, 'G')).toEqual(['G', 'Sub', 'A']);
  });

  it('组之间循环引用时不会死循环', () => {
    const p = table(item('X', 'Selector', { now: 'Y', all: [] }), item('Y', 'Selector', { now: 'X', all: [] }));
    expect(resolveChain(p, 'X')).toEqual(['X', 'Y']);
  });

  it('节点不存在时只返回名称本身', () => {
    expect(resolveChain({}, 'gone')).toEqual(['gone']);
  });

  it('前置代理解析到实际节点，没有前置时为空', () => {
    const p = table(item('Land', 'Vless', { 'dialer-proxy': 'Jump' }), item('Jump', 'Selector', { now: 'A', all: [] }), item('A', 'Trojan'));
    expect(dialerChain(p, 'Land')).toEqual(['Jump', 'A']);
    expect(dialerChain(p, 'A')).toEqual([]);
  });
});
