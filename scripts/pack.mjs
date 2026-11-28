// 在本机打各平台的安装包，不用 GitHub。macOS 和 Windows 上都能用。
// 用法：npm run pack -- linux windows macos    （不写平台就全打）
//   linux    x64 的 deb，含隔离服务。在 Docker 里编译
//   linux-arm64  arm64 的 deb。Apple 芯片的 Mac 上用它在原生容器里跑安装包测试
//   windows  x64 的安装程序，含隔离服务。在 Windows 上直接编译，别的系统在 Docker 里交叉编译
//   macos    arm64 和 x64 的 app、dmg，临时签名。只能在 macOS 上打
//   windows-test  Windows 隔离服务的系统测试包，拿到一次性的 Windows 机器上跑
// 产物在 packages/，附 SHA256SUMS。
// 运营版照旧用环境变量：AURA_API_BASE、AURA_LEASE_PUBLIC_KEY、AURA_UPDATER_PUBKEY；
// 要打更新包时设 TAURI_SIGNING_PRIVATE_KEY（私钥内容或文件路径）和 TAURI_SIGNING_PRIVATE_KEY_PASSWORD。
import { createHash } from 'node:crypto';
import { execFileSync, spawnSync } from 'node:child_process';
import { arch as hostArch } from 'node:os';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const OUT = join(ROOT, 'packages');
const LINUX = 'x86_64-unknown-linux-gnu';
const WINDOWS = 'x86_64-pc-windows-msvc';
const PASS = ['AURA_API_BASE', 'AURA_LEASE_PUBLIC_KEY', 'AURA_UPDATER_PUBKEY', 'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD'];
const signing = !!process.env.TAURI_SIGNING_PRIVATE_KEY;
// 界面在本机构建一次，各平台共用
const COMMON = { build: { beforeBuildCommand: null }, ...(signing ? { bundle: { createUpdaterArtifacts: true } } : {}) };

const onWindows = process.platform === 'win32';
const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { cwd: ROOT, stdio: 'inherit', ...opts });
// Windows 上的 npm、npx 是 .cmd，不能直接启动，改成用 node 跑它们的脚本
const npm = (...args) => (process.env.npm_execpath ? run(process.execPath, [process.env.npm_execpath, ...args]) : run('npm', args));
const tauri = (args, opts) => run(process.execPath, [join(ROOT, 'node_modules/@tauri-apps/cli/tauri.js'), ...args], opts);
const read = (cmd, args) => execFileSync(cmd, args, { cwd: ROOT }).toString().trim();
const step = (text) => console.log(`\n—— ${text}`);

function rustVersion() {
  const path = ['/opt/homebrew/opt/rustup/bin/rustc', 'rustc'].find((p) => p === 'rustc' || existsSync(p));
  return read(path, ['--version']).split(' ')[1];
}

function image(name, platform, file = name) {
  const cli = JSON.parse(readFileSync(join(ROOT, 'package-lock.json'), 'utf8')).packages['node_modules/@tauri-apps/cli'].version;
  const tag = `aura-pack-${name}`;
  run('docker', ['build', '-q', ...(platform ? ['--platform', platform] : []), '-t', tag, '--build-arg', `RUST=${rustVersion()}`, '--build-arg', `TAURI_CLI=${cli}`, '-f', `scripts/pack/${file}.Dockerfile`, 'scripts/pack']);
  return tag;
}

/** 异架构的容器要靠模拟。模拟的登记是整个虚拟机共用的，被别的特权容器清掉时，错误只有一句 exec format error */
function emulation(arch) {
  if (arch === { arm64: 'arm64', x64: 'amd64' }[hostArch()]) return;
  const r = spawnSync('docker', ['run', '--rm', '--platform', `linux/${arch}`, 'ubuntu:22.04', 'true']);
  if (`${r.stderr}`.includes('exec format error')) throw new Error(`Docker 里的 ${arch} 模拟没在运行，重启 Docker Desktop 后再打`);
}

/** 源码同步到容器自己的卷里编译：不碰本机的 target，编译缓存也留得住 */
function inDocker(name, platform, script, file) {
  const tag = image(name, platform, file);
  const env = PASS.filter((k) => process.env[k] !== undefined).flatMap((k) => ['-e', k]);
  run('docker', [
    'run', '--rm', ...(platform ? ['--platform', platform] : []), ...env,
    '-v', `${ROOT}:/src:ro`, '-v', `${OUT}:/out`, '-v', `aura-pack-${name}-work:/work`, '-v', `aura-pack-${name}-registry:/opt/cargo/registry`, '-v', `aura-pack-${name}-cache:/cache`,
    tag, 'bash', '-euo', 'pipefail', '-c',
    `rsync -a --delete --exclude /.git --exclude node_modules --exclude target --exclude /packages /src/ /work/\ncd /work\n${script}`,
  ]);
}

function core(triple) {
  run('node', ['scripts/build-core.mjs'], { env: { ...process.env, TAURI_TARGET_TRIPLE: triple } });
}

const q = (v) => `'${JSON.stringify(v).replaceAll("'", `'\\''`)}'`;

function linux(arch = 'amd64') {
  emulation(arch);
  const triple = { amd64: LINUX, arm64: 'aarch64-unknown-linux-gnu' }[arch];
  core(triple);
  inDocker(arch === 'amd64' ? 'linux' : `linux-${arch}`, `linux/${arch}`, `
(cd guard/service && cargo build --locked --release)
tauri build --target ${triple} --bundles deb --config ${q(COMMON)} --config src-tauri/tauri.isolation.linux.conf.json
cp src-tauri/target/${triple}/release/bundle/deb/*.deb* /out/`, 'linux');
}

const SERVICE = join(ROOT, 'guard/service');

/** 在 Windows 上直接编译。要在 guard/service 里跑 cargo，那里的配置把运行库编进程序 */
function windowsNative() {
  core(WINDOWS);
  run('cargo', ['build', '--locked', '--release', '--target', WINDOWS], { cwd: SERVICE });
  copyFileSync(join(SERVICE, 'target', WINDOWS, 'release/aura-isolation.exe'), join(ROOT, `src-tauri/binaries/aura-isolation-${WINDOWS}.exe`));
  tauri(['build', '--target', WINDOWS, '--bundles', 'nsis', '--config', JSON.stringify(COMMON), '--config', 'src-tauri/tauri.isolation.windows.conf.json']);
  const bundle = join(ROOT, 'src-tauri/target', WINDOWS, 'release/bundle/nsis');
  for (const f of readdirSync(bundle).filter((f) => /-setup\.exe(\.sig)?$/.test(f))) copyFileSync(join(bundle, f), join(OUT, f));
}

function windowsTestNative() {
  core(WINDOWS);
  run('cargo', ['build', '--locked', '--release', '--target', WINDOWS, '--features', 'test-hooks', '--target-dir', 'target/hooks'], { cwd: SERVICE });
  const messages = execFileSync('cargo', ['test', '--locked', '--no-run', '--target', WINDOWS, '--message-format=json'], { cwd: SERVICE, stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 1 << 28 }).toString();
  const unit = messages.split('\n').filter((l) => l.startsWith('{')).map((l) => JSON.parse(l)).filter((m) => m.executable && m.profile?.test).pop().executable;
  const dir = join(OUT, 'windows-isolation-test');
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  copyFileSync(join(SERVICE, 'target/hooks', WINDOWS, 'release/aura-isolation.exe'), join(dir, 'aura-isolation.exe'));
  copyFileSync(join(ROOT, `src-tauri/binaries/aura-core-${WINDOWS}.exe`), join(dir, `aura-core-${WINDOWS}.exe`));
  copyFileSync(join(SERVICE, 'tests/windows/run.py'), join(dir, 'run.py'));
  copyFileSync(unit, join(dir, 'unit-tests.exe'));
  writeFileSync(join(dir, 'run.cmd'), ['@echo off', 'cd /d %~dp0', 'unit-tests.exe || goto end', `python run.py aura-isolation.exe aura-core-${WINDOWS}.exe`, ':end', 'pause', ''].join('\r\n'));
}

function windows() {
  core(WINDOWS);
  inDocker('windows', '', `
(cd guard/service && cargo xwin build --locked --release --target ${WINDOWS})
cp guard/service/target/${WINDOWS}/release/aura-isolation.exe src-tauri/binaries/aura-isolation-${WINDOWS}.exe
tauri build --runner cargo-xwin --target ${WINDOWS} --bundles nsis --config ${q(COMMON)} --config src-tauri/tauri.isolation.windows.conf.json
cp src-tauri/target/${WINDOWS}/release/bundle/nsis/*-setup.exe* /out/`);
}

function windowsTest() {
  core(WINDOWS);
  inDocker('windows', '', `
(cd guard/service && cargo xwin build --locked --release --target ${WINDOWS} --features test-hooks --target-dir target/hooks && cargo xwin test --locked --no-run --target ${WINDOWS})
rm -rf /out/windows-isolation-test && mkdir -p /out/windows-isolation-test
cp guard/service/target/hooks/${WINDOWS}/release/aura-isolation.exe src-tauri/binaries/aura-core-${WINDOWS}.exe guard/service/tests/windows/run.py /out/windows-isolation-test/
cp $(ls -t guard/service/target/${WINDOWS}/debug/deps/aura_isolation-*.exe guard/service/target/${WINDOWS}/debug/build/*/out/aura_isolation-*.exe 2>/dev/null | head -1) /out/windows-isolation-test/unit-tests.exe
printf '@echo off\\r\\ncd /d %%~dp0\\r\\nunit-tests.exe || goto end\\r\\npython run.py aura-isolation.exe aura-core-${WINDOWS}.exe\\r\\n:end\\r\\npause\\r\\n' > /out/windows-isolation-test/run.cmd`);
}

function macos() {
  if (process.platform !== 'darwin') throw new Error('macOS 的安装包只能在 macOS 上打');
  const installed = read(existsSync('/opt/homebrew/opt/rustup/bin/rustup') ? '/opt/homebrew/opt/rustup/bin/rustup' : 'rustup', ['target', 'list', '--installed']);
  for (const triple of ['aarch64-apple-darwin', 'x86_64-apple-darwin']) {
    if (!installed.includes(triple)) {
      console.log(`跳过 ${triple}：先运行 rustup target add ${triple}`);
      continue;
    }
    core(triple);
    run('node', ['scripts/build-isolation.mjs'], { env: { ...process.env, TAURI_TARGET_TRIPLE: triple } });
    // 没有证书时用临时签名，签名要完整：只有链接器签名的包，下载后会被系统当成损坏。
    // 严格隔离服务按签名摘要认程序，还要求 hardened runtime，临时签名也一样开
    const config = { ...COMMON, bundle: { ...COMMON.bundle, macOS: { signingIdentity: process.env.APPLE_SIGNING_IDENTITY ?? '-', hardenedRuntime: true } } };
    // CI=true：不打开访达排版窗口
    tauri(['build', '--target', triple, '--bundles', 'app,dmg', '--config', JSON.stringify(config)], { env: { ...process.env, CI: 'true' } });
    const bundle = join(ROOT, 'src-tauri/target', triple, 'release/bundle');
    const app = join(bundle, 'macos/AuraClash.app');
    run('codesign', ['--verify', '--deep', '--strict', app]);
    for (const f of readdirSync(join(bundle, 'dmg')).filter((f) => f.endsWith('.dmg'))) copyFileSync(join(bundle, 'dmg', f), join(OUT, f));
    for (const f of readdirSync(join(bundle, 'macos')).filter((f) => /\.tar\.gz(\.sig)?$/.test(f))) copyFileSync(join(bundle, 'macos', f), join(OUT, f.replace('.app.', `_${triple.split('-')[0]}.app.`)));
  }
}

const TARGETS = { linux: () => linux(), 'linux-arm64': () => linux('arm64'), windows: onWindows ? windowsNative : windows, macos, 'windows-test': onWindows ? windowsTestNative : windowsTest };
const asked = process.argv.slice(2);
// Windows 上默认只打 Windows 的；Linux 的要 Docker，要打就写明
const list = asked.length ? asked : onWindows ? ['windows'] : ['linux', 'windows', ...(process.platform === 'darwin' ? ['macos'] : [])];
for (const t of list) if (!TARGETS[t]) throw new Error(`不认识的平台：${t}`);
if (process.env.TAURI_SIGNING_PRIVATE_KEY_PATH && !signing) throw new Error('打更新包请用 TAURI_SIGNING_PRIVATE_KEY，值可以是私钥文件的路径');
// 值是路径时换成内容：容器里看不到本机的文件
if (signing && existsSync(process.env.TAURI_SIGNING_PRIVATE_KEY)) process.env.TAURI_SIGNING_PRIVATE_KEY = readFileSync(process.env.TAURI_SIGNING_PRIVATE_KEY, 'utf8').trim();

// cargo 可能不在默认路径里
if (existsSync('/opt/homebrew/opt/rustup/bin')) process.env.PATH = `/opt/homebrew/opt/rustup/bin:${process.env.PATH}`;
mkdirSync(OUT, { recursive: true });
step('构建界面');
npm('run', 'build');
const failed = [];
for (const t of list) {
  const at = Date.now();
  step(`打包 ${t}`);
  try {
    TARGETS[t]();
    console.log(`—— ${t} 完成，用了 ${Math.round((Date.now() - at) / 1000)} 秒`);
  } catch (e) {
    failed.push(t);
    console.error(`—— ${t} 失败：${e.message.split('\n')[0]}`);
  }
}
const files = readdirSync(OUT).filter((f) => /\.(deb|exe|dmg|tar\.gz)$/.test(f)).sort();
rmSync(join(OUT, 'SHA256SUMS'), { force: true });
writeFileSync(join(OUT, 'SHA256SUMS'), files.map((f) => `${createHash('sha256').update(readFileSync(join(OUT, f))).digest('hex')}  ${f}\n`).join(''));
step('packages/');
for (const f of files) console.log(`  ${f}`);
if (failed.length) {
  console.error(`\n没打成：${failed.join('、')}`);
  process.exit(1);
}
