import { describe, expect, it } from 'vitest';
import { isExpiry, sortNotices, wantsPopup, type NoticeItem } from './Notices';
import type { PanelNotice } from '../lib/types';

const item = (id: string, extra: Partial<PanelNotice> = {}, read = false): NoticeItem => ({
  key: id,
  source: '账号',
  notice: { id, title: id, body: '', level: 'info', url: '', createdAt: 0, ...extra },
  read,
  markRead: async () => undefined,
});

describe('公告规则', () => {
  it('只有未读、并且后台要求弹窗或紧急的公告才弹窗', () => {
    expect(wantsPopup(item('a', { popup: true }))).toBe(true);
    expect(wantsPopup(item('b', { level: 'error' }))).toBe(true);
    expect(wantsPopup(item('c', { level: 'warn' }))).toBe(false);
    expect(wantsPopup(item('d', { popup: true }, true))).toBe(false);
    // 旧后台没有 popup 字段
    expect(wantsPopup(item('e'))).toBe(false);
  });

  it('未读在前，再按紧急程度和时间', () => {
    const sorted = sortNotices([
      item('old-info', { createdAt: 1 }),
      item('read-error', { level: 'error', createdAt: 9 }, true),
      item('new-info', { createdAt: 5 }),
      item('warn', { level: 'warn', createdAt: 2 }),
    ]);
    expect(sorted.map((i) => i.key)).toEqual(['warn', 'new-info', 'old-info', 'read-error']);
  });

  it('认出到期提醒', () => {
    expect(isExpiry(item('exp-20261120').notice)).toBe(true);
    expect(isExpiry(item('expd-20261120').notice)).toBe(true);
    expect(isExpiry(item('ann_x-r1').notice)).toBe(false);
  });
});
