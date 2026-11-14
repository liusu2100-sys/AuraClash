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

describe('大组解锁检测', () => {
  it('按 128 个节点分批、去除重复名称，并保留每批结果', async () => {
    const probe = vi.fn(async (names: string[]) => Object.fromEntries(names.map((name) => [name, [{ service: 'claude', status: 'ok' }]])));
    useApp.setState({ backend: backend({ probe }), probes: {} });
    const names = Array.from({ length: 257 }, (_, i) => `N${i}`);
    await useApp.getState().probe([...names, 'N0']);
    expect(probe.mock.calls.map(([batch]) => batch.length)).toEqual([128, 128, 1]);
    expect(Object.keys(useApp.getState().probes)).toHaveLength(257);
    expect(useApp.getState().probing.size).toBe(0);
  });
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

describe('经过验证的代理会话', () => {
  it('从异常状态重试时立即清零旧时长，等待原生连接确认', async () => {
    let resolve!: (value: unknown) => void;
    useApp.setState({ connection: { ...initial.connection, phase: 'error', elapsedSeconds: 123 }, backend: backend({ connectProxy: vi.fn(() => new Promise(r => { resolve = r; })), getSettings: vi.fn().mockResolvedValue({}) }) });
    const pending = useApp.getState().toggleConnection();
    expect(useApp.getState().connection).toMatchObject({ phase: 'connecting', elapsedSeconds: 0 });
    resolve({ ...initial.connection, phase: 'connected', revision: 1 });
    await pending;
  });
  it('原生已经连接时仍可恢复，不制造高于原生的虚假 revision', async () => {
    const native = { ...initial.connection, phase: 'connected', revision: 4, node: 'HK' };
    useApp.setState({ connection: { ...initial.connection, phase: 'error', revision: 4 }, backend: backend({ connectProxy: vi.fn().mockResolvedValue(native), getSettings: vi.fn().mockResolvedValue({}) }) });
    await useApp.getState().toggleConnection();
    expect(useApp.getState().connection).toEqual(native);
  });
  it('设置元数据读取失败不覆盖原生已确认的连接状态', async () => {
    useApp.setState({ backend: backend({ connectProxy: vi.fn().mockResolvedValue({ ...initial.connection, phase: 'connected', revision: 1, node: 'HK' }), getSettings: vi.fn().mockRejectedValue('metadata unavailable') }) });
    await useApp.getState().toggleConnection();
    expect(useApp.getState().connection.phase).toBe('connected');
  });
  it('启动调用连接 API，不以启动内核或保存代理设置代替连接确认', async () => {
    const connectProxy = vi.fn().mockResolvedValue({ ...initial.connection, phase: 'connected', revision: 1, node: 'HK' });
    const restartCore = vi.fn();
    const patchSettings = vi.fn();
    useApp.setState({ backend: backend({ connectProxy, restartCore, patchSettings, getSettings: vi.fn().mockResolvedValue({}) }) });
    const pending = useApp.getState().toggleConnection();
    expect(useApp.getState().connection.phase).toBe('connecting');
    await pending;
    expect(useApp.getState().connection.phase).toBe('connected');
    expect(connectProxy).toHaveBeenCalledOnce();
    expect(restartCore).not.toHaveBeenCalled();
    expect(patchSettings).not.toHaveBeenCalled();
  });
  it('取消连接后丢弃旧连接的迟到状态和错误', async () => {
    let fail!: (error: unknown) => void;
    const connectProxy = vi.fn(() => new Promise((_, reject) => { fail = reject; }));
    const disconnected = { ...initial.connection, revision: 2 };
    useApp.setState({ backend: backend({ connectProxy, disconnectProxy: vi.fn().mockResolvedValue(disconnected), getSettings: vi.fn().mockResolvedValue({}) }) });
    const first = useApp.getState().toggleConnection();
    const second = useApp.getState().toggleConnection();
    useApp.getState().acceptConnection({ ...initial.connection, phase: 'connected', revision: 1 });
    expect(useApp.getState().connection.phase).toBe('disconnecting');
    await second;
    fail('旧请求超时');
    await first;
    useApp.getState().acceptConnection({ ...initial.connection, phase: 'connected', revision: 1 });
    expect(useApp.getState().connection).toEqual(disconnected);
  });
  it('连接失败不开始计时', async () => {
    useApp.setState({ backend: backend({ connectProxy: vi.fn().mockResolvedValue({ ...initial.connection, phase: 'error', revision: 1, error: '节点不可达' }), getSettings: vi.fn().mockResolvedValue({}) }) });
    await useApp.getState().toggleConnection();
    expect(useApp.getState().connection).toMatchObject({ phase: 'error', elapsedSeconds: 0, error: '节点不可达' });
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
  it('停止过程中的重复点击不会重复发请求', async () => {
    let finish!: (value: { running: boolean; starting: boolean }) => void;
    const stopCore = vi.fn(() => new Promise((resolve) => { finish = resolve; }));
    useApp.setState({ backend: backend({ stopCore }) });
    const pending = useApp.getState().toggleCore();
    expect(useApp.getState().coreBusy).toBe(true);
    await useApp.getState().toggleCore();
    await expect(useApp.getState().setSystemProxy(false)).resolves.toBe(false);
    expect(stopCore).toHaveBeenCalledOnce();
    finish({ running: false, starting: false });
    await pending;
    expect(useApp.getState().coreBusy).toBe(false);
  });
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

describe('代理连接与内核独立', () => {
  it('连接和断开只修改系统代理，不调用内核启停', async () => {
    let settings = { systemProxy: false, tunEnabled: true } as Settings;
    const patchSettings = vi.fn(async (patch: Partial<Settings>) => (settings = { ...settings, ...patch }));
    const restartCore = vi.fn();
    const stopCore = vi.fn();
    useApp.setState({ settings, backend: backend({ patchSettings, restartCore, stopCore, runtimeInfo: vi.fn().mockResolvedValue({}) }) });
    await expect(useApp.getState().setSystemProxy(true)).resolves.toBe(true);
    await expect(useApp.getState().setSystemProxy(false)).resolves.toBe(true);
    expect(patchSettings.mock.calls.map(([patch]) => patch)).toEqual([{ systemProxy: true }, { systemProxy: false }]);
    expect(restartCore).not.toHaveBeenCalled();
    expect(stopCore).not.toHaveBeenCalled();
    expect(useApp.getState().status.running).toBe(true);
    expect(useApp.getState().settings?.tunEnabled).toBe(true);
    expect(useApp.getState().proxyBusy).toBe(false);
  });

  it('内核停止时连接被拒绝，不隐式启动内核', async () => {
    const patchSettings = vi.fn();
    const restartCore = vi.fn();
    useApp.setState({ status: { running: false, starting: false }, backend: backend({ patchSettings, restartCore }) });
    await expect(useApp.getState().setSystemProxy(true)).resolves.toBe(false);
    expect(patchSettings).not.toHaveBeenCalled();
    expect(restartCore).not.toHaveBeenCalled();
  });

  it('代理设置失败后恢复原状态并解除忙状态', async () => {
    const settings = { systemProxy: false } as Settings;
    useApp.setState({ settings, backend: backend({ patchSettings: vi.fn().mockRejectedValue('权限不足'), getSettings: vi.fn().mockResolvedValue(settings) }) });
    await expect(useApp.getState().setSystemProxy(true)).resolves.toBe(false);
    expect(useApp.getState().settings?.systemProxy).toBe(false);
    expect(useApp.getState().proxyBusy).toBe(false);
  });
});
