import { describe, expect, it } from 'vitest';
import { formatBytes, latencyLevel, formatDuration, daysUntil } from './format';
import { detectRegion, flagToCode, stripFlag } from './region';
import { matchRuleIndex, aggregateByProcess, withSpeeds } from './analytics';
import type { Connection, RuleItem } from './types';

describe('format', () => {
  it('formats bytes', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(150 * 1024 * 1024)).toBe('150 MB');
  });
  it('classifies latency', () => {
    expect(latencyLevel(0)).toBe('none');
    expect(latencyLevel(80)).toBe('good');
    expect(latencyLevel(300)).toBe('ok');
    expect(latencyLevel(900)).toBe('bad');
  });
  it('formats duration', () => {
    expect(formatDuration(Date.now() - 65_000)).toBe('1分5秒');
    expect(daysUntil(0)).toBeNull();
  });
});

describe('region', () => {
  it('detects regions', () => {
    expect(detectRegion('🇭🇰 HK-01 IEPL [主力]')).toBe('hk');
    expect(detectRegion('日本 东京 02')).toBe('jp');
    expect(detectRegion('UK London')).toBe('gb');
    expect(detectRegion('BUSINESS')).toBeNull();
    expect(detectRegion('印度尼西亚 01')).toBe('id');
    expect(flagToCode('🇺🇸')).toBe('us');
    expect(stripFlag('🇭🇰 HK-01')).toBe('HK-01');
  });
});

const conn = (id: string, process: string, download: number, rule = 'DomainSuffix', payload = 'a.com', chains = ['HK', 'Proxy']): Connection => ({
  id,
  metadata: { network: 'tcp', type: 'HTTP', sourceIP: '', destinationIP: '', sourcePort: '1', destinationPort: '443', host: 'a.com', process },
  upload: 0,
  download,
  start: new Date().toISOString(),
  chains,
  rule,
  rulePayload: payload,
});

describe('analytics', () => {
  it('computes speeds by diffing snapshots', () => {
    const prev = new Map([['1', conn('1', 'chrome', 1000)]]);
    const live = withSpeeds([conn('1', 'chrome', 3000), conn('2', 'curl', 500)], prev, 1000);
    expect(live[0].downloadSpeed).toBe(2000);
    expect(live[1].downloadSpeed).toBe(0);
  });
  it('aggregates by process', () => {
    const live = withSpeeds([conn('1', 'chrome', 10), conn('2', 'chrome', 20), conn('3', 'curl', 5)], new Map(), 1000);
    const agg = aggregateByProcess(live);
    expect(agg[0].process).toBe('chrome');
    expect(agg[0].connections).toBe(2);
    expect(agg[0].totalDownload).toBe(30);
  });
  it('maps connection to rule index', () => {
    const rules: RuleItem[] = [
      { index: 0, type: 'DomainSuffix', payload: 'a.com', proxy: 'Other', size: -1 },
      { index: 1, type: 'DomainSuffix', payload: 'a.com', proxy: 'Proxy', size: -1 },
      { index: 2, type: 'Match', payload: '', proxy: 'Proxy', size: -1 },
    ];
    expect(matchRuleIndex(conn('1', 'x', 0), rules)).toBe(1);
    expect(matchRuleIndex(conn('2', 'x', 0, 'Match', ''), rules)).toBe(2);
    expect(matchRuleIndex(conn('3', 'x', 0, 'GeoSite', 'cn'), rules)).toBe(-1);
  });
});
