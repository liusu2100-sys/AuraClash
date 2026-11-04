// 数值、时间与延迟的格式化工具

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];

export function formatBytes(n: number, digits = 1): string {
  if (!Number.isFinite(n) || n <= 0) return '0 B';
  const i = Math.min(Math.floor(Math.log(n) / Math.log(1024)), UNITS.length - 1);
  const v = n / 1024 ** i;
  return `${v.toFixed(i === 0 ? 0 : v >= 100 ? 0 : digits)} ${UNITS[i]}`;
}

export function formatSpeed(n: number): string {
  return `${formatBytes(n)}/s`;
}

/** 拆分为数值与单位，便于大号数字排版 */
export function splitBytes(n: number): [string, string] {
  const s = formatBytes(n);
  const i = s.lastIndexOf(' ');
  return [s.slice(0, i), s.slice(i + 1)];
}

export type LatencyLevel = 'good' | 'ok' | 'bad' | 'none';

export function latencyLevel(ms: number | null | undefined): LatencyLevel {
  if (!ms || ms <= 0) return 'none';
  if (ms < 200) return 'good';
  if (ms < 500) return 'ok';
  return 'bad';
}

/** 没有测速记录时返回 null。0 表示测过但超时。 */
export function latestDelay(history: { delay: number }[] | undefined): number | null {
  if (!history || history.length === 0) return null;
  return history[history.length - 1].delay;
}

export function formatDuration(fromIso: string | number, now = Date.now()): string {
  const start = typeof fromIso === 'number' ? fromIso : Date.parse(fromIso);
  const s = Math.max(0, Math.floor((now - start) / 1000));
  if (s < 60) return `${s}秒`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}分${s % 60}秒`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}时${m % 60}分`;
  return `${Math.floor(h / 24)}天${h % 24}时`;
}

export function formatRelative(unixSeconds: number, now = Date.now()): string {
  if (!unixSeconds) return '从未';
  const diff = Math.floor(now / 1000 - unixSeconds);
  if (diff < 60) return '刚刚';
  if (diff < 3600) return `${Math.floor(diff / 60)} 分钟前`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} 小时前`;
  return `${Math.floor(diff / 86400)} 天前`;
}

export function daysUntil(unixSeconds: number, now = Date.now()): number | null {
  if (!unixSeconds) return null;
  return Math.ceil((unixSeconds * 1000 - now) / 86400000);
}

/** 进程路径/包名取短名 */
export function processLabel(process?: string, path?: string): string {
  if (process) return process;
  if (path) return path.split(/[\\/]/).pop() || path;
  return '';
}

/** 直连/拒绝等内置出口不参与测速 */
export function isBuiltinOutbound(type?: string): boolean {
  return type === 'Direct' || type === 'Reject' || type === 'RejectDrop' || type === 'Pass' || type === 'Compatible';
}
