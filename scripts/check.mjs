// 在本机跑全部检查，代替 GitHub 上的自动检查。
// 用法：npm run check            全部（约 30 分钟，第一次要建镜像，更久）
//       npm run check -- web go  只跑其中几组，组名见下面
// 每组的完整输出在 packages/check/ 下。
// 覆盖不到的：Windows 服务的系统测试要真的 Windows，用 npm run pack -- windows-test 打出来拿过去跑。
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { arch } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const LOGS = join(ROOT, 'packages/check');
const WINDOWS = 'x86_64-pc-windows-msvc';
const native = arch() === 'arm64' ? { deb: 'arm64', go: 'arm64', rust: 'aarch64-unknown-linux-gnu' } : { deb: 'amd64', go: 'amd64', rust: 'x86_64-unknown-linux-gnu' };
const linuxName = native.deb === 'amd64' ? 'linux' : 'linux-arm64';
if (existsSync('/opt/homebrew/opt/rustup/bin')) process.env.PATH = `/opt/homebrew/opt/rustup/bin:${process.env.PATH}`;

const sh = (script, cwd = '.') => ({ cmd: 'bash', args: ['-euo', 'pipefail', '-c', script], cwd });
const core = (triple) => sh(`TAURI_TARGET_TRIPLE=${triple} node scripts/build-core.mjs`);
const CLIPPY = 'cargo clippy --locked --all-targets';
// Docker 的内存通常不大：不带调试信息，少开几个并行，否则链接器会被杀掉；限住内存，不挤别的容器
const LEAN = 'export CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=4';
// 在打包用的镜像里跑：源码同步到卷里，编译缓存和打包共用
const box = (name, platform, script) => sh(`docker run --rm --memory 5g ${platform ? `--platform ${platform}` : ''} -v "$PWD:/src:ro" -v aura-pack-${name}-work:/work -v aura-pack-${name}-registry:/opt/cargo/registry -v aura-pack-${name}-cache:/cache aura-pack-${name} bash -euo pipefail -c '
rsync -a --delete --exclude /.git --exclude node_modules --exclude target --exclude /packages /src/ /work/
cd /work
${LEAN}
${script}'`);

const GROUPS = {
  go: [['内核：格式、静态检查、测试', sh('test -z "$(gofmt -l .)" && go vet ./... && go test -race ./...', 'core')], ['内核：三个系统都能编译', sh('for os in darwin linux windows; do GOOS=$os GOARCH=amd64 CGO_ENABLED=0 go build -tags with_gvisor -o /dev/null .; done', 'core')]],
  web: [['界面：类型检查和测试', sh('npm run -s typecheck && npm test --silent')], ['界面：构建', sh('npm run -s build')]],
  mac: [
    ['客户端（macOS）：测试', sh('npm run -s core:build && npm run -s isolation:build && cd src-tauri && cargo test --locked')],
    ['客户端（macOS）：静态检查', sh(`${CLIPPY} -- -D warnings && ${CLIPPY} --features isolation-test -- -D warnings`, 'src-tauri')],
  ],
  guard: [
    ['隔离引擎：测试和故障穷举', sh('cargo test --locked --features fake', 'guard')],
    ['隔离引擎：静态检查', sh(`${CLIPPY} --features fake -- -D warnings && ${CLIPPY} -- -D warnings`, 'guard')],
    ['隔离服务：测试和静态检查', sh(`cargo test --locked && ${CLIPPY} -- -D warnings`, 'guard/service')],
  ],
  linux: [
    ['准备 Linux 内核', core(native.rust)],
    ['隔离服务（Linux）：测试和静态检查', box(linuxName, `linux/${native.deb}`, `cd guard/service && cargo test --locked && ${CLIPPY} -- -D warnings && ${CLIPPY} --features test-hooks -- -D warnings`)],
    ['客户端（Linux）：测试', box(linuxName, `linux/${native.deb}`, 'cd src-tauri && cargo test --locked')],
    ['客户端（Linux）：静态检查', box(linuxName, `linux/${native.deb}`, `cd src-tauri && ${CLIPPY} -- -D warnings`)],
    [
      '隔离服务（Linux）：系统测试，真实 nftables、TUN、路由',
      sh(`
docker run --rm --memory 5g --platform linux/${native.deb} -v "$PWD:/src:ro" -v "$PWD/packages/check:/out" -v aura-pack-${linuxName}-work:/work -v aura-pack-${linuxName}-registry:/opt/cargo/registry aura-pack-${linuxName} bash -euo pipefail -c '
rsync -a --delete --exclude /.git --exclude node_modules --exclude target --exclude /packages /src/ /work/; cd /work/guard/service
cargo build --locked --release --features test-hooks --target-dir target/hooks; cp target/hooks/release/aura-isolation /out/'
guard/service/tests/netns/run.sh packages/check/aura-isolation src-tauri/binaries/aura-core-${native.rust}`),
    ],
  ],
  deb: [['安装包（Debian 13）：安装、升级、授权、断网时卸载', sh(`f=$(ls -t packages/*_${native.deb}.deb 2>/dev/null | head -1); [ -n "$f" ] || { echo "先运行 npm run pack -- ${linuxName}"; exit 1; }; guard/service/tests/deb/run.sh "$f"`)]],
  windows: [
    ['准备 Windows 内核', core(WINDOWS)],
    ['隔离服务（Windows）：静态检查', box('windows', '', `cd guard/service && cargo xwin clippy --locked --all-targets --target ${WINDOWS} -- -D warnings && cargo xwin clippy --locked --all-targets --target ${WINDOWS} --features test-hooks -- -D warnings`)],
    ['客户端（Windows）：静态检查', box('windows', '', `cd src-tauri && cargo xwin clippy --locked --all-targets --target ${WINDOWS} -- -D warnings`)],
    [
      '单元测试（Windows，用 Wine 跑）',
      sh(`
[ "$(uname -m)" = x86_64 ] || docker run --rm --platform linux/amd64 ubuntu:22.04 true || { echo "Docker 里的 x64 模拟没在运行，重启 Docker Desktop 后再跑"; exit 75; }
docker build -q --platform linux/amd64 -t aura-pack-wine -f scripts/pack/wine.Dockerfile scripts/pack
docker run --rm --memory 5g -v "$PWD:/src:ro" -v "$PWD/packages/check:/out" -v aura-pack-windows-work:/work -v aura-pack-windows-registry:/opt/cargo/registry -v aura-pack-windows-cache:/cache aura-pack-windows bash -euo pipefail -c '
rsync -a --delete --exclude /.git --exclude node_modules --exclude target --exclude /packages /src/ /work/; cd /work
${LEAN}
pick() { sed -n "s/.*(\\(target[^)]*\\.exe\\)).*/\\1/p" | head -1; }
s=$(cd guard/service && cargo xwin test --locked --no-run --target ${WINDOWS} 2>&1 | tee /dev/stderr | pick); cp guard/service/$s /out/win-service-tests.exe
g=$(cd guard && cargo xwin test --locked --no-run --lib --target ${WINDOWS} 2>&1 | tee /dev/stderr | pick); cp guard/$g /out/win-engine-tests.exe'
docker run --rm --platform linux/amd64 -v "$PWD/packages/check:/t:ro" aura-pack-wine bash -c 'for t in service engine; do wine /t/win-$t-tests.exe 2>&1 | tee /tmp/o; grep -q "test result: ok" /tmp/o || exit 1; done'`),
    ],
  ],
};

if (process.platform === 'win32') {
  console.error('Windows 上没有 bash，跑不了这个脚本，命令见 docs/LOCAL_BUILD.md 的“在 Windows 上”');
  process.exit(2);
}
const asked = process.argv.slice(2);
for (const g of asked) if (!GROUPS[g]) throw new Error(`没有这一组：${g}。可选 ${Object.keys(GROUPS).join(' ')}`);
const groups = (asked.length ? asked : Object.keys(GROUPS)).filter((g) => g !== 'mac' || process.platform === 'darwin');
mkdirSync(LOGS, { recursive: true });
const images = groups.some((g) => g === 'linux') ? [linuxName] : [];
if (groups.includes('windows')) images.push('windows');
for (const i of images) {
  if (spawnSync('docker', ['image', 'inspect', `aura-pack-${i}`]).status !== 0) {
    console.error(`先运行一次 npm run pack -- ${i}，建好编译环境`);
    process.exit(2);
  }
}
let failed = 0;
const skipped = [];
for (const g of groups) {
  for (const [i, [name, job]] of GROUPS[g].entries()) {
    const at = Date.now();
    process.stdout.write(`· ${name} …`);
    const r = spawnSync(job.cmd, job.args, { cwd: join(ROOT, job.cwd), env: process.env, maxBuffer: 1 << 30 });
    const log = join(LOGS, `${g}-${i + 1}.log`);
    writeFileSync(log, Buffer.concat([r.stdout ?? Buffer.alloc(0), r.stderr ?? Buffer.alloc(0)]));
    const ok = r.status === 0;
    // 75：环境不具备，不是测试没过，单独列出来
    if (r.status === 75) {
      skipped.push(name);
      console.log(`\r－ ${name}：没跑，${r.stdout.toString().trim().split('\n').pop()}`);
      continue;
    }
    if (!ok) failed++;
    const text = readFileSync(log, 'utf8');
    const count = [...text.matchAll(/test result: ok\. (\d+) passed/g)].reduce((n, m) => n + Number(m[1]), 0);
    const total = /总计 (\d+)，通过 (\d+)/.exec(text);
    console.log(`\r${ok ? '✓' : '✗'} ${name}${count ? `，${count} 项` : total ? `，${total[2]}/${total[1]}` : ''}（${Math.round((Date.now() - at) / 1000)} 秒）`);
    if (!ok) console.log(`  日志 ${log}\n${text.trimEnd().split('\n').slice(-12).map((l) => `    ${l}`).join('\n')}`);
  }
}
console.log(failed ? `\n${failed} 项没过` : skipped.length ? '\n跑了的都通过' : '\n全部通过');
if (skipped.length) console.log(`没跑：${skipped.join('、')}`);
process.exit(failed ? 1 : skipped.length ? 75 : 0);
