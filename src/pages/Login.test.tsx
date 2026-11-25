// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend } from '../lib/backend';
import type { AccountConfig, AccountStatus } from '../lib/types';
import { useApp } from '../store/app';
import { Login } from './Login';

vi.mock('../components/layout/Shell', () => ({ useTheme: () => {} }));

const loggedIn: AccountStatus = { enabled: true, loggedIn: true, me: null, dismissed: [], offline: false };
let config: AccountConfig;
const calls = { login: vi.fn(), register: vi.fn(), forgot: vi.fn() };

function setup(account: Partial<AccountStatus> = {}) {
  const backend = {
    accountConfig: async () => config,
    accountLogin: calls.login,
    accountRegister: calls.register,
    accountForgot: calls.forgot,
  } as unknown as Backend;
  useApp.setState({ backend, account: { enabled: true, loggedIn: false, me: null, dismissed: [], offline: false, ...account }, toasts: [] });
  return render(<Login />);
}
const input = (c: HTMLElement, auto: string, n = 0) => c.querySelectorAll<HTMLInputElement>(`input[autocomplete="${auto}"]`)[n];
const type = (el: HTMLElement, value: string) => fireEvent.change(el, { target: { value } });
const submit = (c: HTMLElement) => fireEvent.submit(c.querySelector('form')!);

beforeEach(() => {
  config = { version: 1, brand: '测试站', registrationEnabled: true, inviteRequired: false, mailEnabled: true, trafficGuard: true };
  calls.login.mockReset().mockResolvedValue(loggedIn);
  calls.register.mockReset().mockResolvedValue(loggedIn);
  calls.forgot.mockReset().mockResolvedValue('已发送');
  Element.prototype.scrollIntoView = () => {};
  globalThis.CSS ??= { escape: (s: string) => s.replace(/[^\w-]/g, '\\$&') } as typeof CSS;
});
afterEach(cleanup);

describe('登录', () => {
  it('预填上次的用户名，没填密码不发请求', async () => {
    const { container } = setup({ lastAccount: 'alice' });
    expect(input(container, 'username').value).toBe('alice');
    submit(container);
    expect(await screen.findByText('请填写密码')).toBeTruthy();
    expect(calls.login).not.toHaveBeenCalled();
    type(input(container, 'current-password'), 'secret-1');
    submit(container);
    await waitFor(() => expect(useApp.getState().account?.loggedIn).toBe(true));
    expect(calls.login).toHaveBeenCalledWith('alice', 'secret-1');
  });

  it('密码错误后清空密码框，限流时倒计时不能再提交', async () => {
    const { container } = setup({ lastAccount: 'alice' });
    calls.login.mockRejectedValueOnce({ code: 'invalid_credentials', message: '账号或密码错误。', retryAfter: null });
    type(input(container, 'current-password'), 'wrong-one');
    submit(container);
    expect(await screen.findByText('账号或密码错误。')).toBeTruthy();
    expect(input(container, 'current-password').value).toBe('');
    calls.login.mockRejectedValueOnce({ code: 'rate_limited', message: '太频繁', retryAfter: 600 });
    type(input(container, 'current-password'), 'wrong-two');
    submit(container);
    expect(await screen.findByText(/请 10 分钟后再试/)).toBeTruthy();
    submit(container);
    expect(calls.login).toHaveBeenCalledTimes(2);
  });

  it('可以显示和隐藏密码', () => {
    const { container } = setup();
    const field = input(container, 'current-password');
    expect(field.type).toBe('password');
    fireEvent.click(screen.getByRole('button', { name: '显示密码' }));
    expect(field.type).toBe('text');
    fireEvent.click(screen.getByRole('button', { name: '隐藏密码' }));
    expect(field.type).toBe('password');
  });
});

describe('注册', () => {
  it('先在本机校验，两次密码一致才提交，并说明流量统计', async () => {
    const { container } = setup();
    fireEvent.click(screen.getByRole('radio', { name: '注册' }));
    expect((await screen.findByTestId('traffic-notice')).textContent).toContain('流量合计');
    type(input(container, 'username'), 'a!');
    type(input(container, 'email'), 'bad');
    type(input(container, 'new-password', 0), 'password-9');
    type(input(container, 'new-password', 1), 'password-8');
    submit(container);
    for (const text of ['用户名要 3-32 位', '邮箱格式不正确', '两次输入的密码不一致']) expect(await screen.findByText(text)).toBeTruthy();
    expect(calls.register).not.toHaveBeenCalled();
    type(input(container, 'username'), 'alice');
    type(input(container, 'email'), 'a@b.co');
    type(input(container, 'new-password', 1), 'password-9');
    submit(container);
    await waitFor(() => expect(calls.register).toHaveBeenCalledWith('alice', 'password-9', 'a@b.co', ''));
    await waitFor(() => expect(useApp.getState().toasts.some((t) => t.text.includes('a@b.co'))).toBe(true));
  });

  it('需要邀请码时必填；不需要时收起来', async () => {
    config.inviteRequired = true;
    const { container, unmount } = setup();
    fireEvent.click(screen.getByRole('radio', { name: '注册' }));
    expect(await screen.findByText('邀请码')).toBeTruthy();
    type(input(container, 'username'), 'alice');
    type(input(container, 'new-password', 0), 'password-9');
    type(input(container, 'new-password', 1), 'password-9');
    submit(container);
    expect(await screen.findByText('请填写邀请码')).toBeTruthy();
    unmount();
    config.inviteRequired = false;
    setup();
    fireEvent.click(screen.getByRole('radio', { name: '注册' }));
    fireEvent.click(await screen.findByText('有邀请码？'));
    expect(screen.getByText('邀请码（选填）')).toBeTruthy();
  });

  it('关闭注册时只显示登录', async () => {
    config.registrationEnabled = false;
    setup();
    expect(await screen.findByText(/没有开放注册/)).toBeTruthy();
    expect(screen.queryByRole('radio', { name: '注册' })).toBeNull();
  });

  it('切换登录和注册时不带走密码', () => {
    const { container } = setup();
    type(input(container, 'current-password'), 'secret-1');
    fireEvent.click(screen.getByRole('radio', { name: '注册' }));
    expect(input(container, 'new-password').value).toBe('');
    fireEvent.click(screen.getByRole('radio', { name: '登录' }));
    expect(input(container, 'current-password').value).toBe('');
  });
});

describe('找回密码', () => {
  it('发送后要等一会儿才能再发', async () => {
    const { container } = setup({ lastAccount: 'alice' });
    fireEvent.click(screen.getByText('忘记密码？'));
    submit(container);
    expect(await screen.findByText('已发送')).toBeTruthy();
    expect(await screen.findByText(/秒后可以重新发送/)).toBeTruthy();
    submit(container);
    expect(calls.forgot).toHaveBeenCalledTimes(1);
  });

  it('网站没开邮件时直接说明', async () => {
    config.mailEnabled = false;
    setup();
    fireEvent.click(screen.getByText('忘记密码？'));
    expect(await screen.findByText(/请联系客服重置密码/)).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>('button', { name: /发送重置邮件/ }).disabled).toBe(true);
  });
});
