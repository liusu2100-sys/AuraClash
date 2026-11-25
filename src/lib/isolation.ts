// 严格隔离：状态的说法和操作。
// 三种状态（防直连、接管、代理）各说各的，哪个都不能代替另一个；没有读回确认的一律写“未确认”。

import { useCallback, useEffect, useState } from 'react';
import { useApp } from '../store/app';
import type { IsolationStatus } from './types';

export type Tone = 'good' | 'warn' | 'bad' | 'neutral';
export interface Line {
  text: string;
  tone: Tone;
}

export const guardLine = (v: IsolationStatus): Line =>
  ({ off: { text: '未启用', tone: 'neutral' }, confirmed: { text: '已确认', tone: 'good' }, unconfirmed: { text: '未确认', tone: 'bad' } } as const)[v.guard];

export const captureLine = (v: IsolationStatus): Line =>
  v.unknown ? { text: '未确认', tone: 'warn' } : ({ off: { text: '未接管', tone: 'neutral' }, ready: { text: '路由和 DNS 已接管', tone: 'good' }, broken: { text: '未接管', tone: 'warn' } } as const)[v.capture];

export const proxyLine = (v: IsolationStatus): Line =>
  v.unknown ? { text: '未确认', tone: 'warn' } : ({ unknown: { text: v.phase === 'active' ? '未检测' : '未运行', tone: 'neutral' }, ok: { text: '连接正常', tone: 'good' }, failed: { text: '连不通', tone: 'bad' } } as const)[v.proxy];

/** 一句话说清现在怎么样。不确定的往坏处说 */
export function summary(v: IsolationStatus): Line {
  if (!v.enabled) return { text: '未开启', tone: 'neutral' };
  if (v.unknown) return { text: '状态未确认：联系不上隔离服务，按仍在隔离处理', tone: 'bad' };
  if (v.otherOwner) return { text: '由这台电脑的另一个用户开启', tone: 'warn' };
  if (v.phase === 'arming') return { text: '正在开启', tone: 'warn' };
  if (v.phase === 'removing') return { text: '正在移除阻断规则', tone: 'warn' };
  // 说开着、阶段却是空闲，是互相矛盾的状态，也按未确认
  if (v.guard !== 'confirmed' || v.phase === 'idle') return { text: '防直连未确认', tone: 'bad' };
  if (v.phase === 'disabling') return { text: '正在关闭，公网仍然阻断', tone: 'warn' };
  if (v.phase === 'activating') return { text: '公网已阻断，正在启动代理', tone: 'warn' };
  if (v.suspended) return { text: '代理已暂停，公网已阻断', tone: 'warn' };
  if (v.phase === 'blocked') return { text: '公网已阻断，代理没有运行', tone: 'warn' };
  if (v.capture !== 'ready') return { text: '公网已阻断，路由和 DNS 没有接管', tone: 'warn' };
  if (v.proxy === 'failed') return { text: '代理不可用，公网已阻断', tone: 'warn' };
  if (v.proxy === 'unknown') return { text: '已隔离，正在检测代理', tone: 'warn' };
  return { text: '已隔离，代理正常', tone: 'good' };
}

/** 没验收过的能力，界面要写明 */
export function unverified(v: IsolationStatus): string[] {
  const all: [boolean, string][] = [[v.coverage.runtime, '防直连'], [v.coverage.boot, '开机阶段'], [v.coverage.networkChange, '切换网络'], [v.coverage.sleep, '睡眠唤醒']];
  return all.filter(([ok]) => !ok).map(([, name]) => name);
}

/** “22, 5900”→ 端口列表。写错返回 null */
export function parsePorts(text: string): number[] | null {
  const parts = text.split(/[\s,，、;；]+/).filter(Boolean);
  if (parts.some((p) => !/^\d{1,5}$/.test(p))) return null;
  const ports = [...new Set(parts.map(Number))];
  return ports.every((p) => p >= 1 && p <= 65535) ? ports.sort((a, b) => a - b) : null;
}

export const formatMs = (ms: number) => (ms < 1000 ? `${ms} 毫秒` : `${(ms / 1000).toFixed(1)} 秒`);

export function useIsolation() {
  const backend = useApp((s) => s.backend);
  const status = useApp((s) => s.isolation);
  const setIsolation = useApp((s) => s.setIsolation);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const running = busy || !!status?.running;
  const refresh = useCallback(async () => {
    try {
      if (backend) setIsolation(await backend.isolationStatus());
    } catch {
      // 保留上次的状态，后端会自己标成未确认
    }
  }, [backend, setIsolation]);
  useEffect(() => {
    void refresh();
    const timer = setInterval(() => void refresh(), running ? 1000 : 5000);
    return () => clearInterval(timer);
  }, [refresh, running]);
  /** 返回是否成功 */
  const perform = async (work: (b: NonNullable<typeof backend>) => Promise<IsolationStatus>): Promise<boolean> => {
    if (!backend || busy) return false;
    setBusy(true);
    setError('');
    try {
      setIsolation(await work(backend));
      return true;
    } catch (e) {
      setError(String((e as Error)?.message ?? e));
      await refresh();
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { status, busy: running, error, refresh, perform };
}
