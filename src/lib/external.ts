// 用系统浏览器打开网页。
// 应用里的 window.open 没有新窗口处理，Mac 上点了没反应，所以走系统的打开方式。

import { isTauri } from './backend';

export async function openExternal(url?: string | null): Promise<void> {
  if (!url || !/^https?:\/\//i.test(url)) return;
  if (isTauri()) {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(url);
    return;
  }
  window.open(url, '_blank', 'noopener');
}
