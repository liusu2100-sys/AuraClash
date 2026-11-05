import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useApp } from './app';
import type { Backend } from '../lib/backend';
import type { ProxyItem, Settings } from '../lib/types';

const node = (name: string, extra: Partial<ProxyItem> = {}): ProxyItem => ({ name, type: 'Trojan', history: [], ...extra });
const backend = (over: Partial<Record<keyof Backend, unknown>> = {}) => ({ kind: 'mock', ...over }) as unknown as Backend;
const initial = useApp.getState();

beforeEach(() => {
  vi.useFakeTimers();
  useApp.setState({ ...initial, proxies: {}, toasts: [], testing: new Set(), probing: new Set(), status: { running: true, starting: false } }, true);
});
afterEach(() => {
  vi.useRealTimers();
});

describe('提示', () => {
  it('最多保留 4 条，普通提示 3.2 秒后消失，错误 6 秒后消失', () => {
    const { toast } = useApp.getState();
    for (const t of ['1', '2', '3', '4', '5']) toast('info', t);
    expect(useApp.getState().toasts.map((t) => t.text)).toEqual(['2', '3', '4', '5']);
    toast('error', '错误');
    vi.advanceTimersByTime(3300);
    expect(useApp.getState().toasts.map((t) => t.text)).toEqual(['错误']);
    vi.advanceTimersByTime(3000);
    expect(useApp.getState().toasts).toEqual([]);
  });
});

describe('修改设置', () => {
  const settings = { mode: 'rule' } as Settings;
  it('后端拒绝时提示错误，并恢复成后端保存的值', async () => {
    const patchSettings = vi.fn().mockRejectedValue('端口被占用');
    const getSettings = vi.fn().mockResolvedValue(settings);
    useApp.setState({ backend: backend({ patchSettings, getSettings }), settings });
    const pending = useApp.getState().patchSettings({ mode: 'global' });
    expect(useApp.getState().settings?.mode).toBe('global');
    await expect(pending).resolves.toBe(false);
    expect(useApp.getState().settings?.mode).toBe('rule');
    expect(useApp.getState().toasts[0]).toMatchObject({ kind: 'error', text: '端口被占用' });
  });

  it('连读取设置也失败时退回改动前的值', async () => {
    useApp.setState({ backend: backend({ patchSettings: vi.fn().mockRejectedValue('x'), getSettings: vi.fn().mockRejectedValue('y') }), settings });
    await useApp.getState().patchSettings({ mode: 'direct' });
    expect(useApp.getState().settings?.mode).toBe('rule');
  });

  it('改系统代理后刷新运行信息', async () => {
    const runtimeInfo = vi.fn().mockResolvedValue({ systemProxyActive: true });
    useApp.setState({ backend: backend({ patchSettings: vi.fn().mockResolvedValue({ ...settings, systemProxy: true }), runtimeInfo }), settings });
    await expect(useApp.getState().patchSettings({ systemProxy: true })).resolves.toBe(true);
    expect(runtimeInfo).toHaveBeenCalledOnce();
    expect(useApp.getState().info).toMatchObject({ systemProxyActive: true });
  });
});

describe('节点数据', () => {
  it('内核运行时读内核，读不到就退回订阅配置', async () => {
    const getProxies = vi.fn().mockRejectedValue('未就绪');
    const profileProxies = vi.fn().mockResolvedValue({ A: node('A') });
    useApp.setState({ backend: backend({ getProxies, profileProxies }) });
    await useApp.getState().refreshProxies();
    expect(useApp.getState().proxies.A).toBeDefined();
  });

  it('内核停止后从配置读，保留已选节点和测速历史；已选节点不存在时不保留', async () => {
    const history = [{ time: 't', delay: 42 }];
    useApp.setState({
      status: { running: false, starting: false },
      proxies: { G: node('G', { all: ['A', 'B'], now: 'B' }), H: node('H', { all: ['A'], now: 'gone' }), A: node('A', { history }) },
      backend: backend({ profileProxies: vi.fn().mockResolvedValue({ G: node('G', { all: ['A', 'B'], now: 'A' }), H: node('H', { all: ['A'], now: 'A' }), A: node('A') }) }),
    });
    await useApp.getState().refreshProxies();
    const p = useApp.getState().proxies;
    expect(p.G.now).toBe('B');
    expect(p.H.now).toBe('A');
    expect(p.A.history).toEqual(history);
  });

  it('切换节点失败时给出提示；内核没运行时只改本地，不调用内核', async () => {
    const selectProxy = vi.fn().mockRejectedValue('超时');
    const b = backend({ selectProxy, getProxies: vi.fn().mockResolvedValue({}), profileProxies: vi.fn().mockResolvedValue({}) });
    useApp.setState({ backend: b, proxies: { G: node('G', { all: ['A'] }) } });
    await useApp.getState().selectProxy('G', 'A');
    expect(useApp.getState().toasts[0].text).toContain('切换失败');

    selectProxy.mockClear();
    useApp.setState({ status: { running: false, starting: false }, proxies: { G: node('G', { all: ['A'] }) } });
    await useApp.getState().selectProxy('G', 'A');
    expect(selectProxy).not.toHaveBeenCalled();
  });

  it('内核没运行时测速走配置，结果写入历史并清除测速状态', async () => {
    const profileDelay = vi.fn().mockResolvedValue(88);
    useApp.setState({ status: { running: false, starting: false }, backend: backend({ profileDelay }), proxies: { A: node('A') } });
    await useApp.getState().testNodes(['A']);
    const s = useApp.getState();
    expect(s.proxies.A.history.at(-1)?.delay).toBe(88);
    expect(s.testing.size).toBe(0);
  });

  it('解锁检测：内核没运行时只提示，失败时清除检测状态', async () => {
    const probe = vi.fn().mockRejectedValue('断开');
    useApp.setState({ status: { running: false, starting: false }, backend: backend({ probe }) });
    await useApp.getState().probe(['A']);
    expect(probe).not.toHaveBeenCalled();

    useApp.setState({ status: { running: true, starting: false } });
    await useApp.getState().probe(['A']);
    expect(useApp.getState().toasts.at(-1)?.text).toContain('解锁检测失败');
    expect(useApp.getState().probing.size).toBe(0);
  });
});

describe('启停内核', () => {
  it('启动失败时结束「启动中」状态并提示', async () => {
    useApp.setState({ status: { running: false, starting: false }, backend: backend({ restartCore: vi.fn().mockRejectedValue('启动失败') }) });
    await useApp.getState().toggleCore();
    expect(useApp.getState().status.starting).toBe(false);
    expect(useApp.getState().toasts[0]).toMatchObject({ kind: 'error', text: '启动失败' });
  });

  it('运行中点击是停止，不会再启动', async () => {
    const restartCore = vi.fn();
    const stopCore = vi.fn().mockResolvedValue({ running: false, starting: false });
    useApp.setState({ backend: backend({ stopCore, restartCore }) });
    await useApp.getState().toggleCore();
    expect(stopCore).toHaveBeenCalledOnce();
    expect(restartCore).not.toHaveBeenCalled();
    expect(useApp.getState().toasts[0].text).toBe('内核已停止');
  });
});
