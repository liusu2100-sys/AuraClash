import { readFileSync } from 'node:fs';
import type { Plugin } from 'vite';
import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

const host = process.env.TAURI_DEV_HOST;

/** 国旗只打包两字母国家代码，去掉用不到的地区旗和语言旗（如 au-nsw、ceb） */
function flagSubset(): Plugin {
  return {
    name: 'aura-flag-subset',
    enforce: 'pre',
    load(id) {
      if (!id.split('?')[0].endsWith('@iconify-json/circle-flags/icons.json')) return;
      const data = JSON.parse(readFileSync(id.split('?')[0], 'utf8'));
      const pick = <T>(all: Record<string, T> = {}, want: (k: string) => boolean) => Object.fromEntries(Object.entries(all).filter(([k]) => want(k)));
      const aliases = pick<{ parent: string }>(data.aliases, (k) => k.length === 2);
      const parents = new Set(Object.values(aliases).map((a) => a.parent));
      return JSON.stringify({ ...data, aliases, icons: pick(data.icons, (k) => k.length === 2 || parents.has(k)) });
    },
  };
}

export default defineConfig({
  plugins: [flagSubset(), react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 1421 } : undefined,
    watch: { ignored: ['**/src-tauri/**', '**/core/**'] },
  },
  build: {
    target: 'es2022',
    // 最大的包是按需加载的 YAML 编辑器（约 520 KB），超过这个值说明有大文件混进来了
    chunkSizeWarningLimit: 550,
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.ts', 'src/**/*.test.tsx'],
  },
});
