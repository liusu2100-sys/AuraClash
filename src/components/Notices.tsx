// 公告：顶栏铃铛 + 公告中心、弹窗、概览页的到期提醒。
//
// - 所有公告都进公告中心，未读的在铃铛上计数。“已读”只是去掉红点，公告中心里照样能看
// - 后台要求弹窗（popup）或紧急级别的未读公告逐条弹窗，点“知道了”就算已读，不再弹
// - 到期提醒另外在概览页显示横幅，带续费按钮
// 已读记录沿用原来的“已关闭”列表：账号公告存在账号缓存里，订阅自带的公告存在订阅里。
// 后台勾选“重新提醒”后公告 ID 会变，重新算未读、重新弹窗。

import { useEffect, useMemo, useRef, useState } from 'react';
import * as PopoverPrimitive from '@radix-ui/react-popover';
import { Bell, CheckCheck, ExternalLink, Info, Megaphone, TriangleAlert, X } from 'lucide-react';
import { useApp } from '../store/app';
import { useUpdate } from '../store/update';
import { Button, cn, Dialog } from './ui';
import { formatRelative } from '../lib/format';
import type { PanelNotice } from '../lib/types';

const NOTICE_ICON = { warn: TriangleAlert, error: TriangleAlert, info: Info } as const;

export interface NoticeItem {
  key: string;
  /** 来源：账号，或者订阅名 */
  source: string;
  notice: PanelNotice;
  read: boolean;
  markRead: () => Promise<void>;
}

/** 到期提醒（后台合成的，即将到期 exp- / 已经到期 expd-） */
export const isExpiry = (n: PanelNotice) => n.id.startsWith('exp-') || n.id.startsWith('expd-');

/** 要不要弹窗：未读，并且后台要求弹窗或者是紧急公告 */
export const wantsPopup = (item: NoticeItem) => !item.read && (!!item.notice.popup || item.notice.level === 'error');

const rank = (n: PanelNotice) => (n.level === 'error' ? 0 : n.level === 'warn' ? 1 : 2);

/** 未读在前，再按紧急程度、时间排序 */
export function sortNotices(items: NoticeItem[]): NoticeItem[] {
  return [...items].sort((a, b) => Number(a.read) - Number(b.read) || rank(a.notice) - rank(b.notice) || (b.notice.createdAt || 0) - (a.notice.createdAt || 0));
}

/** 账号公告和各订阅自带的公告。同一条公告两边都有时只算一次 */
export function useNotices(): NoticeItem[] {
  const backend = useApp((s) => s.backend);
  const account = useApp((s) => s.account);
  const profiles = useApp((s) => s.profiles);
  const setAccount = useApp((s) => s.setAccount);
  return useMemo(() => {
    const items: NoticeItem[] = [];
    const accountNotices = account?.enabled ? (account.me?.notices ?? []) : [];
    const seen = new Set(accountNotices.map((n) => n.id));
    for (const n of accountNotices) {
      items.push({
        key: `account-${n.id}`,
        source: '账号',
        notice: n,
        read: account!.dismissed.includes(n.id),
        markRead: async () => {
          if (backend) setAccount(await backend.accountDismissNotice(n.id));
        },
      });
    }
    for (const p of profiles) {
      for (const n of p.panel?.notices ?? []) {
        if (seen.has(n.id)) continue;
        items.push({
          key: `${p.id}-${n.id}`,
          source: p.name,
          notice: n,
          read: p.panel!.dismissed.includes(n.id),
          markRead: async () => {
            await backend?.dismissPanelNotice(p.id, n.id);
          },
        });
      }
    }
    return sortNotices(items);
  }, [account, profiles, backend, setAccount]);
}

function openExternal(url?: string | null) {
  if (url) window.open(url, '_blank');
}

function NoticeIcon({ notice, className }: { notice: PanelNotice; className?: string }) {
  const Icon = NOTICE_ICON[notice.level as keyof typeof NOTICE_ICON] ?? Megaphone;
  return <Icon className={cn('size-4 shrink-0', notice.level === 'error' ? 'text-bad' : notice.level === 'warn' ? 'text-warn' : 'text-accent', className)} />;
}

/** 顶栏铃铛：未读数 + 公告中心 */
export function NoticeBell() {
  const items = useNotices();
  const allNotices = useApp((s) => (s.account?.enabled ? s.account.me?.links.notices : undefined));
  const [open, setOpen] = useState(false);
  const [expanded, setExpanded] = useState<string | null>(null);
  const unread = items.filter((i) => !i.read);
  const urgent = unread.some((i) => i.notice.level === 'error' || i.notice.level === 'warn');
  return (
    <PopoverPrimitive.Root open={open} onOpenChange={setOpen}>
      <PopoverPrimitive.Trigger asChild>
        <button
          className="relative grid size-8 shrink-0 place-items-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-fg"
          aria-label={unread.length ? `公告，${unread.length} 条未读` : '公告'}
          data-testid="notice-bell"
        >
          <Bell className="size-4" />
          {unread.length > 0 && (
            <span className={cn('num absolute -top-0.5 -right-0.5 grid h-4 min-w-4 place-items-center rounded-full px-1 text-[10px] font-semibold text-white', urgent ? 'bg-bad' : 'bg-accent')}>
              {unread.length > 9 ? '9+' : unread.length}
            </span>
          )}
        </button>
      </PopoverPrimitive.Trigger>
      <PopoverPrimitive.Portal>
        <PopoverPrimitive.Content
          align="end"
          sideOffset={8}
          collisionPadding={12}
          className="z-50 flex max-h-[min(560px,80vh)] w-[min(380px,calc(100vw-24px))] flex-col overflow-hidden rounded-2xl border border-line bg-elevated shadow-pop"
          data-testid="notice-center"
        >
          <div className="flex items-center gap-2 border-b border-line px-4 py-3">
            <span className="text-[13px] font-semibold">公告</span>
            <span className="text-xs text-subtle">{unread.length ? `${unread.length} 条未读` : '没有未读'}</span>
            {unread.length > 0 && (
              <Button size="xs" variant="ghost" className="ml-auto" icon={<CheckCheck className="size-3.5" />} onClick={() => void Promise.all(unread.map((i) => i.markRead()))}>
                全部标为已读
              </Button>
            )}
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">
            {items.length === 0 ? (
              <div className="px-4 py-10 text-center text-xs text-subtle">暂时没有公告</div>
            ) : (
              items.map((item) => {
                const n = item.notice;
                const isOpen = expanded === item.key;
                return (
                  <div key={item.key} className={cn('border-b border-line px-4 py-3 last:border-b-0', !item.read && 'bg-accent-soft/40')}>
                    <button
                      className="flex w-full items-start gap-2.5 text-left"
                      onClick={() => {
                        setExpanded(isOpen ? null : item.key);
                        if (!item.read) void item.markRead();
                      }}
                    >
                      <NoticeIcon notice={n} className="mt-0.5" />
                      <span className="min-w-0 flex-1">
                        <span className="flex items-center gap-1.5 text-[13px] font-medium">
                          {!item.read && <span className="size-1.5 shrink-0 rounded-full bg-accent" aria-label="未读" />}
                          <span className="truncate">{n.title || '服务商公告'}</span>
                        </span>
                        <span className="mt-0.5 block text-[11px] text-subtle">
                          {item.source}
                          {n.createdAt ? ` · ${formatRelative(n.createdAt)}` : ''}
                        </span>
                        {n.body && <span className={cn('mt-1 block text-xs whitespace-pre-line text-muted', !isOpen && 'line-clamp-2')}>{n.body}</span>}
                      </span>
                    </button>
                    {isOpen && n.url && (
                      <a href={n.url} target="_blank" rel="noreferrer" className="mt-2 ml-6.5 inline-flex items-center gap-1 text-xs text-accent hover:underline">
                        {isExpiry(n) ? '去续费' : '查看详情'}
                        <ExternalLink className="size-3" />
                      </a>
                    )}
                  </div>
                );
              })
            )}
          </div>
          {allNotices && /^https?:\/\//.test(allNotices) && (
            <button className="flex items-center justify-center gap-1 border-t border-line px-4 py-2.5 text-xs text-accent hover:bg-surface-2" onClick={() => openExternal(allNotices)}>
              查看全部历史公告
              <ExternalLink className="size-3" />
            </button>
          )}
        </PopoverPrimitive.Content>
      </PopoverPrimitive.Portal>
    </PopoverPrimitive.Root>
  );
}

/**
 * 弹窗提醒：符合条件的未读公告逐条弹出。
 * 窗口不可见（静默启动到托盘）、更新窗口或其他对话框开着时先等着，免得叠在一起。
 */
export function NoticePopup() {
  const items = useNotices();
  const updateOpen = useUpdate((s) => s.open);
  const queue = items.filter(wantsPopup);
  const [current, setCurrent] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const shown = queue.find((i) => i.key === current) ?? null;
  // 页面每秒都在刷新流量，计时器只在待弹的公告变化时重设，否则永远等不到
  const queueKey = queue.map((i) => i.key).join('|');
  const firstKey = useRef('');
  firstKey.current = queue[0]?.key ?? '';

  useEffect(() => {
    if (shown || !queueKey) return;
    const tryShow = () => {
      if (document.visibilityState !== 'visible' || useUpdate.getState().open) return;
      if (document.querySelector('[role="dialog"]')) return;
      if (firstKey.current) setCurrent(firstKey.current);
    };
    // 刚启动或刚关掉上一条时缓一下，别和其他界面抢
    const first = setTimeout(tryShow, 1500);
    const timer = setInterval(tryShow, 3000);
    document.addEventListener('visibilitychange', tryShow);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
      document.removeEventListener('visibilitychange', tryShow);
    };
  }, [shown, queueKey, updateOpen]);

  if (!shown) return null;
  const n = shown.notice;
  const index = queue.findIndex((i) => i.key === shown.key);
  const acknowledge = async () => {
    setBusy(true);
    try {
      await shown.markRead();
    } finally {
      setBusy(false);
      setCurrent(null);
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(v) => !v && void acknowledge()}
      title={
        <span className="flex items-center gap-2">
          <NoticeIcon notice={n} />
          {n.title || '服务商公告'}
        </span>
      }
      desc={`${shown.source}${n.createdAt ? ` · ${formatRelative(n.createdAt)}` : ''}${queue.length > 1 ? ` · 第 ${index + 1} / ${queue.length} 条` : ''}`}
      footer={
        <>
          {n.url && (
            <Button variant="ghost" icon={<ExternalLink className="size-3.5" />} onClick={() => openExternal(n.url)}>
              {isExpiry(n) ? '去续费' : '查看详情'}
            </Button>
          )}
          <Button variant="primary" loading={busy} onClick={() => void acknowledge()} data-testid="notice-popup-ack">
            {queue.length > 1 ? '知道了，下一条' : '知道了'}
          </Button>
        </>
      }
    >
      <div className="text-[13px] leading-relaxed whitespace-pre-line text-muted" data-testid="notice-popup">
        {n.body || '（没有正文）'}
      </div>
    </Dialog>
  );
}

/** 概览页：到期提醒横幅，带续费按钮。点 × 算已读，铃铛里还能看到 */
export function ExpiryBanner({ className }: { className?: string }) {
  const items = useNotices().filter((i) => isExpiry(i.notice) && !i.read);
  if (!items.length) return null;
  return (
    <div className={cn('space-y-2', className)}>
      {items.map((item) => (
        <div key={item.key} className="flex flex-wrap items-center gap-3 rounded-[var(--radius-card)] border border-warn/30 bg-warn-soft px-4 py-3">
          <TriangleAlert className="size-4 shrink-0 text-warn" />
          <div className="min-w-0 flex-1 text-[13px]">
            <span className="font-medium">{item.notice.title}</span>
            {item.notice.body && <span className="ml-2 text-xs text-muted">{item.notice.body}</span>}
          </div>
          {item.notice.url && (
            <Button size="sm" variant="primary" onClick={() => openExternal(item.notice.url)}>
              去续费
            </Button>
          )}
          <button aria-label="关闭提醒" className="shrink-0 rounded-md p-0.5 text-subtle hover:bg-surface-2 hover:text-fg" onClick={() => void item.markRead()}>
            <X className="size-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
