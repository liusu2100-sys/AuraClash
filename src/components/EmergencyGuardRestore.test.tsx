import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useApp } from '../store/app';
import type { Backend } from '../lib/backend';
import { EmergencyGuardRestore } from './EmergencyGuardRestore';

const initial = useApp.getState();
afterEach(() => { cleanup(); useApp.setState(initial, true); });
function show(active: boolean, fail = false) {
  const state = { installed: true, available: true, armed: active, blocked: false, phase: active ? 'armed' : 'idle', transaction: active ? 'test' : null, error: null, canInstall: false };
  const backend = {
    guardServiceStatus: vi.fn(async () => state),
    protectionStatus: vi.fn(async () => ({ enabled: active, strictEnabled: active, systemGuardVerified: active, phase: active ? 'active' : 'disabled' })),
    recoverGuardService: vi.fn(async () => { if (fail) throw new Error('RECOVERY_FAILED'); return { ...state, armed: false, phase: 'idle', transaction: null }; }),
    onEvent: vi.fn(() => () => undefined),
  } as unknown as Backend;
  useApp.setState({ ...initial, backend }, true);
  render(<EmergencyGuardRestore />);
  return backend;
}
describe('登录页紧急恢复', () => {
  it('没有活动保护时不显示恢复栏', async () => {
    const backend = show(false);
    await waitFor(() => expect(backend.guardServiceStatus).toHaveBeenCalled());
    expect(screen.queryByRole('complementary', { name: '紧急网络恢复' })).toBeNull();
  });
  it('不依赖面板登录即可发起受系统授权保护的恢复', async () => {
    const backend = show(true);
    fireEvent.click(await screen.findByRole('button', { name: '紧急恢复网络' }));
    await waitFor(() => expect(backend.recoverGuardService).toHaveBeenCalledOnce());
  });
  it('恢复失败保留入口并明确报错', async () => {
    show(true, true);
    fireEvent.click(await screen.findByRole('button', { name: '紧急恢复网络' }));
    await screen.findByRole('alert');
    expect(screen.getByRole('button', { name: '紧急恢复网络' }).hasAttribute('disabled')).toBe(false);
  });
});
