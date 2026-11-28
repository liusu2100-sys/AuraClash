// 编译 macOS 的严格隔离服务，放到 Tauri 随包程序的位置（src-tauri/binaries/aura-isolation-<目标>）。
// macOS 的配置把它列为随包程序，文件不在时 tauri dev、tauri build 都会失败，所以开发和打包前都要先跑一次。
// Linux、Windows 的服务由 npm run pack 单独编译，这里什么都不做。
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'darwin') {
  console.log('只有 macOS 需要单独编译隔离服务，跳过');
  process.exit(0);
}
const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const triple = process.env.TAURI_TARGET_TRIPLE || (process.arch === 'arm64' ? 'aarch64-apple-darwin' : 'x86_64-apple-darwin');
if (!triple.endsWith('-apple-darwin')) throw new Error('不是 macOS 的目标：' + triple);
const service = join(root, 'guard/service');
execFileSync('cargo', ['build', '--locked', '--release', '--target', triple], { cwd: service, stdio: 'inherit' });
const out = join(root, 'src-tauri/binaries');
mkdirSync(out, { recursive: true });
copyFileSync(join(service, 'target', triple, 'release/aura-isolation'), join(out, `aura-isolation-${triple}`));
console.log(`隔离服务：src-tauri/binaries/aura-isolation-${triple}`);
