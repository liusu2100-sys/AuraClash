import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend } from '../lib/backend';
import type { ProtectionStatus, RuntimeInfo } from '../lib/types';
import { useApp } from '../store/app';
import { Safety } from './Safety';

const initial = useApp.getState();
const disabled: ProtectionStatus = { enabled: false, phase: 'disabled', node: null, ip: null, verifiedAt: null, expiresAt: null, rulesLoaded: false, proxyConnected: false, error: null };
const active: ProtectionStatus = { ...disabled, enabled: true, phase: 'active', node: 'US-01', ip: '8.8.8.8', verifiedAt: 100, expiresAt: 3700, rulesLoaded: true, proxyConnected: true };
beforeEach(() => {
  const map = new Map<string, string>();
  vi.stubGlobal('localStorage', { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => map.set(k, v) });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); useApp.setState(initial, true); });

function show(status = disabled, methods: Partial<Backend> = {}, platform = 'macos') {
  let current = status;
  const backend = {
    kind: 'mock',
    protectionStatus: vi.fn(async () => current),
    protectionCandidates: vi.fn(async () => ['HK-01', 'US-01']),
    enableProtection: vi.fn(async () => { current = active; return current; }),
    disableProtection: vi.fn(async () => { current = disabled; return current; }),
    getSettings: vi.fn(async () => initial.settings),
    onEvent: vi.fn(() => () => undefined),
    ...methods,
  } as unknown as Backend;
  useApp.setState({ ...initial, info: { platform } as RuntimeInfo, backend, refreshProxies: vi.fn(async () => undefined), refreshRules: vi.fn(async () => undefined) }, true);
  render(<Safety />);
  return backend;
}
describe('安全工具的一键开启和恢复', () => {
  it('首次需要明确同意地区查询；全机保护交给严格隔离，这里不再有严格防直连', async () => {
    show();
    await screen.findByRole('option', { name: 'US-01' });
    expect((screen.getByRole('combobox', { name: '核验节点' }) as HTMLSelectElement).value).toBe('US-01');
    expect(screen.getByRole('switch', { name: 'Claude 专用线路' }).hasAttribute('disabled')).toBe(true);
    expect(screen.queryByRole('switch', { name: '严格防直连' })).toBeNull();
    expect(screen.getByText(/要让整台电脑只经节点上网，用下面的严格隔离/)).toBeTruthy();
  });
  it('别的系统不显示指向严格隔离的提示，页面和以前一样', async () => {
    show(disabled, {}, 'windows');
    await screen.findByRole('option', { name: 'US-01' });
    expect(screen.queryByText(/要让整台电脑只经节点上网/)).toBeNull();
  });
  it('同意后一次开关操作调用原生开启接口', async () => {
    const backend = show();
    await screen.findByRole('option', { name: 'US-01' });
    fireEvent.click(screen.getByRole('checkbox', { name: '允许查询出口地区' }));
    fireEvent.click(screen.getByRole('switch', { name: 'Claude 专用线路' }));
    await waitFor(() => expect(backend.enableProtection).toHaveBeenCalledExactlyOnceWith('US-01'));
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
});
