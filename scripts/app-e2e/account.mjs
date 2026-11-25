// 账号的真实应用实测：独立 identifier 编译的应用 + 真实内核 + 真实 netboard，在真实 WebView 里操作登录页。
// 用法：NETBOARD_DIR=<含 /api/v1 的 netboard 目录> npm run test:app:account（仅 macOS，先 npm run core:build）。
// 不改动系统代理，令牌存在隔离目录的文件里，不碰真实钥匙串。
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { PROJECT, FT, TARGET, HOME, TMP, DATA, APP, sleep, results, sec, t, ok, eq, rejects, until, js, inv, startVite, launch, killApp, appPids, corePid, alive, socksNode, curl, driver } from './lib.mjs';

const NETBOARD = process.env.NETBOARD_DIR;
if (!NETBOARD || !fs.existsSync(path.join(NETBOARD, 'public/api/v1/me.php'))) {
  console.error('需要用 NETBOARD_DIR 指定包含 /api/v1 的 netboard 目录');
  process.exit(2);
}

ok(HOME.startsWith(FT) && DATA.endsWith('io.github.auraclash.ft'), '隔离目录异常');
const proxyBefore = execFileSync('scutil', ['--proxy']).toString();
killApp('SIGKILL');

execFileSync('cargo', ['build', '--no-default-features'], {
  cwd: path.join(PROJECT, 'src-tauri'),
  env: { ...process.env, TAURI_CONFIG: JSON.stringify({ identifier: 'io.github.auraclash.ft', build: { devUrl: `http://localhost:${process.env.AURA_E2E_PORT || 1420}` } }), CARGO_TARGET_DIR: TARGET },
  stdio: ['ignore', 'ignore', 'inherit'],
});

fs.rmSync(HOME, { recursive: true, force: true });
fs.rmSync(TMP, { recursive: true, force: true });
fs.mkdirSync(path.join(DATA, 'core'), { recursive: true });
fs.mkdirSync(TMP, { recursive: true });
const realCore = path.join(process.env.HOME, 'Library/Application Support/io.github.auraclash/core');
for (const f of ['geoip.metadb', 'geosite.dat', 'geoip.dat', 'ASN.mmdb']) {
  for (const from of [path.join(FT, f), path.join(realCore, f)]) {
    if (fs.existsSync(from)) {
      fs.copyFileSync(from, path.join(DATA, 'core', f));
      break;
    }
  }
}
fs.writeFileSync(path.join(DATA, 'settings.json'), JSON.stringify({ mixedPort: 27890, controllerPort: 27897, auraPort: 27898, secret: 'ft-secret', systemProxy: false, tunEnabled: false, autoCheckUpdate: false }));

// —— 上游订阅和 netboard ——
const node = await socksNode('managed-fixture');
let probeDelay = 0;
let probeFailure = false;
const target = http.createServer((req, res) => {
  // /bytes/<数量>：经代理下载指定大小，用来产生真实流量。分 8 段、约 1.2 秒发完：
  // 内核每 250 毫秒看一次连接表，本机瞬间下载完的连接归不到节点上
  const size = Number(/^\/bytes\/(\d+)/.exec(req.url)?.[1] ?? 0);
  if (size) {
    let left = 8;
    const next = () => (left-- ? (res.write(Buffer.alloc(Math.ceil(size / 8), 1)), setTimeout(next, 150)) : res.end());
    return next();
  }
  const send = () => { res.statusCode = probeFailure ? 503 : 200; res.end('managed-proxy-ok'); };
  if (probeDelay) setTimeout(send, probeDelay); else send();
});
await new Promise((r) => target.listen(0, '127.0.0.1', r));
const upstream = http.createServer((_, res) => {
  res.setHeader('Content-Type', 'text/yaml');
  res.end(`proxies:\n  - {name: '香港 01', type: socks5, server: 127.0.0.1, port: ${node.port}}\nproxy-groups:\n  - {name: '节点选择', type: select, proxies: ['香港 01']}\nrules:\n  - MATCH,节点选择\n`);
});
await new Promise((r) => upstream.listen(0, '127.0.0.1', r));
const NB_PORT = 27990;
const BASE = `http://127.0.0.1:${NB_PORT}`;
const nbEnv = {
  ...process.env,
  NETBOARD_DATABASE_PATH: path.join(FT, 'netboard.sqlite'),
  PUBLIC_BASE_URL: BASE,
  ADMIN_PASSWORD: 'e2e-only',
  UPSTREAM_SUB_URL: `http://127.0.0.1:${upstream.address().port}/upstream.yaml`,
  ALLOW_PRIVATE_UPSTREAMS: '1',
  GEOIP_ENABLED: '0',
  CLIENT_API_ENABLED: '1',
  CLIENT_DEVICE_ACTIVATION_ENABLED: '1',
  CLIENT_USAGE_REPORT_ENABLED: '1',
  // 兑换卡密要用
  CARD_CODE_PEPPER: 'e2e-pepper-0123456789',
  // 有主密钥后台才签发有效期凭证。固定下来，不受 netboard 目录里 .env 的影响
  NETBOARD_SECRET_KEY: '6'.repeat(64),
  NETBOARD_LOG_DIR: path.join(FT, 'nb-logs'),
};
fs.rmSync(nbEnv.NETBOARD_DATABASE_PATH, { force: true });
const php = (...args) => execFileSync('php', args, { cwd: NETBOARD, env: nbEnv }).toString();
php('bin/migrate.php');
// 上游服务器在本进程里，同步等待 php 会让它没法响应
await new Promise((resolve, reject) => {
  spawn('php', ['bin/update.php', '--no-alerts'], { cwd: NETBOARD, env: nbEnv, stdio: 'ignore' }).on('exit', (code) => (code === 0 ? resolve() : reject(new Error(`同步上游失败：${code}`))));
});
let nbServer = null;
process.once('exit', () => nbServer?.kill('SIGKILL'));
const startNetboard = async () => {
  nbServer = spawn('php', ['-S', `127.0.0.1:${NB_PORT}`, '-t', 'public', 'bin/router.php'], { cwd: NETBOARD, env: nbEnv, stdio: 'ignore' });
  await until(() => fetch(`${BASE}/api/v1/config.php`).then((r) => r.ok), 8000, 'netboard 未启动');
};
const stopNetboard = async () => {
  nbServer?.kill('SIGKILL');
  nbServer = null;
  await sleep(300);
};
await startNetboard();

// 只影响这个脚本启动的应用
process.env.AURA_API_BASE = BASE;
process.env.AURA_TOKEN_STORE = 'file';
// Only the isolated debug identifier can simulate OS takeover. The core/node probe remains real.
process.env.AURA_CONNECTION_TEST_MODE = '1';
process.env.AURA_CONNECTION_TEST_URL = `http://127.0.0.1:${target.address().port}/probe`;
await startVite();

const TOKEN = path.join(DATA, 'account.token');
const status = () => inv('account_status');
const profiles = () => inv('list_profiles');
const coreRunning = async () => (await inv('get_core_status')).running;

/** 在真实页面的登录表单里填写并提交 */
const fill = (testValues) =>
  js(`
    const form = document.querySelector('[data-testid="login-form"]');
    if (!form) throw new Error('没有登录表单');
    const set = (el, v) => { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, v); el.dispatchEvent(new Event('input', { bubbles: true })); };
    const inputs = [...form.querySelectorAll('input')];
    const values = ${JSON.stringify(testValues)};
    for (const [auto, v] of Object.entries(values)) {
      // 注册时“密码”和“确认密码”都是 new-password，一起填
      const els = inputs.filter((i) => i.autocomplete === auto);
      if (!els.length) throw new Error('找不到输入框 ' + auto);
      els.forEach((el) => set(el, v));
    }
    await new Promise((r) => setTimeout(r, 50));
    form.querySelector('button[type=submit]').click();
  `);
/** 在打开的对话框里按顺序填输入框并提交 */
const fillDialog = (...values) =>
  js(`
    const dialog = document.querySelector('[role="dialog"]');
    if (!dialog) throw new Error('没有对话框');
    const set = (el, v) => { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, v); el.dispatchEvent(new Event('input', { bubbles: true })); };
    const inputs = [...dialog.querySelectorAll('input')];
    ${JSON.stringify(values)}.forEach((v, i) => set(inputs[i], v));
    await new Promise((r) => setTimeout(r, 50));
    dialog.querySelector('button[type=submit]').click();
  `);
const clickText = (text, scope = 'document') => js(`const b = [...${scope}.querySelectorAll('button')].find((x) => x.textContent.trim() === ${JSON.stringify(text)}); if (!b) throw new Error('没有按钮 ' + ${JSON.stringify(text)}); b.click();`);
/** 关掉公告弹窗，免得挡住要操作的对话框 */
const ackPopups = async () => {
  for (let i = 0; i < 5; i++) {
    const had = await js(`const b = document.querySelector('[data-testid="notice-popup-ack"]'); if (b) b.click(); await new Promise((r) => setTimeout(r, 400)); return !!b;`);
    if (!had) return;
  }
};
const pageText = () => js(`return document.body.innerText`);
const switchTo = (label) => js(`[...document.querySelectorAll('[role=radio]')].find((b) => b.textContent === ${JSON.stringify(label)}).click(); await new Promise((r) => setTimeout(r, 50));`);

sec('未登录');
await launch();
await t('启用账号的版本先显示登录页，主界面不出现', async () => {
  await until(async () => (await js(`return !!document.querySelector('[data-testid="login-form"]')`)), 15000, '没有登录页');
  const s = await status();
  eq([s.enabled, s.loggedIn], [true, false]);
  ok(!(await js(`return !!document.querySelector('nav')`)), '不该显示导航');
});
await t('登录页能读到后台配置', () => until(async () => (await pageText()).includes('注册'), 8000, '没有注册入口'));
await t('错误密码显示统一提示，表单留在原地', async () => {
  await fill({ username: 'nobody_here', 'current-password': 'wrong-password' });
  await until(async () => (await pageText()).includes('账号或密码错误'), 90000, '没有错误提示');
  eq((await status()).loggedIn, false);
});

sec('注册与订阅');
let tokenValue = '';
await t('在表单里注册后直接进入主界面', async () => {
  await switchTo('注册');
  await fill({ username: 'alice_app', email: 'alice_app@example.com', 'new-password': 'password1' });
  await until(async () => (await status()).loggedIn, 90000, '注册未完成');
  await until(() => js(`return !!document.querySelector('nav')`), 8000, '没有进入主界面');
  ok((await status()).me.member.username === 'alice_app');
});
await t('密码和令牌都不进可备份的文件，令牌文件权限为 600', async () => {
  tokenValue = fs.readFileSync(TOKEN, 'utf8').trim();
  ok(tokenValue.startsWith('nbc_'), tokenValue.slice(0, 4));
  eq(fs.statSync(TOKEN).mode & 0o777, 0o600);
  for (const f of ['settings.json', 'profiles.json', 'account.json']) {
    const p = path.join(DATA, f);
    if (!fs.existsSync(p)) continue;
    const text = fs.readFileSync(p, 'utf8');
    ok(!text.includes(tokenValue), `${f} 含令牌`);
    ok(!text.includes('password1'), `${f} 含密码`);
  }
  ok(!JSON.stringify(await status()).includes(tokenValue), '状态里含令牌');
  ok(!(await js(`return JSON.stringify(window.localStorage)`)).includes('password1'), '本地存储里有密码');
  const zip = path.join(FT, 'backup-account.zip');
  await inv('backup_local', { path: zip });
  const listing = execFileSync('unzip', ['-l', zip]).toString();
  ok(!/account\.(token|json)/.test(listing), listing);
  fs.rmSync(zip, { force: true });
});
await t('没有套餐时概览给出兑换和购买入口', async () => {
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('[data-testid="account-onboarding"] input[aria-label="卡密"]')`), 8000, '没有兑换入口');
  ok((await pageText()).includes('购买套餐'));
});
await t('网页按钮拿到一次性登录地址，地址里没有账号令牌', async () => {
  const url = await inv('account_web_url', { target: 'shop' });
  ok(url.startsWith(`${BASE}/client_login.php?to=shop&k=`), url);
  ok(!url.includes(tokenValue), '网页地址里有账号令牌');
  eq((await fetch(url)).status, 200);
  await rejects(inv('account_web_url', { target: 'https://evil.example' }), /不支持/);
  // 按钮确实走这条路。返回空地址，免得测试时真的打开系统浏览器
  const asked = await js(`
    const backend = window.__auraStore.getState().backend;
    const original = backend.accountWebUrl;
    const seen = [];
    backend.accountWebUrl = async (target) => { seen.push(target); return ''; };
    try {
      [...document.querySelectorAll('[data-testid="account-onboarding"] button')].find((b) => b.textContent.trim() === '购买套餐').click();
      await new Promise((r) => setTimeout(r, 300));
    } finally { backend.accountWebUrl = original; }
    return seen;
  `);
  eq(asked, ['shop']);
});
await t('在客户端里兑换卡密：名额被自动生成的链接占满也能激活，自动导入并启用', async () => {
  const card = php('-r', `require 'src/bootstrap.php'; $p = (new Netboard\\Commerce\\PlanManager($store))->create(['name' => '季卡', 'upstream_id' => 'default', 'duration_days' => 90]); echo (new Netboard\\Commerce\\CardManager($store, $config))->generate($p['id'], 1)['codes'][0];`).trim();
  const redeem = (value) => js(`
    const input = document.querySelector('[data-testid="account-onboarding"] input[aria-label="卡密"]');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)});
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 50));
    input.form.querySelector('button[type=submit]').click();
  `);
  await redeem('NB-0000-0000-0000-0000');
  await until(async () => (await pageText()).includes('卡密无效'), 8000, '无效卡密没有提示');
  await redeem(card);
  await until(async () => (await status()).me.subscription.status === 'active', 15000, '兑换没有生效');
  await until(async () => (await profiles()).some((p) => p.managed), 15000, '订阅没有导入');
  const s = await inv('account_refresh');
  eq(s.me.subscription.status, 'active');
  eq(s.me.device.status, 'active');
  eq([s.me.device.used, s.me.device.limit], [2, 2]);
  eq(s.syncError, null);
  const list = await profiles();
  const managed = list.filter((p) => p.managed);
  eq(managed.length, 1);
  ok(managed[0].nodeCount >= 1, JSON.stringify(managed[0]).slice(0, 200));
  eq((await inv('get_settings')).activeProfile, managed[0].id);
  await until(coreRunning, 20000, '内核未启动');
});
await t('账号的订阅不能手动删除', () => profiles().then((l) => rejects(inv('delete_profile', { id: l.find((p) => p.managed).id }), /账号的订阅/)));
await t('基础统计默认启用，不弹出确认框且不默认发送域名', async () => {
  const p = (await profiles()).find((p) => p.managed);
  eq(p.panel.consent, 'basic');
  ok(p.panel.consentedAt > 0, '默认统计没有生效时间');
  eq(p.panel.meteredFrom % 3600, 0);
  ok(p.panel.meteredFrom <= p.panel.consentedAt && p.panel.meteredFrom > p.panel.consentedAt - 3600, '流量合计没有从当前小时开始');
  await js(`await window.__auraStore.getState().refreshProfiles(); window.__aura.go('profiles')`);
  await until(() => js(`return !!document.querySelector('[data-testid="profile-card"]')`), 8000, '没有订阅卡片');
  eq(await js(`return !!document.querySelector('[role="dialog"]')`), false);
});
await t('主界面只显示代理启动按钮，内核开关在设置页且不自动连接', async () => {
  eq((await inv('get_settings')).systemProxy, false);
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('button[aria-label="连接代理"]')`));
  eq(await js(`return !!document.querySelector('header [aria-label="内核运行"]')`), false);
  eq((await inv('connection_status')).phase, 'disconnected');
  await js(`window.__aura.go('settings')`);
  await until(() => js(`return !!document.querySelector('[role="switch"][aria-label="内核运行"]')`));
  await js(`document.querySelector('[role="switch"][aria-label="内核运行"]').click()`);
  await until(async () => !(await coreRunning()), 10000, '内核没有停止');
  await until(() => js(`return !document.querySelector('[role="switch"][aria-label="内核运行"]').disabled`));
  await js(`document.querySelector('[role="switch"][aria-label="内核运行"]').click()`);
  await until(coreRunning, 20000, '内核没有启动');
  eq((await inv('get_settings')).systemProxy, false);
  eq((await inv('connection_status')).phase, 'disconnected');
});
await t('概览与设置双选系统代理或虚拟网卡，仅保存偏好不接管网络', async () => {
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('[data-testid="connection-mode-selector"] input[value="tun"]')`));
  const pid = corePid();
  await js(`document.querySelector('[data-testid="connection-mode-selector"] input[value="tun"]').click()`);
  await until(async () => (await inv('get_settings')).connectionMode === 'tun');
  await until(() => js(`return !window.__auraStore.getState().connectionModeBusy`));
  eq((await inv('get_settings')).tunEnabled, false);
  eq((await inv('get_settings')).systemProxy, false);
  eq((await inv('connection_status')).phase, 'disconnected');
  eq(corePid(), pid);
  ok(await js(`return document.querySelector('[data-testid="connection-mode-state"]').textContent.includes('虚拟网卡未连接')`));
  const modeLoads = driver.loads;
  await js(`setTimeout(() => location.reload(), 50)`);
  await until(() => driver.loads > modeLoads, 15000, '模式选择后刷新未加载');
  await until(() => js(`return !!document.querySelector('[data-testid="connection-mode-selector"] input[value="tun"]:checked')`), 15000);
  eq((await inv('get_settings')).connectionMode, 'tun');
  eq((await inv('get_settings')).tunEnabled, false);
  eq((await inv('connection_status')).phase, 'disconnected');
  await js(`(document.querySelector('button[aria-label="TUN 授权设置"]') || document.querySelector('button[aria-label="网络设置"]')).click()`);
  await until(() => js(`return window.__auraStore.getState().page === 'settings' && window.__auraStore.getState().settingsFocus === null && !!document.getElementById('settings-net')`));
  await until(() => js(`return !!document.querySelector('[data-testid="connection-mode-selector"] input[value="tun"]:checked')`));
  await js(`document.querySelector('[data-testid="connection-mode-selector"] input[value="system"]').click()`);
  await until(async () => (await inv('get_settings')).connectionMode === 'system');
  await until(() => js(`return !window.__auraStore.getState().connectionModeBusy`));
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('[data-testid="connection-mode-selector"] input[value="system"]:checked')`));
});
await t('大启动按钮通过真实节点验证后计时，刷新页面不重置，断开保留内核', async () => {
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('button[aria-label="连接代理"]')`));
  const before = node.conns;
  const pid = corePid();
  await js(`document.querySelector('button[aria-label="连接代理"]').click()`);
  const connected = await until(async () => { const v = await inv('connection_status'); return v.phase === 'connected' && v; }, 15000, '连接未确认');
  eq(connected.node, '香港 01');
  ok(await js(`return document.querySelector('[data-testid="connection-mode-selector"] fieldset').disabled`));
  await rejects(inv('patch_settings', { patch: { connectionMode: 'tun' } }), /先断开/);
  ok(node.conns > before, '没有通过真实订阅节点探测');
  await sleep(2200);
  ok((await inv('connection_status')).elapsedSeconds >= 2, '计时未开始');
  const loads = driver.loads;
  await js(`setTimeout(() => location.reload(), 50)`);
  await until(() => driver.loads > loads, 15000, '刷新后的新文档未加载');
  await until(() => js(`return !!document.querySelector('button[aria-label="断开代理"]')`), 15000);
  ok((await inv('connection_status')).elapsedSeconds >= 2, '页面刷新重置了连接时长');
  const zip = path.join(FT, 'connection-backup.zip');
  await inv('backup_local', { path: zip });
  ok(!execFileSync('unzip', ['-l', zip]).toString().includes('.proxy-session'), '网络快照进入了备份');
  fs.rmSync(zip, { force: true });
  await js(`document.querySelector('button[aria-label="断开代理"]').click()`);
  await until(async () => (await inv('connection_status')).phase === 'disconnected');
  eq((await inv('connection_status')).elapsedSeconds, 0);
  eq(corePid(), pid);
  ok(alive(pid), '正常断开不应停止内核');
  eq(fs.existsSync(path.join(DATA, '.proxy-session.json')), false);
});
await t('真实节点检测失败时不连接、不计时，直连不算代理连接', async () => {
  probeFailure = true;
  try {
    const failed = await inv('connect_proxy');
    eq(failed.phase, 'error');
    eq(failed.elapsedSeconds, 0);
    eq((await inv('get_settings')).systemProxy, false);
  } finally { probeFailure = false; }
  await inv('patch_settings', { patch: { mode: 'direct' } });
  eq((await inv('connect_proxy')).phase, 'error');
  await inv('patch_settings', { patch: { mode: 'rule' } });
  await inv('disconnect_proxy');
});
await t('慢请求中取消不会迟到变为已连接，失败节点切换保留原连接和时长', async () => {
  probeDelay = 1800;
  await js(`void window.__TAURI_INTERNALS__.invoke('connect_proxy')`);
  await until(async () => (await inv('connection_status')).phase === 'connecting');
  await inv('disconnect_proxy');
  await sleep(2000);
  eq((await inv('connection_status')).phase, 'disconnected');
  eq((await inv('get_settings')).systemProxy, false);
  probeDelay = 0;
  eq((await inv('connect_proxy')).phase, 'connected');
  await sleep(1100);
  await rejects(inv('select_proxy', { group: '节点选择', node: 'DIRECT' }), /保留原连接|直连|出口/);
  const kept = await inv('connection_status');
  eq(kept.phase, 'connected');
  eq(kept.node, '香港 01');
  ok(kept.elapsedSeconds >= 1, '切换失败重置了计时');
  await inv('stop_core');
  const stopped = await inv('connection_status');
  eq(stopped.phase, 'error');
  const frozen = stopped.elapsedSeconds;
  await sleep(1100);
  eq((await inv('connection_status')).elapsedSeconds, frozen);
  await inv('disconnect_proxy');
  await inv('restart_core');
});
await t('导入后的节点经真实内核转发本地 HTTP 请求', async () => {
  const before = node.conns;
  const r = await curl(`http://managed-fixture.invalid:${target.address().port}/probe`, { proxy: 27890 });
  eq(r.code, 200);
  ok(node.conns > before, '请求没有经过受管订阅节点');
});
await t('异常退出后恢复隔离快照，不自动接管网络或沿用旧计时', async () => {
  eq((await inv('connect_proxy')).phase, 'connected');
  const snapshot = path.join(DATA, '.proxy-session.json');
  ok(fs.existsSync(snapshot), '没有写入恢复快照');
  eq(fs.statSync(snapshot).mode & 0o777, 0o600);
  eq(JSON.parse(fs.readFileSync(snapshot, 'utf8')).fake, true);
  const pid = corePid();
  killApp('SIGKILL');
  await until(() => !appPids().length, 10000, '旧应用未退出');
  await until(() => !alive(pid), 10000, '隔离内核未随旧应用退出');
  await launch();
  await until(async () => (await status()).loggedIn, 15000, '重新启动没有恢复账号');
  await until(() => js(`return !!document.querySelector('nav')`));
  eq((await inv('connection_status')).phase, 'disconnected');
  eq((await inv('connection_status')).elapsedSeconds, 0);
  eq((await inv('get_settings')).systemProxy, false);
  eq(fs.existsSync(snapshot), false);
  await until(coreRunning, 20000, '内核没有恢复后台运行');
});
await t('损坏恢复快照时显示异常并保留文件，不静默接管网络', async () => {
  killApp('SIGTERM');
  await until(() => !appPids().length, 10000, '旧应用未退出');
  const snapshot = path.join(DATA, '.proxy-session.json');
  fs.writeFileSync(snapshot, 'damaged-isolated-test-snapshot', { mode: 0o600 });
  await launch();
  await until(() => js(`return !!document.querySelector('nav')`), 15000);
  const failed = await inv('connection_status');
  eq(failed.phase, 'error');
  ok(failed.error.includes('快照'), failed.error);
  eq((await inv('get_settings')).systemProxy, false);
  eq(fs.readFileSync(snapshot, 'utf8'), 'damaged-isolated-test-snapshot');
  eq((await inv('connect_proxy')).phase, 'error');
  fs.rmSync(snapshot);
  eq((await inv('disconnect_proxy')).phase, 'disconnected');
  await inv('restart_core');
});
await t('设置页展示本设备和设备管理操作', async () => {
  await js(`window.__aura.go('settings')`);
  await until(async () => (await pageText()).includes('本设备'), 8000, '没有设备列表');
  const text = await pageText();
  for (const word of ['修改密码', '兑换卡密', '用户中心', '今日流量']) ok(text.includes(word), `没有 ${word}`);
  ok(!text.includes('申请换网'), '账号订阅不限制网络，不该再有换网入口');
  await js(`window.__aura.go('dashboard')`);
});
await t('托管订阅经独立凭据上报，凭据和序号不进入备份', async () => {
  const p = (await profiles()).find((p) => p.managed);
  const consented = await inv('set_panel_consent', { id: p.id, level: 'basic' });
  eq(consented.panel.lastError, null);
  const sequence = php('-r', `require 'src/bootstrap.php'; echo $store->pdo()->query('SELECT MAX(report_sequence) FROM client_installations')->fetchColumn();`);
  ok(Number(sequence) > 0, '服务端没有接收受限上报');
  // 另一个 managed- 目录里是凭证验签公钥
  const dirs = fs.readdirSync(DATA).filter((name) => name.startsWith('managed-') && fs.readFileSync(path.join(DATA, name, 'account.token'), 'utf8').startsWith('{'));
  eq(dirs.length, 1);
  const credentialFile = path.join(DATA, dirs[0], 'account.token');
  eq(fs.statSync(credentialFile).mode & 0o777, 0o600);
  const credentials = JSON.parse(fs.readFileSync(credentialFile, 'utf8'));
  ok(credentials.sequence > 0, '客户端没有持久化上报序号');
  const publicState = JSON.stringify([await status(), await profiles()]);
  ok(!publicState.includes(credentials.pull) && !publicState.includes(credentials.report), '设备秘密进入前端状态');
  const zip = path.join(FT, 'backup-managed.zip');
  await inv('backup_local', { path: zip });
  const content = execFileSync('unzip', ['-p', zip]).toString();
  ok(!content.includes(credentials.pull) && !content.includes(credentials.report), '设备秘密进入备份');
  fs.rmSync(zip, { force: true });
});
await t('设备令牌重置后重新激活并复用原名额', async () => {
  const before = (await profiles()).find((p) => p.managed);
  const installation = (await status()).me.device.installationId;
  php('-r', `require 'src/bootstrap.php'; $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); $u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId($m['id']); $l = array_values(array_filter($store->deviceLinks()->forUser($u['id']), fn ($x) => $x['allocation_type'] === 'aura_managed'))[0]; (new Netboard\\Subscription\\DeviceLinks($store))->reset($u['id'], $l['id']);`);
  eq((await inv('account_refresh')).me.device.status, 'revoked');
  eq(await coreRunning(), false);
  eq((await profiles()).filter((p) => p.managed).length, 0, '凭证不再允许，账号订阅要删掉');
  await inv('account_activate');
  eq((await status()).me.device.installationId, installation);
  eq((await inv('account_devices')).devices.length, 1);
  const list = await profiles();
  eq(list.filter((p) => p.managed).length, 1);
  const after = list.find((p) => p.managed);
  eq(after.url, before.url);
  eq((await status()).accessBlock, null);
  eq(after.lastError ?? null, null);
  await inv('restart_core');
});
await t('到期停代理并删掉账号订阅，续期后自动重新导入、不重复占位', async () => {
  const before = (await profiles()).find((p) => p.managed);
  const changeExpiry = (days) => php('-r', `require 'src/bootstrap.php'; $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); $u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId($m['id']); $l = $u['limits']; $l['expires_at'] = date(DATE_ATOM, time() + ${days} * 86400); $store->users()->updateUserProfile($u['id'], $u['name'], $l);`);
  changeExpiry(-1);
  eq((await inv('account_refresh')).me.subscription.status, 'expired');
  eq(await coreRunning(), false);
  eq((await profiles()).filter((p) => p.managed).length, 0);
  ok((await status()).accessBlock?.includes('到期'), '没有说明原因');
  await js(`window.__aura.go('dashboard')`);
  await until(async () => (await pageText()).includes('套餐已到期'), 8000, '概览没有续费引导');
  changeExpiry(100);
  const renewed = await inv('account_refresh');
  eq(renewed.me.subscription.status, 'active');
  eq(renewed.syncError, null);
  eq((await inv('account_devices')).devices.length, 1);
  const again = (await profiles()).find((p) => p.managed);
  eq(again.url, before.url);
  eq((await inv('get_settings')).activeProfile, again.id);
  await inv('restart_core');
});

sec('流量保护');
const guard = (daily, action = 'pause') => php('-r', `require 'src/bootstrap.php'; Netboard\\Aura\\TrafficGuard::save($store, ['enabled' => true, 'daily_bytes' => ${daily}, 'monthly_bytes' => 0, 'action' => '${action}', 'warn_percent' => 80, 'alert_admin' => false]);`);
const serverBytes = () => Number(php('-r', `require 'src/bootstrap.php'; echo $store->pdo()->query("SELECT COALESCE(SUM(up + down), 0) FROM aura_usage WHERE dim = 'total'")->fetchColumn();`));
const report = async () => {
  // 上报间隔有限制，测试里把上次上报时间拨回去
  php('-r', `require 'src/bootstrap.php'; $store->pdo()->exec('UPDATE aura_devices SET last_report_at = 0');`);
  return inv('report_panel', { id: (await profiles()).find((p) => p.managed).id });
};
const download = (bytes) => curl(`http://managed-fixture.invalid:${target.address().port}/bytes/${bytes}`, { proxy: 27890 });
await t('账号订阅不能全关统计，可以只报合计；改级别不会漏报', async () => {
  const p = (await profiles()).find((p) => p.managed);
  await rejects(inv('set_panel_consent', { id: p.id, level: 'denied' }), /流量合计/);
  const total = await inv('set_panel_consent', { id: p.id, level: 'total' });
  eq(total.panel.consent, 'total');
  eq(total.panel.meteredFrom, p.panel.meteredFrom);
});
await t('真实流量上报到后台，只有合计没有明细', async () => {
  guard(1024 ** 3);
  await inv('account_refresh');
  eq((await download(3_000_000)).code, 200);
  await sleep(1500);
  await report();
  ok(serverBytes() > 3_000_000, `后台只收到 ${serverBytes()}`);
  eq(php('-r', `require 'src/bootstrap.php'; echo $store->pdo()->query("SELECT COUNT(*) FROM aura_usage WHERE dim != 'total'")->fetchColumn();`).trim(), '0');
});
await t('清空本机统计后，上报的合计不变小', async () => {
  const before = serverBytes();
  const id = (await profiles()).find((p) => p.managed).id;
  await js(`window.__aura.go('usage'); await new Promise((r) => setTimeout(r, 600)); const c = window.confirm; window.confirm = () => true; try { [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === '清空').click(); await new Promise((r) => setTimeout(r, 1200)); } finally { window.confirm = c; }`);
  const q = await js(`return await window.__auraStore.getState().backend.usageQuery({ from: ${Math.floor(Date.now() / 1000) - 7200}, to: ${Math.floor(Date.now() / 1000) + 3600}, tag: ${JSON.stringify(id)}, kind: 'proxy' })`);
  ok(q.total.down < 1_000_000, `界面上还有 ${q.total.down}`);
  await download(1_000_000);
  await sleep(1500);
  await report();
  ok(serverBytes() > before + 900_000, `清空前 ${before}，之后 ${serverBytes()}`);
});
await t('接近限额时提醒，不断开', async () => {
  guard(Math.round(serverBytes() / 0.9));
  const s = await inv('account_refresh');
  eq([s.traffic.state, s.traffic.paused], ['near', false]);
  ok(await coreRunning());
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('[data-testid="traffic-banner"]')`), 8000, '没有提醒横幅');
});
await t('用完后不等上报，几十秒内自动暂停代理，订阅保留', async () => {
  guard(serverBytes() + 4_000_000);
  await inv('account_refresh');
  ok(await coreRunning());
  php('-r', `require 'src/bootstrap.php'; $store->pdo()->exec('UPDATE aura_devices SET last_report_at = 0');`);
  await download(6_000_000);
  await until(async () => !(await coreRunning()), 45000, '流量用完没有暂停');
  const s = await status();
  ok(s.accessBlock?.includes('流量已用完'), s.accessBlock);
  eq(s.traffic.paused, true);
  eq((await profiles()).filter((p) => p.managed).length, 1);
  await rejects(inv('restart_core'), /流量已用完/);
  await until(async () => (await pageText()).includes('代理已暂停'), 8000, '界面没有说明');
  const state = php('-r', `require 'src/bootstrap.php'; $u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId((new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app')['id']); echo (new Netboard\\Aura\\TrafficGuard($store))->status($u, time())['paused'] ? 'paused' : 'running';`).trim();
  eq(state, 'paused', '停之前没有把最后的用量报给后台');
});
await t('管理员放行后恢复；取消限额后正常', async () => {
  php('-r', `require 'src/bootstrap.php'; $users = new Netboard\\Subscription\\UserManager($store); $u = $users->findByMemberId((new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app')['id']); (new Netboard\\Aura\\TrafficGuard($store))->pass($u, time());`);
  const s = await inv('account_refresh');
  eq(s.accessBlock, null);
  await inv('restart_core');
  ok(await coreRunning());
  guard(0, 'notice');
  eq((await inv('account_refresh')).traffic.state, 'off');
});

sec('账号操作');
await t('在客户端里改密码：本机保持登录，旧令牌失效，代理不断', async () => {
  const before = fs.readFileSync(TOKEN, 'utf8').trim();
  const pid = corePid();
  await ackPopups();
  await js(`window.__aura.go('settings')`);
  await until(() => js(`return [...document.querySelectorAll('button')].some((b) => b.textContent.trim() === '修改密码')`));
  await clickText('修改密码');
  await until(() => js(`return !!document.querySelector('[role="dialog"]')`));
  await fillDialog('wrong-one', 'password1x', 'password1x');
  await until(async () => (await pageText()).includes('当前密码不正确'), 8000, '没有提示密码不对');
  await fillDialog('password1', 'password1x', 'password1x');
  await until(() => js(`return !document.querySelector('[role="dialog"]')`), 15000, '没有改成功');
  const after = fs.readFileSync(TOKEN, 'utf8').trim();
  ok(after.startsWith('nbc_') && after !== before, '令牌没有更换');
  eq((await fetch(`${BASE}/api/v1/me.php`, { headers: { Authorization: `Bearer ${before}` } })).status, 401);
  const s = await inv('account_refresh');
  eq([s.loggedIn, s.me.device.status, s.syncError], [true, 'active', null]);
  ok(alive(pid) && corePid() === pid, '改密码不该断开代理');
  eq((await profiles()).filter((p) => p.managed).length, 1);
  const p = (await profiles()).find((x) => x.managed);
  await inv('update_profile', { id: p.id });
});
await t('更换邮箱', async () => {
  await clickText('更换');
  await until(() => js(`return !!document.querySelector('[role="dialog"]')`));
  await fillDialog('alice_new@example.com', 'password1x');
  await until(async () => (await status()).me.member.email === 'alice_new@example.com', 10000, '邮箱没有更换');
  await until(() => js(`return !document.querySelector('[role="dialog"]')`));
});
await t('移除其他设备', async () => {
  php('-r', `require 'src/bootstrap.php'; $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); $d = str_repeat('ab', 16); $t = (new Netboard\\Client\\ClientSessionManager($store))->issue($m, ['id' => $d, 'name' => '旧笔记本', 'os' => 'windows', 'arch' => 'x86_64', 'app' => '0.2.0'])['token']; $c = $config; $c['client_api'] = ['activation_enabled' => true] + $c['client_api']; (new Netboard\\Client\\ClientApi($store, $c, null, $d))->activate($t, ['pullCredential' => 'nbp_' . str_repeat('e', 64), 'reportCredential' => 'nbr_' . str_repeat('f', 64)], '127.0.0.1');`);
  await inv('account_refresh');
  const other = (await inv('account_devices')).devices.find((d) => d.name === '旧笔记本');
  ok(other?.status === 'active', '第二台设备没有激活');
  await inv('account_revoke_device', { id: other.id });
  eq((await inv('account_devices')).devices.find((d) => d.id === other.id).status, 'revoked');
  eq((await status()).loggedIn, true);
});

sec('失效与断网');
await t('重启应用后保持登录', async () => {
  killApp('SIGTERM');
  await until(() => appPids().length === 0, 8000, '应用未退出');
  await launch();
  await until(async () => (await status()).loggedIn, 8000, '登录丢失');
  await until(() => js(`return !!document.querySelector('nav')`), 8000, '没有主界面');
  await until(coreRunning, 20000, '内核未启动');
});
await t('后台连不上：保持登录，代理不受影响', async () => {
  await stopNetboard();
  const pid = corePid();
  const s = await inv('account_refresh');
  eq([s.loggedIn, s.offline], [true, true]);
  ok(s.me?.member.username === 'alice_app', '上次的数据没了');
  ok(await coreRunning());
  ok(alive(pid), '内核被停了');
  await startNetboard();
  const back = await inv('account_refresh');
  eq([back.offline, back.lastError], [false, null]);
});
await t('改密码后令牌失效：回到登录页，但已在运行的代理不断开', async () => {
  const pid = corePid();
  php('-r', `require 'src/bootstrap.php'; $m = new Netboard\\Commerce\\MemberManager($store); $m->changePassword($m->findByUsername('alice_app')['id'], 'password2');`);
  const s = await inv('account_refresh');
  eq(s.loggedIn, false);
  ok(s.lastError?.includes('重新登录'), s.lastError);
  ok(!fs.existsSync(TOKEN), '失效的令牌还留着');
  await until(() => js(`return !!document.querySelector('[data-testid="login-form"]')`), 8000, '没有回到登录页');
  ok(await coreRunning());
  ok(alive(pid), '内核被停了');
  eq((await profiles()).filter((p) => p.managed).length, 1);
});
await t('用新密码和邮箱重新登录，复用原来的订阅', async () => {
  eq(await js(`return document.querySelector('[data-testid="login-form"] input[autocomplete=username]').value`), 'alice_app');
  await fill({ username: 'ALICE_NEW@example.com', 'current-password': 'password2' });
  await until(async () => (await status()).loggedIn, 90000, '登录未完成');
  eq((await profiles()).filter((p) => p.managed).length, 1);
});

sec('退出');
await t('主动退出：吊销令牌、停内核、移除订阅', async () => {
  const token = fs.readFileSync(TOKEN, 'utf8').trim();
  const s = await inv('account_logout');
  eq(s.loggedIn, false);
  ok(!fs.existsSync(TOKEN), '令牌文件还在');
  eq((await profiles()).filter((p) => p.managed).length, 0);
  eq(await coreRunning(), false);
  const r = await fetch(`${BASE}/api/v1/me.php`, { headers: { Authorization: `Bearer ${token}` } });
  eq(r.status, 401);
  await until(() => js(`return !!document.querySelector('[data-testid="login-form"]')`), 8000, '没有回到登录页');
});
await t('页面没有报错', async () => {
  const errs = (await js(`return window.__ftErrors`)).filter((e) => !/401|ERR_CONNECTION/.test(e));
  ok(!errs.length, errs.join('|').slice(0, 300));
});
await t('系统代理全程未被改动', () => eq(execFileSync('scutil', ['--proxy']).toString(), proxyBefore));

const fail = results.filter((r) => !r.ok);
fs.writeFileSync(path.join(FT, 'account-results.json'), JSON.stringify({ systemProxy: 'isolated-simulation', tun: 'not-enabled', results }, null, 2));
for (const f of fail) console.log(`  ✗ [${f.section}] ${f.name}\n     ${f.detail.slice(0, 400)}`);
killApp('SIGTERM');
await sleep(1500);
killApp('SIGKILL');
await stopNetboard();
upstream.close();
node.close();
target.close();
fs.rmSync(HOME, { recursive: true, force: true });
fs.rmSync(TMP, { recursive: true, force: true });
fs.rmSync(nbEnv.NETBOARD_DATABASE_PATH, { force: true });
fs.rmSync('/tmp/io_github_auraclash_ft_si.sock', { force: true });
console.log(`\n总计 ${results.length}，通过 ${results.length - fail.length}，失败 ${fail.length}`);
process.exit(fail.length ? 1 : 0);
