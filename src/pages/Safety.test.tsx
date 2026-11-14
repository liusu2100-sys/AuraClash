import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend } from '../lib/backend';
import type { ProtectionStatus } from '../lib/types';
import { useApp } from '../store/app';
import { Safety } from './Safety';

const initial = useApp.getState();
const disabled: ProtectionStatus = { enabled: false, phase: 'disabled', node: null, ip: null, verifiedAt: null, expiresAt: null, rulesLoaded: false, proxyConnected: false, strictAvailable: false, strictEnabled: false, systemGuardVerified: false, strictReason: '需要系统助手', error: null };
const active: ProtectionStatus = { ...disabled, enabled: true, phase: 'active', node: 'US-01', ip: '8.8.8.8', verifiedAt: 100, expiresAt: 3700, rulesLoaded: true, proxyConnected: true };
beforeEach(() => {
  const map = new Map<string, string>();
  vi.stubGlobal('localStorage', { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => map.set(k, v) });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); useApp.setState(initial, true); });

function show(status = disabled, methods: Partial<Backend> = {}) {
  let current = status;
  const backend = {
    kind: 'mock',
    protectionStatus: vi.fn(async () => current),
    guardServiceStatus: vi.fn(async () => ({ installed: false, available: false, armed: false, blocked: false, phase: 'not-installed', transaction: null, error: null, canInstall: false })),
    protectionCandidates: vi.fn(async () => ['HK-01', 'US-01']),
    enableProtection: vi.fn(async (_node: string, strict: boolean) => { current = { ...active, strictEnabled: strict, systemGuardVerified: strict }; return current; }),
    disableStrictProtection: vi.fn(async () => { current = active; return current; }),
    disableProtection: vi.fn(async () => { current = disabled; return current; }),
    getSettings: vi.fn(async () => initial.settings),
    onEvent: vi.fn(() => () => undefined),
    ...methods,
  } as unknown as Backend;
  useApp.setState({ ...initial, backend, refreshProxies: vi.fn(async () => undefined), refreshRules: vi.fn(async () => undefined) }, true);
  render(<Safety />);
  return backend;
}
describe('安全工具的一键开启和恢复', () => {
  it('首次需要明确同意地区查询，严格防直连不能伪装成可用', async () => {
    show();
    await screen.findByRole('option', { name: 'US-01' });
    expect((screen.getByRole('combobox', { name: '核验节点' }) as HTMLSelectElement).value).toBe('US-01');
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).hasAttribute('disabled')).toBe(true);
    expect(screen.getByRole('switch', { name: '严格防直连' }).hasAttribute('disabled')).toBe(true);
    expect(screen.getByText('服务未就绪')).toBeTruthy();
  });
  it('同意后一次开关操作调用原生开启接口，不开启严格模式', async () => {
    const backend = show();
    await screen.findByRole('option', { name: 'US-01' });
    fireEvent.click(screen.getByRole('checkbox', { name: '允许查询出口地区' }));
    fireEvent.click(screen.getByRole('switch', { name: 'Claude 专用线路' }));
    await waitFor(() => expect(backend.enableProtection).toHaveBeenCalledExactlyOnceWith('US-01', false));
    await screen.findByText('专用线路已启用');
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).getAttribute('aria-checked')).toBe('true');
  });
  it('关闭调用恢复事务，完成后才显示已关闭', async () => {
    const backend = show(active);
    await screen.findByText('专用线路已启用');
    fireEvent.click(screen.getByRole('button', { name: '关闭并恢复' }));
    await waitFor(() => expect(backend.disableProtection).toHaveBeenCalledOnce());
    await screen.findByText('未开启');
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).getAttribute('aria-checked')).toBe('false');
  });
  it('恢复失败保留开启状态和重试入口', async () => {
    const backend = show(active, { disableProtection: vi.fn(async () => { throw new Error('PARTIAL_RESTORE'); }) });
    await screen.findByText('专用线路已启用');
    fireEvent.click(screen.getByRole('button', { name: '关闭并恢复' }));
    await screen.findByRole('alert');
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByRole('button', { name: '关闭并恢复' }).hasAttribute('disabled')).toBe(false);
    expect(backend.disableProtection).toHaveBeenCalledOnce();
  });
  it('核验失败不把开关和规则伪装成已启用', async () => {
    show(disabled, { enableProtection: vi.fn(async () => { throw new Error('COUNTRY_MISMATCH'); }) });
    await screen.findByRole('option', { name: 'US-01' });
    fireEvent.click(screen.getByRole('checkbox', { name: '允许查询出口地区' }));
    fireEvent.click(screen.getByRole('switch', { name: 'Claude 专用线路' }));
    await screen.findByRole('alert');
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).getAttribute('aria-checked')).toBe('false');
  });
  it('已开启时允许重新核验，不要求再次勾选隐藏的首次确认', async () => {
    const backend = show(active);
    await screen.findByRole('option', { name: 'US-01' });
    fireEvent.click(screen.getByRole('button', { name: '重新核验' }));
    await waitFor(() => expect(backend.enableProtection).toHaveBeenCalledOnce());
  });
  it('严格模式必须确认全机范围，并传递明确的连接重置许可', async () => {
    const backend = show(active, { guardServiceStatus: vi.fn(async () => ({ installed: true, available: true, armed: false, blocked: false, phase: 'idle', transaction: null, error: null, canInstall: true })) });
    await screen.findByText('服务就绪');
    expect(screen.getByRole('switch', { name: '严格防直连' }).hasAttribute('disabled')).toBe(true);
    fireEvent.click(screen.getByRole('checkbox', { name: '确认全机公网保护' }));
    fireEvent.click(screen.getByRole('switch', { name: '严格防直连' }));
    await waitFor(() => expect(backend.enableProtection).toHaveBeenCalledExactlyOnceWith('US-01', true, true));
    await screen.findByText('系统阻断已核验');
  });
  it('关闭严格模式仅调用严格恢复接口，不关闭专用线路', async () => {
    const backend = show({ ...active, strictEnabled: true, systemGuardVerified: true });
    await screen.findByText('系统阻断已核验');
    fireEvent.click(screen.getByRole('switch', { name: '严格防直连' }));
    await waitFor(() => expect(backend.disableStrictProtection).toHaveBeenCalledOnce());
    expect(backend.disableProtection).not.toHaveBeenCalled();
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).getAttribute('aria-checked')).toBe('true');
  });
});
