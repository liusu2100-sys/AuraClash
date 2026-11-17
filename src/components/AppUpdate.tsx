// 客户端更新：概览横幅、更新窗口、导航红点。状态见 store/update.ts。

import { ArrowUpCircle, ExternalLink, TriangleAlert } from 'lucide-react';
import { useApp } from '../store/app';
import { shouldRemind, useUpdate } from '../store/update';
import { Button, cn, Dialog } from './ui';
import { formatBytes } from '../lib/format';

const formatDate = (unix?: number | null) =>
  unix ? new Date(unix * 1000).toLocaleString(undefined, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' }) : '';

/** 设置页导航上的红点 */
export function useUpdateBadge(): boolean {
  const autoRemind = useApp((s) => !!s.settings?.autoCheckUpdate);
  return useUpdate((s) => shouldRemind(s.update, s.snoozed, s.skipped, autoRemind));
}

function openExternal(url?: string | null) {
  if (url) window.open(url, '_blank');
}

/** 概览顶部的更新提醒 */
export function UpdateBanner({ className }: { className?: string }) {
  const autoRemind = useApp((s) => !!s.settings?.autoCheckUpdate);
  const { update, snoozed, skipped, setOpen, snooze, skip } = useUpdate();
  if (!update || !shouldRemind(update, snoozed, skipped, autoRemind)) return null;
  const urgent = update.importance !== 'normal';
  const deadline = update.importance === 'important' && update.enforceAt ? `请在 ${formatDate(update.enforceAt)} 前更新，之后必须更新才能继续使用。` : '';
  return (
    <div
      className={cn('flex flex-wrap items-center gap-3 rounded-[var(--radius-card)] border px-4 py-3', urgent ? 'border-warn/30 bg-warn-soft' : 'border-accent/25 bg-accent-soft', className)}
      data-testid="update-banner"
    >
      <ArrowUpCircle className={cn('size-4 shrink-0', urgent ? 'text-warn' : 'text-accent')} />
      <div className="min-w-0 flex-1 text-[13px]">
        <span className="font-medium">{update.importance === 'forced' ? '需要更新才能继续使用' : urgent ? '重要更新' : '发现新版本'} {update.version}</span>
        <span className="ml-2 text-xs text-muted">当前 {update.currentVersion}{deadline ? ` · ${deadline}` : ''}</span>
      </div>
      <div className="flex shrink-0 gap-1.5">
        {update.importance === 'normal' && <Button size="sm" variant="ghost" onClick={skip}>跳过此版本</Button>}
        {update.importance !== 'forced' && <Button size="sm" variant="ghost" onClick={snooze}>稍后</Button>}
        <Button size="sm" variant="primary" onClick={() => setOpen(true)}>查看</Button>
      </div>
    </div>
  );
}

/** 更新窗口：放在应用外壳里，任何页面都能打开 */
export function UpdateDialog() {
  const backend = useApp((s) => s.backend);
  const { update, open, phase, progress, error, setOpen, install } = useUpdate();
  if (!update) return null;
  const forced = update.importance === 'forced';
  const busy = phase === 'downloading' || phase === 'installing';
  const percent = progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;
  return (
    <Dialog
      open={open}
      onOpenChange={(v) => !busy && setOpen(v)}
      locked={forced || busy}
      title={forced ? '需要更新才能继续使用' : `新版本 ${update.version}`}
      desc={`当前版本 ${update.currentVersion}${update.date ? ` · 发布于 ${new Date(update.date).toLocaleDateString()}` : ''}`}
      footer={
        <>
          {(phase === 'failed' || forced) && update.downloadPage && (
            <Button variant="ghost" icon={<ExternalLink className="size-3.5" />} onClick={() => openExternal(update.downloadPage)}>
              去网页下载
            </Button>
          )}
          {!forced && !busy && <Button onClick={() => setOpen(false)}>稍后</Button>}
          <Button variant="primary" loading={busy} disabled={!backend} onClick={() => backend && void install(backend)}>
            {phase === 'installing' ? '正在安装…' : phase === 'downloading' ? (percent !== null ? `下载中 ${percent}%` : '下载中…') : phase === 'failed' ? '重试' : '下载并安装'}
          </Button>
        </>
      }
    >
      <div className="space-y-3 text-[13px]">
        {forced && (
          <p className="text-warn">
            当前版本 {update.currentVersion} 已停止支持{update.minimumVersion ? `（最低 ${update.minimumVersion}）` : ''}，更新后才能继续使用。
          </p>
        )}
        {update.notes ? (
          <div className="max-h-56 overflow-auto rounded-lg border border-line bg-surface-2 px-3 py-2 text-xs leading-relaxed whitespace-pre-wrap text-muted">{update.notes}</div>
        ) : (
          <p className="text-muted">这个版本没有填写更新说明。</p>
        )}
        {busy && (
          <div className="space-y-1">
            <div className="h-1.5 overflow-hidden rounded-full bg-surface-2">
              <div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${percent ?? 15}%` }} />
            </div>
            <div className="text-xs text-subtle">
              {phase === 'installing' ? '下载完成，正在安装，完成后自动重启' : progress ? `已下载 ${formatBytes(progress.downloaded)}${progress.total ? ` / ${formatBytes(progress.total)}` : ''}` : '正在连接下载地址…'}
            </div>
          </div>
        )}
        {phase === 'failed' && error && (
          <p className="flex items-start gap-1.5 text-xs text-bad">
            <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
            <span>
              {error}
              {update.downloadPage ? '。可以点“去网页下载”手动安装，账号和设置都会保留。' : ''}
            </span>
          </p>
        )}
        <p className="text-xs text-subtle">安装时代理会断开几秒，装好后应用自动重启并恢复连接。</p>
      </div>
    </Dialog>
  );
}
