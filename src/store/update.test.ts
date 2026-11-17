import { describe, expect, it } from 'vitest';
import { shouldRemind } from './update';
import type { AppUpdate } from '../lib/types';

const update = (importance: AppUpdate['importance']): AppUpdate => ({ version: '0.3.0', currentVersion: '0.2.0', notes: '', importance });

describe('更新提醒规则', () => {
  it('普通更新：开了提醒才显示，稍后和跳过此版本都能关掉', () => {
    expect(shouldRemind(update('normal'), false, '', true)).toBe(true);
    expect(shouldRemind(update('normal'), false, '', false)).toBe(false);
    expect(shouldRemind(update('normal'), true, '', true)).toBe(false);
    expect(shouldRemind(update('normal'), false, '0.3.0', true)).toBe(false);
    expect(shouldRemind(update('normal'), false, '0.2.9', true)).toBe(true);
  });

  it('重要更新：关了提醒、跳过过也照样提醒，只能本次稍后', () => {
    expect(shouldRemind(update('important'), false, '0.3.0', false)).toBe(true);
    expect(shouldRemind(update('important'), true, '', true)).toBe(false);
  });

  it('强制更新：任何情况都提醒', () => {
    expect(shouldRemind(update('forced'), true, '0.3.0', false)).toBe(true);
    expect(shouldRemind(null, false, '', true)).toBe(false);
  });
});
