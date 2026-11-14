import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend } from '../lib/backend';
import type { ProxyConnection, RuntimeInfo, Settings } from '../lib/types';
import { useApp } from '../store/app';
import { ConnectionModeSelector } from './ConnectionModeSelector';
import { ProxyConnectionPanel } from './ProxyConnection';

const initial = useApp.getState();
const settings = { connectionMode: 'system', mode: 'rule', systemProxy: false, tunEnabled: false } as Settings;
const backend = (methods: Partial<Record<keyof Backend, unknown>>) => methods as unknown as Backend;
beforeEach(() => useApp.setState({ ...initial, settings: { ...settings }, status: { running: true, starting: false }, info: { tunPermission: false, platform: 'macos' } as RuntimeInfo }, true));
afterEach(() => { cleanup(); useApp.setState(initial, true); });

describe('网络接管方式', () => {
  it('行内模式只保留小工具条，没有独立标题和可见重复状态行', () => {
    render(<ConnectionModeSelector inline />);
    expect(screen.queryByText('网络设置')).toBeNull();
    expect(screen.getByText('TUN')).toBeTruthy();
    const description = screen.getByText('虚拟网卡', { exact: true });
    expect(description.tagName).toBe('SMALL');
    expect(description.classList.contains('text-[10px]')).toBe(true);
    expect(screen.getByTestId('connection-mode-state').classList.contains('sr-only')).toBe(true);
    expect(screen.getByRole('radio', { name: '虚拟网卡' })).toBeTruthy();
  });
  it('授权快捷入口只定位程序设置，不直接提权或连接', () => {
    const grantTunPermission = vi.fn();
    const connectProxy = vi.fn();
    useApp.setState({ settings: { ...settings, connectionMode: 'tun' }, backend: backend({ grantTunPermission, connectProxy }) });
    render(<ConnectionModeSelector inline />);
    fireEvent.click(screen.getByRole('button', { name: 'TUN 授权设置' }));
    expect(useApp.getState()).toMatchObject({ page: 'settings', settingsFocus: 'net' });
    expect(grantTunPermission).not.toHaveBeenCalled();
    expect(connectProxy).not.toHaveBeenCalled();
  });
  it('两个原生单选项默认选择系统代理，不把已选择当成已连接', () => {
    render(<ConnectionModeSelector />);
    expect((screen.getByRole('radio', { name: '系统代理' }) as HTMLInputElement).checked).toBe(true);
    expect((screen.getByRole('radio', { name: '虚拟网卡' }) as HTMLInputElement).checked).toBe(false);
    expect(screen.getByTestId('connection-mode-state').textContent).toBe('系统代理未连接');
  });

  it('切换只保存 connectionMode，不启用系统代理、TUN 或重启内核', async () => {
    const patchSettings = vi.fn().mockResolvedValue({ ...settings, connectionMode: 'tun' });
    const connectProxy = vi.fn();
    const restartCore = vi.fn();
    useApp.setState({ backend: backend({ patchSettings, connectProxy, restartCore }) });
    render(<ConnectionModeSelector />);
    fireEvent.click(screen.getByRole('radio', { name: '虚拟网卡' }));
    await waitFor(() => expect(useApp.getState().connectionModeBusy).toBe(false));
    expect(patchSettings).toHaveBeenCalledExactlyOnceWith({ connectionMode: 'tun' });
    expect(useApp.getState().settings).toMatchObject({ connectionMode: 'tun', systemProxy: false, tunEnabled: false });
    expect(connectProxy).not.toHaveBeenCalled();
    expect(restartCore).not.toHaveBeenCalled();
    expect(screen.getByTestId('connection-mode-state').textContent).toContain('虚拟网卡未连接');
    expect(screen.getByText('需要授权')).toBeTruthy();
  });

  it('当前已经连接时按真实 transport 显示，锁定切换', async () => {
    const patchSettings = vi.fn();
    useApp.setState({ connection: { ...initial.connection, phase: 'connected', transport: 'tun' }, backend: backend({ patchSettings }) });
    render(<ConnectionModeSelector />);
    expect((screen.getByRole('radio', { name: '虚拟网卡' }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByRole('radiogroup', { name: '网络接管方式' }).hasAttribute('disabled')).toBe(true);
    expect(screen.getByTestId('connection-mode-state').textContent).toBe('虚拟网卡已连接');
    await expect(useApp.getState().setConnectionMode('system')).resolves.toBe(false);
    expect(patchSettings).not.toHaveBeenCalled();
  });

  it.each<ProxyConnection['phase']>(['connecting', 'disconnecting'])('%s 期间不允许切换', async (phase) => {
    const patchSettings = vi.fn();
    useApp.setState({ connection: { ...initial.connection, phase }, backend: backend({ patchSettings }) });
    render(<ConnectionModeSelector />);
    expect(screen.getByRole('radiogroup', { name: '网络接管方式' }).hasAttribute('disabled')).toBe(true);
    await expect(useApp.getState().setConnectionMode('tun')).resolves.toBe(false);
    expect(patchSettings).not.toHaveBeenCalled();
  });

  it('保存模式时锁定启动按钮，保存完成后恢复', async () => {
    let finish!: (value: Settings) => void;
    const patchSettings = vi.fn(() => new Promise<Settings>(r => { finish = r; }));
    const connectProxy = vi.fn();
    useApp.setState({ backend: backend({ patchSettings, connectProxy }) });
    render(<ProxyConnectionPanel />);
    fireEvent.click(screen.getByRole('radio', { name: '虚拟网卡' }));
    expect(useApp.getState().connectionModeBusy).toBe(true);
    expect((screen.getByRole('radio', { name: '虚拟网卡' }) as HTMLInputElement).disabled).toBe(false);
    expect((screen.getByRole('radio', { name: '系统代理' }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByRole('button', { name: '连接代理' }).hasAttribute('disabled')).toBe(true);
    await useApp.getState().toggleConnection();
    expect(connectProxy).not.toHaveBeenCalled();
    finish({ ...settings, connectionMode: 'tun' });
    await waitFor(() => expect(screen.getByRole('button', { name: '连接代理' }).hasAttribute('disabled')).toBe(false));
  });

  it('保存失败还原原模式，不显示虚拟网卡已启用', async () => {
    useApp.setState({ backend: backend({ patchSettings: vi.fn().mockRejectedValue('保存失败'), getSettings: vi.fn().mockResolvedValue(settings) }) });
    render(<ConnectionModeSelector />);
    fireEvent.click(screen.getByRole('radio', { name: '虚拟网卡' }));
    await waitFor(() => expect(useApp.getState().connectionModeBusy).toBe(false));
    expect((screen.getByRole('radio', { name: '系统代理' }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByTestId('connection-mode-state').textContent).toBe('系统代理未连接');
    expect(useApp.getState().toasts.at(-1)?.text).toBe('保存失败');
  });

  it('设置页的紧凑模式复用同一状态且不显示第二个启动开关', () => {
    useApp.setState({ settings: { ...settings, connectionMode: 'tun' } });
    render(<ConnectionModeSelector compact />);
    expect((screen.getByRole('radio', { name: '虚拟网卡' }) as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByRole('switch')).toBeNull();
    expect(screen.queryByTestId('connection-mode-state')).toBeNull();
  });
});
