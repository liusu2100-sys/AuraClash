import { cleanup, render, screen, within } from '@testing-library/react';
import * as TooltipPrimitive from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Profile, Settings } from '../lib/types';
import { useApp } from '../store/app';
import { Profiles } from './Profiles';

const initial = useApp.getState();
beforeEach(() => vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} }));
afterEach(() => { cleanup(); vi.unstubAllGlobals(); useApp.setState(initial, true); });

function show(name: string) {
  const profile: Profile = { id: 'managed', name, kind: 'remote', url: 'https://sub.example.com/private', updatedAt: 1, nodeCount: 29, groupCount: 50, ruleCount: 80, updateMinutes: 1440, updateVia: '', allowInsecure: false, userAgent: '', homeUrl: '', managed: true };
  useApp.setState({ ...initial, profiles: [profile], settings: { activeProfile: profile.id } as Settings }, true);
  render(<TooltipPrimitive.Provider><Profiles /></TooltipPrimitive.Provider>);
}

describe('订阅卡片标题与操作区', () => {
  it('长名称和状态徽标不与操作按钮共享标题区域', () => {
    const name = '测试账号订阅-长期有效-包含很长名称';
    show(name);
    const header = screen.getByTestId('profile-card-header');
    expect(within(header).getByRole('heading', { name }).textContent).toBe(name);
    expect(within(header).getByText('使用中')).toBeDefined();
    expect(within(header).getByText('账号订阅')).toBeDefined();
    expect(within(header).queryAllByRole('button')).toHaveLength(0);
    expect(within(screen.getByRole('group', { name: '订阅操作' })).getAllByRole('button')).toHaveLength(6);
  });

  it('空白名称仍显示可识别的订阅标题', () => {
    show('   ');
    expect(screen.getByRole('heading', { name: '我的订阅' })).toBeDefined();
    expect(screen.queryByRole('dialog')).toBeNull();
  });
});
