import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Backend } from './backend';
import type { IPInfo } from './types';
import { useExitIp } from './useExitIp';

afterEach(cleanup);

function deferred() {
  let resolve!: (info: IPInfo) => void;
  const promise = new Promise<IPInfo>((done) => { resolve = done; });
  return { promise, resolve: (ip: string) => resolve({ ip } as IPInfo) };
}

describe('出口 IP 查询', () => {
  it('同组切换节点时清除旧 IP，较晚返回的旧查询不能覆盖新结果', async () => {
    const first = deferred();
    const second = deferred();
    const ipInfo = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const backend = { ipInfo } as unknown as Backend;
    const { result, rerender } = renderHook(({ route }) => useExitIp(backend, true, 'Group', route), { initialProps: { route: 'Group/A' } });
    rerender({ route: 'Group/B' });
    expect(result.current.info).toBeNull();
    expect(result.current.loading).toBe(true);
    await act(async () => { second.resolve('203.0.113.2'); });
    expect(result.current.info?.ip).toBe('203.0.113.2');
    await act(async () => { first.resolve('203.0.113.1'); });
    expect(result.current.info?.ip).toBe('203.0.113.2');
    expect(ipInfo).toHaveBeenCalledTimes(2);
  });

  it('配置版本变化和手动刷新都重新查询，并在停止后隐藏结果', async () => {
    const ipInfo = vi.fn().mockResolvedValue({ ip: '203.0.113.1' } as IPInfo);
    const backend = { ipInfo } as unknown as Backend;
    const { result, rerender } = renderHook(({ revision, running }) => useExitIp(backend, running, 'Group', `Group/A/${revision}`), { initialProps: { revision: 0, running: true } });
    await waitFor(() => expect(result.current.info?.ip).toBe('203.0.113.1'));
    rerender({ revision: 1, running: true });
    await waitFor(() => expect(ipInfo).toHaveBeenCalledTimes(2));
    await act(async () => { result.current.refresh(); });
    expect(ipInfo).toHaveBeenCalledTimes(3);
    rerender({ revision: 1, running: false });
    expect(result.current.info).toBeNull();
    expect(result.current.loading).toBe(false);
    rerender({ revision: 1, running: true });
    await waitFor(() => expect(ipInfo).toHaveBeenCalledTimes(4));
  });

  it('重启后的待查结果不能复用之前的出口', async () => {
    const first = deferred();
    const second = deferred();
    const ipInfo = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const backend = { ipInfo } as unknown as Backend;
    const { result, rerender } = renderHook(({ running }) => useExitIp(backend, running, 'Group', 'A'), { initialProps: { running: true } });
    rerender({ running: false });
    await act(async () => { first.resolve('203.0.113.1'); });
    expect(result.current.info).toBeNull();
    rerender({ running: true });
    expect(result.current.info).toBeNull();
    await act(async () => { second.resolve('203.0.113.2'); });
    expect(result.current.info?.ip).toBe('203.0.113.2');
  });
});
