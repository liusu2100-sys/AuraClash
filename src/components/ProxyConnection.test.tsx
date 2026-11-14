import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../lib/types';
import { useApp } from '../store/app';
import { ConnectionIndicator, ProxyConnectionPanel, connectionDuration } from './ProxyConnection';

const initial = useApp.getState();
beforeEach(() => useApp.setState({ ...initial, settings: { mode: 'rule', connectionMode: 'system' } as Settings, status: { running: true, starting: false } }, true));
afterEach(() => { cleanup(); useApp.setState(initial, true); });

describe('代理启动按钮', () => {
  it('内核运行不代表代理已连接，未连接时计时为零且不展示内核开关', () => {
    render(<ProxyConnectionPanel />);
    expect(screen.getByTestId('connection-duration').textContent).toBe('00:00:00');
    expect(screen.getByRole('status').textContent).toBe('未连接');
    expect(screen.getByRole('button', { name: '连接代理' }).hasAttribute('disabled')).toBe(false);
    expect(screen.queryByRole('switch')).toBeNull();
    expect(screen.queryByText('内核运行')).toBeNull();
  });
  it('连接中允许取消，不提前显示已连接', () => {
    const toggleConnection = vi.fn();
    useApp.setState({ connection: { ...initial.connection, phase: 'connecting' }, toggleConnection });
    render(<ProxyConnectionPanel />);
    fireEvent.click(screen.getByRole('button', { name: '取消连接' }));
    expect(toggleConnection).toHaveBeenCalledOnce();
    expect(screen.getByRole('status').textContent).toBe('连接中');
  });
  it('确认连接后展示本次时长、真实节点和断开按钮', () => {
    useApp.setState({ connection: { ...initial.connection, phase: 'connected', elapsedSeconds: 3661, node: 'HK verified', latencyMs: 42 } });
    render(<ProxyConnectionPanel />);
    expect(screen.getByTestId('connection-duration').textContent).toBe('01:01:01');
    expect(screen.getByText('HK verified')).toBeTruthy();
    expect(screen.getByText('42 ms')).toBeTruthy();
    expect(screen.getByRole('button', { name: '断开代理' })).toBeTruthy();
  });
  it('断开中禁用重复操作，异常显示冻结时长和重试入口', () => {
    useApp.setState({ connection: { ...initial.connection, phase: 'disconnecting', elapsedSeconds: 12 } });
    const view = render(<ProxyConnectionPanel />);
    expect(screen.getByRole('button', { name: '正在断开代理' }).hasAttribute('disabled')).toBe(true);
    useApp.setState({ connection: { ...initial.connection, phase: 'error', elapsedSeconds: 12, error: '节点链路超时' } });
    view.rerender(<ProxyConnectionPanel />);
    expect(screen.getByRole('alert').textContent).toBe('节点链路超时');
    expect(screen.getByTestId('connection-duration').textContent).toBe('00:00:12');
    expect(screen.getByRole('button', { name: '重新连接代理' })).toBeTruthy();
  });
  it('顶部只显示连接状态，不展示内核按钮', () => {
    render(<ConnectionIndicator />);
    expect(screen.getByRole('button', { name: '查看代理连接' }).textContent).toContain('未连接');
    expect(screen.queryByRole('switch')).toBeNull();
  });
  it('节点状态、网络设置和启动按钮是并列区域，错误提示单独占一行', () => {
    useApp.setState({ connection: { ...initial.connection, phase: 'error', error: '请检查网络连接' } });
    render(<ProxyConnectionPanel />);
    const panel = screen.getByTestId('connection-layout');
    for (const id of ['connection-summary', 'connection-mode-selector', 'connection-actions']) {
      expect(screen.getByTestId(id).parentElement).toBe(panel);
    }
    expect(screen.getByRole('alert').parentElement).toBe(panel);
  });
  it('时长支持超过一天且负数归零', () => {
    expect(connectionDuration(90061)).toBe('25:01:01');
    expect(connectionDuration(-2)).toBe('00:00:00');
  });
});
