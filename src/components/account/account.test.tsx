// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as TooltipPrimitive from '@radix-ui/react-tooltip';
import type { Backend } from '../../lib/backend';
import type { AccountStatus, AccountTraffic } from '../../lib/types';
import { useApp } from '../../store/app';
import { consentLevels } from '../panel';
import { AccountOnboarding } from './onboarding';
import { AccountRows } from './section';
import { TrafficBanner, TrafficQuota } from './traffic';

const GB = 1024 ** 3;
const at = Math.floor(Date.now() / 1000) + 5 * 3600;
const traffic = (over: Partial<AccountTraffic> = {}): AccountTraffic => ({
  enabled: true, action: 'pause', state: 'ok', paused: false, resumeAt: null, passUntil: null,
  day: { used: 10 * GB, limit: 50 * GB, resetAt: at, state: 'ok' },
  month: { used: 90 * GB, limit: 0, resetAt: at, state: 'off' },
  ...over,
});
const ALL = ['password', 'email', 'redeem', 'web_login', 'device_replace', 'traffic'];
const status = (over: Partial<AccountStatus> = {}, features = ALL, sub = 'active', device = 'active'): AccountStatus => ({
  enabled: true, loggedIn: true, dismissed: [], offline: false, traffic: traffic(),
  me: {
    features,
    member: { id: 'm', username: 'alice', email: 'a@b.co', emailVerified: false },
    subscription: { status: sub, url: null, expiresAt: null, plan: sub === 'none' ? null : { id: 'p', name: '月卡' } },
    device: { id: 'd', installationId: device === 'active' ? 'i1' : null, status: device, used: 2, limit: 2, reserved: 0, credentialVersion: 1 },
    entitlements: { ads: false }, links: { member: 'https://s/member.php', shop: 'https://s/shop.php' }, notices: [],
  },
  ...over,
});
let backend: Record<string, ReturnType<typeof vi.fn>>;

beforeEach(() => {
  backend = {
    accountDevices: vi.fn().mockResolvedValue({
      devices: [{ id: 'i1', deviceId: 'abcdef0123456789', status: 'active', createdAt: 1, lastSeenAt: at, name: 'Tang 的 Mac', os: 'macos', app: '0.2.0', monthBytes: 3 * GB }],
      links: [{ id: 'l1', name: '设备 1', device: 'iPhone 13 Pro', lastSeenAt: 1, used: true }, { id: 'l2', name: '设备 2', device: '', lastSeenAt: null, used: false }],
    }),
    accountActivate: vi.fn().mockResolvedValue(status()),
    accountRedeem: vi.fn().mockResolvedValue({ status: status(), message: '开通成功。' }),
    accountChangePassword: vi.fn().mockResolvedValue(status()),
    accountWebUrl: vi.fn().mockResolvedValue('https://s/client_login.php?k=1'),
    accountRefresh: vi.fn(),
  };
  useApp.setState({ backend: backend as unknown as Backend, account: status(), toasts: [], page: 'dashboard' });
  vi.spyOn(window, 'open').mockReturnValue(null);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
const show = (node: React.ReactNode) => render(<TooltipPrimitive.Provider>{node}</TooltipPrimitive.Provider>);

describe('流量限额', () => {
  it('没有限额、没开流量保护时不占地方', () => {
    useApp.setState({ account: status({ traffic: traffic({ enabled: false }) }) });
    expect(show(<><TrafficQuota /><TrafficBanner /></>).container.textContent).toBe('');
    cleanup();
    useApp.setState({ account: status({ traffic: traffic({ day: { used: 1, limit: 0, resetAt: at, state: 'off' } }) }) });
    expect(show(<TrafficQuota />).container.textContent).toBe('');
  });

  it('显示今日和本月，正常时没有横幅', () => {
    const { container } = show(<><TrafficQuota /><TrafficBanner /></>);
    expect(container.textContent).toContain('10.0 GB / 50.0 GB');
    expect(container.textContent).toContain('不限');
    expect(screen.getByRole('progressbar', { name: '今日流量' }).getAttribute('aria-valuenow')).toBe('20');
    expect(screen.queryByTestId('traffic-banner')).toBeNull();
  });

  it('快用完、用完暂停、放行三种状态', () => {
    const near = traffic({ state: 'near', day: { used: 41 * GB, limit: 50 * GB, resetAt: at, state: 'near' } });
    useApp.setState({ account: status({ traffic: near }) });
    show(<TrafficBanner />);
    expect(screen.getByTestId('traffic-banner').textContent).toContain('今日流量快用完了');
    cleanup();
    const over = traffic({ state: 'over', paused: true, resumeAt: at, day: { used: 51 * GB, limit: 50 * GB, resetAt: at, state: 'over' } });
    useApp.setState({ account: status({ traffic: over }) });
    show(<TrafficBanner />);
    expect(screen.getByTestId('traffic-banner').textContent).toMatch(/代理已暂停.*自动恢复/);
    cleanup();
    useApp.setState({ account: status({ traffic: { ...over, paused: false, passUntil: at } }) });
    show(<><TrafficBanner /><TrafficQuota /></>);
    expect(screen.queryByTestId('traffic-banner')).toBeNull();
    expect(screen.getByTestId('traffic-quota').textContent).toContain('已放行');
  });

  it('账号订阅在流量保护打开时不能全关，自己导入的不受影响', () => {
    const values = (managed: boolean, required: boolean) => consentLevels(managed, required).map((l) => l.value);
    expect(values(true, true)).toEqual(['total', 'basic', 'full']);
    expect(values(true, false)).toEqual(['total', 'basic', 'full', 'denied']);
    expect(values(false, true)).toEqual(['basic', 'full', 'denied']);
  });
});

describe('账号设置', () => {
  it('旧后台不支持的功能不显示入口', async () => {
    useApp.setState({ account: status({}, []) });
    show(<AccountRows />);
    await waitFor(() => expect(backend.accountDevices).toHaveBeenCalled());
    for (const name of ['修改密码', '兑换卡密', '更换', '重发验证邮件']) expect(screen.queryByRole('button', { name })).toBeNull();
    expect(screen.getByRole('button', { name: '申请换网' })).toBeTruthy();
  });

  it('设备显示名字、系统和本月流量', async () => {
    show(<AccountRows />);
    expect(await screen.findByText('Tang 的 Mac')).toBeTruthy();
    expect(screen.getByText(/Mac · AuraClash 0\.2\.0 .*本月 3\.0 GB/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: '申请换网' })).toBeNull();
  });

  it('改密码：本机先校验，成功后关闭并清空', async () => {
    show(<AccountRows />);
    fireEvent.click(screen.getByRole('button', { name: '修改密码' }));
    const dialog = await screen.findByRole('dialog');
    const [current, next, again] = dialog.querySelectorAll('input');
    fireEvent.change(current, { target: { value: 'password1' } });
    fireEvent.change(next, { target: { value: 'password1' } });
    fireEvent.change(again, { target: { value: 'password1' } });
    fireEvent.submit(dialog.querySelector('form')!);
    expect(await screen.findByText('新密码不能和当前密码相同')).toBeTruthy();
    expect(backend.accountChangePassword).not.toHaveBeenCalled();
    fireEvent.change(next, { target: { value: 'password2' } });
    fireEvent.change(again, { target: { value: 'password2' } });
    fireEvent.submit(dialog.querySelector('form')!);
    await waitFor(() => expect(backend.accountChangePassword).toHaveBeenCalledWith('password1', 'password2'));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    fireEvent.click(screen.getByRole('button', { name: '修改密码' }));
    expect((await screen.findByRole('dialog')).querySelector('input')!.value).toBe('');
  });

  it('用户中心用一次性登录地址打开', async () => {
    show(<AccountRows />);
    fireEvent.click(screen.getByRole('button', { name: '用户中心' }));
    await waitFor(() => expect(window.open).toHaveBeenCalledWith('https://s/client_login.php?k=1', '_blank', 'noopener'));
    expect(backend.accountWebUrl).toHaveBeenCalledWith('member');
  });
});

describe('概览引导', () => {
  it('没有套餐：可以直接兑换卡密', async () => {
    useApp.setState({ account: status({}, ALL, 'none', 'activation_required') });
    show(<AccountOnboarding />);
    fireEvent.change(screen.getByLabelText('卡密'), { target: { value: ' NB-1 ' } });
    fireEvent.click(screen.getByRole('button', { name: '兑换' }));
    await waitFor(() => expect(backend.accountRedeem).toHaveBeenCalledWith('NB-1'));
    await waitFor(() => expect(useApp.getState().account?.me?.subscription.status).toBe('active'));
  });

  it('名额已满：默认选没人用过的链接，选有设备在用的会提醒', async () => {
    useApp.setState({ account: status({}, ALL, 'active', 'limit_reached') });
    show(<AccountOnboarding />);
    fireEvent.click(screen.getByRole('button', { name: '选择让出名额' }));
    await screen.findByRole('dialog');
    const [used, unused] = screen.getAllByRole<HTMLInputElement>('radio');
    expect(unused.checked).toBe(true);
    fireEvent.click(used);
    expect(screen.getByText(/24 小时内只能这样换一次/)).toBeTruthy();
    fireEvent.click(unused);
    fireEvent.click(screen.getByRole('button', { name: '让给本设备' }));
    await waitFor(() => expect(backend.accountActivate).toHaveBeenCalledWith('l2'));
  });

  it('正常使用时不显示', () => {
    expect(show(<AccountOnboarding />).container.textContent).toBe('');
  });
});
