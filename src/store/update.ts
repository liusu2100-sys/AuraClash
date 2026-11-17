// 客户端更新的状态：检查结果、提醒是否显示、下载进度。
//
// 提醒规则：
// - 普通更新：开了“自动提醒”才在概览显示横幅，可以“稍后”（本次运行不再提醒）或“跳过此版本”
// - 重要更新：每次启动都提醒，不能跳过
// - 强制更新：低于最低版本且过了强制时间，弹出关不掉的更新窗口
// 检查本身总会进行（启动 8 秒后，之后每 6 小时），这样关了自动提醒也收得到重要和强制更新。

import { create } from 'zustand';
import type { Backend } from '../lib/backend';
import type { AppUpdate } from '../lib/types';

const SKIP_KEY = 'aura:update-skip';
const CHECK_INTERVAL = 6 * 3600 * 1000;

function readSkip(): string {
  try {
    return localStorage.getItem(SKIP_KEY) ?? '';
  } catch {
    return '';
  }
}

interface UpdateStore {
  update: AppUpdate | null;
  /** 更新窗口是否打开 */
  open: boolean;
  /** 本次运行点过“稍后” */
  snoozed: boolean;
  skipped: string;
  phase: 'idle' | 'checking' | 'downloading' | 'installing' | 'failed';
  progress: { downloaded: number; total?: number | null } | null;
  error: string | null;
  check(backend: Backend, manual: boolean): Promise<AppUpdate | null>;
  install(backend: Backend): Promise<void>;
  setOpen(open: boolean): void;
  snooze(): void;
  skip(): void;
}

export const useUpdate = create<UpdateStore>((set, get) => ({
  update: null,
  open: false,
  snoozed: false,
  skipped: readSkip(),
  phase: 'idle',
  progress: null,
  error: null,
  async check(backend, manual) {
    if (get().phase === 'downloading' || get().phase === 'installing') return get().update;
    if (manual) set({ phase: 'checking' });
    try {
      const update = await backend.checkAppUpdate();
      set({ update, phase: 'idle', error: null });
      // 强制更新直接弹窗；手动检查到更新也打开窗口
      if (update && (update.importance === 'forced' || manual)) set({ open: true });
      return update;
    } catch (e) {
      set({ phase: 'idle' });
      if (manual) throw e;
      return null;
    } finally {
      if (manual && get().phase === 'checking') set({ phase: 'idle' });
    }
  },
  async install(backend) {
    set({ phase: 'downloading', progress: null, error: null });
    const off = backend.onEvent<{ downloaded: number; total?: number | null }>('app-update-progress', (p) => {
      set({ progress: p, phase: p.total && p.downloaded >= p.total ? 'installing' : 'downloading' });
    });
    try {
      // 成功时应用会重启，不会返回
      await backend.installAppUpdate();
    } catch (e) {
      set({ phase: 'failed', error: String(e).replace(/^Error:\s*/, '') });
    } finally {
      off();
    }
  },
  setOpen(open) {
    // 强制更新的窗口关不掉
    if (!open && get().update?.importance === 'forced') return;
    set({ open, ...(open ? {} : { error: null, phase: get().phase === 'failed' ? 'idle' : get().phase }) });
  },
  snooze() {
    set({ snoozed: true });
  },
  skip() {
    const version = get().update?.version ?? '';
    try {
      localStorage.setItem(SKIP_KEY, version);
    } catch {
      // 存不下就只在本次运行生效
    }
    set({ skipped: version, snoozed: true });
  },
}));

/** 概览横幅和导航红点要不要显示 */
export function shouldRemind(update: AppUpdate | null, snoozed: boolean, skipped: string, autoRemind: boolean): boolean {
  if (!update) return false;
  if (update.importance === 'forced') return true;
  if (snoozed) return false;
  if (update.importance === 'important') return true;
  return autoRemind && skipped !== update.version;
}

/** 启动 8 秒后检查，之后每 6 小时检查一次。返回停止函数。 */
export function scheduleUpdateChecks(backend: Backend): () => void {
  const run = () => void useUpdate.getState().check(backend, false);
  const first = setTimeout(run, 8000);
  const timer = setInterval(run, CHECK_INTERVAL);
  return () => {
    clearTimeout(first);
    clearInterval(timer);
  };
}
