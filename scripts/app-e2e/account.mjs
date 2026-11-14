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
const target = http.createServer((_, res) => {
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
      const el = inputs.find((i) => i.autocomplete === auto);
      if (!el) throw new Error('找不到输入框 ' + auto);
      set(el, v);
    }
    await new Promise((r) => setTimeout(r, 50));
    form.querySelector('button[type=submit]').click();
  `);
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
await t('后台开通订阅后自动导入并启用', async () => {
  php('-r', `require 'src/bootstrap.php'; $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); (new Netboard\\Subscription\\UserManager($store))->create('alice_app', ['expires_at' => date(DATE_ATOM, time() + 90 * 86400)], 'default', ['member_id' => $m['id']]);`);
  const s = await inv('account_refresh');
  eq(s.me.subscription.status, 'active');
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
  ok((await pageText()).includes('申请换网'));
  await js(`window.__aura.go('dashboard')`);
});
await t('托管订阅经独立凭据上报，凭据和序号不进入备份', async () => {
  const p = (await profiles()).find((p) => p.managed);
  const consented = await inv('set_panel_consent', { id: p.id, level: 'basic' });
  eq(consented.panel.lastError, null);
  const sequence = php('-r', `require 'src/bootstrap.php'; echo $store->pdo()->query('SELECT MAX(report_sequence) FROM client_installations')->fetchColumn();`);
  ok(Number(sequence) > 0, '服务端没有接收受限上报');
  const dirs = fs.readdirSync(DATA).filter((name) => name.startsWith('managed-'));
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
  php('-r', `require 'src/bootstrap.php'; $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); $u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId($m['id']); $l = $store->deviceLinks()->forUser($u['id'])[0]; (new Netboard\\Subscription\\DeviceLinks($store))->reset($u['id'], $l['id']);`);
  eq((await inv('account_refresh')).me.device.status, 'revoked');
  eq(await coreRunning(), false);
  await inv('account_activate');
  eq((await status()).me.device.installationId, installation);
  eq((await inv('account_devices')).devices.length, 1);
  const list = await profiles();
  eq(list.filter((p) => p.managed).length, 1);
  const after = list.find((p) => p.managed);
  eq(after.id, before.id);
  eq(after.url, before.url);
  eq(after.lastError ?? null, null);
  await inv('restart_core');
});
await t('到期停止托管代理但保留配置，续期同步不重复占位', async () => {
  const before = (await profiles()).find((p) => p.managed);
  const changeExpiry = (days) => php('-r', `require 'src/bootstrap.php'; $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); $u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId($m['id']); $l = $u['limits']; $l['expires_at'] = date(DATE_ATOM, time() + ${days} * 86400); $store->users()->updateUserProfile($u['id'], $u['name'], $l);`);
  changeExpiry(-1);
  eq((await inv('account_refresh')).me.subscription.status, 'expired');
  eq(await coreRunning(), false);
  eq((await profiles()).find((p) => p.managed).id, before.id);
  await rejects(inv('restart_core'), /失效/);
  changeExpiry(100);
  const renewed = await inv('account_refresh');
  eq(renewed.me.subscription.status, 'active');
  eq(renewed.syncError, null);
  eq((await inv('account_devices')).devices.length, 1);
  eq((await profiles()).find((p) => p.managed).id, before.id);
  await inv('restart_core');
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
  await fill({ username: 'ALICE_APP@example.com', 'current-password': 'password2' });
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
