// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend } from '../../lib/backend';
import type { IsolationCandidate, IsolationStatus, RuntimeInfo } from '../../lib/types';
import { parsePorts, summary, unverified } from '../../lib/isolation';
import { useApp } from '../../store/app';
import { ProxyConnectionPanel } from '../ProxyConnection';
import { IsolationBanner } from './banner';
import { IsolationPanel } from './panel';

const initial = useApp.getState();
const off: IsolationStatus = {
  available: true, reason: null, enabled: false, unknown: false, otherOwner: false, needsAuthorization: false, installable: false, phase: 'idle', guard: 'off', capture: 'off', proxy: 'unknown', uptimeSeconds: 0,
  nodes: [], lanPorts: [], notAfter: null, suspended: null, suspendReason: null, running: null, last: null, error: null, usageUp: 0, usageDown: 0,
  coverage: { runtime: true, boot: true, networkChange: true, sleep: true }, region: null, maxNodes: 2, defaultLanPorts: [22, 5900],
};
const on: IsolationStatus = { ...off, enabled: true, phase: 'active', guard: 'confirmed', capture: 'ready', proxy: 'ok', uptimeSeconds: 65, nodes: ['HK-01'], lanPorts: [22], usageUp: 1024, usageDown: 2048 };
const list: IsolationCandidate[] = [
  { name: 'HY-01', ok: false, reason: '只支持 VLESS、Trojan、VMess、Shadowsocks 节点' },
  { name: 'HK-01', ok: true, reason: null },
  { name: 'JP-01', ok: true, reason: null },
  { name: 'US-01', ok: true, reason: null },
];
let backend: Record<string, ReturnType<typeof vi.fn>>;

async function show(status: IsolationStatus, methods: Record<string, unknown> = {}, platform = 'macos') {
  let current = status;
  const set = (v: IsolationStatus) => vi.fn(async () => (current = v));
  backend = {
    isolationStatus: vi.fn(async () => current),
    isolationCandidates: vi.fn(async () => list),
    isolationEnable: set(on),
    isolationDisable: set(off),
    isolationRetry: set(on),
    isolationAuthorize: set(off),
    isolationSetNodes: set({ ...on, nodes: ['JP-01'] }),
    isolationSetLan: set({ ...on, lanPorts: [] }),
    isolationRecover: set(off),
    ...methods,
  } as typeof backend;
  useApp.setState({ ...initial, info: { platform } as RuntimeInfo, backend: backend as unknown as Backend, isolation: status, isolationAt: Date.now() }, true);
  const view = render(<IsolationPanel />);
  if ((status.available || status.enabled) && !status.needsAuthorization) await waitFor(() => expect(backend.isolationCandidates).toHaveBeenCalled());
  return view;
}
const text = () => screen.getByTestId('isolation-summary').textContent;

beforeEach(() => vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} }));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useApp.setState(initial, true);
});

describe('严格隔离的说法', () => {
  it('不确定的都往坏处说，三种状态互不代替', () => {
    expect(summary(off).text).toBe('未开启');
    expect(summary(on)).toEqual({ text: '已隔离，代理正常', tone: 'good' });
    expect(summary({ ...on, proxy: 'failed' }).text).toBe('代理不可用，公网已阻断');
    // 代理通、接管也在，但规则没确认：不能显示成已隔离
    expect(summary({ ...on, guard: 'unconfirmed' })).toEqual({ text: '防直连未确认', tone: 'bad' });
    expect(summary({ ...on, capture: 'broken' }).tone).toBe('warn');
    expect(summary({ ...on, proxy: 'unknown' }).tone).toBe('warn');
    expect(summary({ ...on, unknown: true, phase: 'active' }).text).toContain('状态未确认');
    expect(summary({ ...on, phase: 'blocked', capture: 'broken', proxy: 'unknown' }).text).toBe('公网已阻断，代理没有运行');
    expect(summary({ ...on, phase: 'blocked', suspended: 'traffic' }).text).toBe('代理已暂停，公网已阻断');
    expect(summary({ ...on, phase: 'blocked', guard: 'unconfirmed', suspended: 'traffic' }).tone).toBe('bad');
    expect(summary({ ...on, phase: 'disabling' }).text).toContain('公网仍然阻断');
    // 只有一种情况是绿的
    const all = (['idle', 'arming', 'blocked', 'activating', 'active', 'disabling', 'removing'] as const).flatMap((phase) => (['off', 'confirmed', 'unconfirmed'] as const).flatMap((guard) => (['off', 'ready', 'broken'] as const).flatMap((capture) => (['unknown', 'ok', 'failed'] as const).map((proxy) => ({ ...on, phase, guard, capture, proxy })))));
    expect(all.filter((v) => summary(v).tone === 'good')).toEqual([{ ...on }]);
  });

  it('端口和未验收项', () => {
    expect(parsePorts('22, 3389，5900 22')).toEqual([22, 3389, 5900]);
    expect(parsePorts('')).toEqual([]);
    for (const bad of ['0', '65536', 'ssh', '22-25', '-1', '222222']) expect(parsePorts(bad)).toBeNull();
    expect(unverified(on)).toEqual([]);
    expect(unverified({ ...on, coverage: { runtime: true, boot: false, networkChange: true, sleep: false } })).toEqual(['开机阶段', '睡眠唤醒']);
  });
});

describe('严格隔离面板', () => {
  it('用不了的时候不消失，说明原因和怎么办', async () => {
    await show({ ...off, available: false, reason: '这个版本还没有提供隔离服务' });
    expect(screen.getByText('暂不可用')).toBeTruthy();
    expect(text()).toBe('这个版本还没有提供隔离服务');
    expect(screen.queryByRole('button')).toBeNull();
    expect(backend.isolationCandidates).not.toHaveBeenCalled();
    cleanup();
    // 开发版：服务没装，程序里也没带安装文件
    await show({ ...off, available: false, reason: '隔离服务没有安装' });
    expect(screen.getByText(/开发版不带隔离服务/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: '安装隔离服务' })).toBeNull();
  });

  it('没有授权时先要管理员授权，授权后才能选节点', async () => {
    await show({ ...off, needsAuthorization: true });
    expect(screen.queryByRole('button', { name: '开启严格隔离' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '授权使用' }));
    await waitFor(() => expect(backend.isolationAuthorize).toHaveBeenCalledOnce());
    await screen.findByRole('button', { name: '开启严格隔离' });
  });

  it('服务没装但带着安装文件：可以安装', async () => {
    await show({ ...off, available: false, reason: '隔离服务没有安装', installable: true });
    expect(screen.queryByRole('button', { name: '开启严格隔离' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '安装隔离服务' }));
    await waitFor(() => expect(backend.isolationAuthorize).toHaveBeenCalledOnce());
    await screen.findByRole('button', { name: '开启严格隔离' });
  });

  it('要选节点、要确认才能开，不能用的节点选不了并说明原因', async () => {
    await show(off);
    await screen.findByRole('checkbox', { name: 'HK-01' });
    const button = screen.getByRole('button', { name: '开启严格隔离' }) as HTMLButtonElement;
    expect((screen.getByRole('checkbox', { name: 'HY-01' }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText(/只支持 VLESS/)).toBeTruthy();
    expect(button.disabled).toBe(true);
    fireEvent.click(screen.getByRole('checkbox', { name: 'HK-01' }));
    expect(button.disabled).toBe(true);
    fireEvent.click(screen.getByRole('checkbox', { name: '确认严格隔离的影响' }));
    expect(button.disabled).toBe(false);
    // 最多选 2 个
    fireEvent.click(screen.getByRole('checkbox', { name: 'JP-01' }));
    expect((screen.getByRole('checkbox', { name: 'US-01' }) as HTMLInputElement).disabled).toBe(true);
    // 端口写错不能开
    fireEvent.change(screen.getByLabelText('局域网远程端口'), { target: { value: '22x' } });
    expect(button.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('局域网远程端口'), { target: { value: '3389' } });
    fireEvent.click(button);
    await waitFor(() => expect(backend.isolationEnable).toHaveBeenCalledExactlyOnceWith(['HK-01', 'JP-01'], [3389], true, false));
    await waitFor(() => expect(text()).toBe('已隔离，代理正常'));
  });

  it('别的系统和以前一样：用不了时不出现，没有美国出口选项，开启时不带这一项', async () => {
    for (const platform of ['windows', 'linux', 'android']) {
      const { container } = await show({ ...off, available: false, reason: '这个版本还没有提供隔离服务' }, {}, platform);
      expect(container.textContent).toBe('');
      cleanup();
    }
    await show(off, {}, 'windows');
    expect(screen.queryByRole('checkbox', { name: '只用出口在美国的节点' })).toBeNull();
    fireEvent.click(await screen.findByRole('checkbox', { name: 'HK-01' }));
    fireEvent.click(screen.getByRole('checkbox', { name: '确认严格隔离的影响' }));
    fireEvent.click(screen.getByRole('button', { name: '开启严格隔离' }));
    await waitFor(() => expect(backend.isolationEnable).toHaveBeenCalledExactlyOnceWith(['HK-01'], [22, 5900], true));
  });

  it('可以要求出口在美国：开启时带上，开着时显示核验结果，不能直接换节点', async () => {
    const after: IsolationStatus = { ...on, nodes: ['US-01'], region: { country: 'US', verifiedAt: 1700000000 } };
    let enabled = false;
    await show(off, { isolationEnable: vi.fn(async () => { enabled = true; return after; }), isolationStatus: vi.fn(async () => (enabled ? after : off)) });
    fireEvent.click(await screen.findByRole('checkbox', { name: 'US-01' }));
    fireEvent.click(screen.getByRole('checkbox', { name: '只用出口在美国的节点' }));
    fireEvent.click(screen.getByRole('checkbox', { name: '确认严格隔离的影响' }));
    fireEvent.click(screen.getByRole('button', { name: '开启严格隔离' }));
    await waitFor(() => expect(backend.isolationEnable).toHaveBeenCalledExactlyOnceWith(['US-01'], [22, 5900], true, true));
    await screen.findByText('出口地区');
    expect(screen.getByText('美国')).toBeTruthy();
    expect(screen.getByText(/要换节点请先关闭隔离/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: '更换' })).toBeNull();
  });

  it('开启失败显示原因，不伪装成已开启', async () => {
    await show(off, { isolationEnable: vi.fn(async () => { throw new Error('有节点不能用于隔离'); }) });
    fireEvent.click(await screen.findByRole('checkbox', { name: 'HK-01' }));
    fireEvent.click(screen.getByRole('checkbox', { name: '确认严格隔离的影响' }));
    fireEvent.click(screen.getByRole('button', { name: '开启严格隔离' }));
    expect((await screen.findByRole('alert')).textContent).toContain('有节点不能用于隔离');
    expect(text()).toBe('未开启');
  });

  it('三种状态分开显示，代理断了仍说明防直连有效', async () => {
    await show({ ...on, proxy: 'failed' });
    const panel = within(screen.getByTestId('isolation-panel'));
    expect(panel.getByText('已确认')).toBeTruthy();
    expect(panel.getByText('路由和 DNS 已接管')).toBeTruthy();
    expect(panel.getByText('连不通')).toBeTruthy();
    expect(text()).toBe('代理不可用，公网已阻断');
    expect(panel.getByText('00:01:05')).toBeTruthy();
  });

  it('关闭要再确认一次', async () => {
    await show(on);
    fireEvent.click(screen.getByRole('button', { name: '关闭隔离' }));
    const dialog = within(await screen.findByRole('dialog'));
    expect(dialog.getByText(/流量会直连/)).toBeTruthy();
    expect(backend.isolationDisable).not.toHaveBeenCalled();
    fireEvent.click(dialog.getByRole('button', { name: '关闭隔离' }));
    await waitFor(() => expect(backend.isolationDisable).toHaveBeenCalledOnce());
    await waitFor(() => expect(text()).toBe('未开启'));
  });

  it('流量用完：说明原因、怎么恢复，不给“重试”', async () => {
    await show({ ...on, phase: 'blocked', capture: 'broken', proxy: 'unknown', suspended: 'traffic', suspendReason: '流量已用完，代理已暂停' });
    expect(text()).toBe('代理已暂停，公网已阻断');
    expect(screen.getByText(/到重置时间自动恢复代理/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: '重试' })).toBeNull();
    expect(screen.getByRole('button', { name: '关闭隔离' })).toBeTruthy();
  });

  it('阻断中代理没起来：可以重试', async () => {
    await show({ ...on, phase: 'blocked', capture: 'broken', proxy: 'unknown', error: '隔离内核没能启动' });
    expect(screen.getByRole('alert').textContent).toContain('隔离内核没能启动');
    fireEvent.click(screen.getByRole('button', { name: '重试' }));
    await waitFor(() => expect(backend.isolationRetry).toHaveBeenCalledOnce());
  });

  it('联系不上服务：只给管理员恢复，不给关闭和换节点', async () => {
    await show({ ...on, available: false, reason: '联系不上隔离服务', unknown: true, guard: 'unconfirmed', capture: 'broken', proxy: 'unknown' });
    expect(text()).toContain('状态未确认');
    // 三种状态都不拿旧结论当证据，时长也不接着走
    expect(screen.getAllByText('未确认')).toHaveLength(3);
    expect(screen.queryByText(/00:01:/)).toBeNull();
    expect(screen.queryByRole('button', { name: '关闭隔离' })).toBeNull();
    expect(screen.queryByRole('button', { name: '更换' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '管理员恢复' }));
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: '恢复网络' }));
    await waitFor(() => expect(backend.isolationRecover).toHaveBeenCalledOnce());
  });

  it('别的用户开的：只显示，不能操作', async () => {
    await show({ ...on, available: false, otherOwner: true });
    expect(text()).toContain('另一个用户');
    for (const name of ['关闭隔离', '管理员恢复', '重试', '更换']) expect(screen.queryByRole('button', { name })).toBeNull();
  });

  it('换节点：已不在订阅里的标出来，失败留在对话框里', async () => {
    await show({ ...on, nodes: ['HK-01', '旧节点'] }, { isolationSetNodes: vi.fn(async () => { throw new Error('新节点连不通，已退回原来的节点'); }) });
    await screen.findByText(/订阅里已没有/);
    fireEvent.click(screen.getByRole('button', { name: '更换' }));
    const dialog = within(await screen.findByRole('dialog'));
    expect((dialog.getByRole('checkbox', { name: 'HK-01' }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(dialog.getByRole('checkbox', { name: 'HK-01' }));
    fireEvent.click(dialog.getByRole('checkbox', { name: 'JP-01' }));
    fireEvent.click(dialog.getByRole('button', { name: '切换' }));
    await waitFor(() => expect(backend.isolationSetNodes).toHaveBeenCalledExactlyOnceWith(['JP-01']));
    expect((await dialog.findByRole('alert')).textContent).toContain('已退回原来的节点');
  });

  it('局域网端口可以清空', async () => {
    await show(on);
    fireEvent.click(screen.getByRole('button', { name: '修改' }));
    const dialog = within(await screen.findByRole('dialog'));
    fireEvent.change(dialog.getByLabelText('局域网远程端口'), { target: { value: '' } });
    fireEvent.click(dialog.getByRole('button', { name: '保存' }));
    await waitFor(() => expect(backend.isolationSetLan).toHaveBeenCalledExactlyOnceWith([]));
  });

  it('执行中显示步骤和耗时，结束后能看每步用时', async () => {
    await show({ ...off, running: { op: 'enable', label: '核验节点（1/2）', elapsedSeconds: 3 } });
    expect(screen.getByText('核验节点（1/2）')).toBeTruthy();
    expect((screen.getByRole('button', { name: '开启严格隔离' }) as HTMLButtonElement).disabled).toBe(true);
    cleanup();
    await show({ ...on, last: { op: 'enable', ok: true, ms: 4200, steps: [{ label: '核验节点（2/2）', ms: 900 }, { label: '装上阻断规则', ms: 1200 }] } });
    expect(screen.getByText('最近一次开启成功，用了 4.2 秒')).toBeTruthy();
    expect(screen.getByText('900 毫秒')).toBeTruthy();
  });

  it('没验收的能力要写出来', async () => {
    await show({ ...off, coverage: { runtime: true, boot: false, networkChange: true, sleep: false } });
    expect(screen.getByText(/还没有验收：开机阶段、睡眠唤醒/)).toBeTruthy();
  });
});

describe('其他页面', () => {
  it('概览页提示隔离状态，普通连接按钮不可用', async () => {
    useApp.setState({ ...initial, isolation: { ...on, proxy: 'failed' }, connection: { ...initial.connection, phase: 'disconnected' } }, true);
    render(<><IsolationBanner /><ProxyConnectionPanel /></>);
    expect(screen.getByTestId('isolation-banner').textContent).toContain('代理不可用，公网已阻断');
    expect((screen.getByRole('button', { name: '严格隔离已开启，不能连接普通代理' }) as HTMLButtonElement).disabled).toBe(true);
    cleanup();
    useApp.setState({ isolation: off });
    render(<><IsolationBanner /><ProxyConnectionPanel /></>);
    expect(screen.queryByTestId('isolation-banner')).toBeNull();
    expect((screen.getByRole('button', { name: '连接代理' }) as HTMLButtonElement).disabled).toBe(false);
  });
});
