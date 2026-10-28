// 构建 AuraCore（Go）并放到 Tauri sidecar 目录，文件名带目标三元组后缀。
import { execSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const triple = process.env.TAURI_TARGET_TRIPLE
  || execSync('rustc -vV').toString().match(/host: (\S+)/)[1];

const goTarget = {
  'aarch64-apple-darwin': ['darwin', 'arm64'],
  'x86_64-apple-darwin': ['darwin', 'amd64'],
  'x86_64-pc-windows-msvc': ['windows', 'amd64'],
  'aarch64-pc-windows-msvc': ['windows', 'arm64'],
  'x86_64-unknown-linux-gnu': ['linux', 'amd64'],
  'aarch64-unknown-linux-gnu': ['linux', 'arm64'],
}[triple];
if (!goTarget) throw new Error(`不支持的目标平台：${triple}`);

const [goos, goarch] = goTarget;
const ext = goos === 'windows' ? '.exe' : '';
const outDir = join(root, 'src-tauri', 'binaries');
mkdirSync(outDir, { recursive: true });
const out = join(outDir, `aura-core-${triple}${ext}`);
const mihomoVersion = execSync('go list -m -f "{{.Version}}" github.com/metacubex/mihomo', { cwd: join(root, 'core') }).toString().trim();
const ldflags = `-s -w -X github.com/metacubex/mihomo/constant.Version=${mihomoVersion}`;

console.log(`构建 AuraCore → ${out}`);
execSync(`go build -trimpath -tags with_gvisor -ldflags "${ldflags}" -o "${out}" .`, {
  cwd: join(root, 'core'),
  stdio: 'inherit',
  env: { ...process.env, GOOS: goos, GOARCH: goarch, CGO_ENABLED: '0' },
});
