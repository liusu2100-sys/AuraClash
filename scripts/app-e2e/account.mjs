// 账号的真实应用实测：独立 identifier 编译的应用 + 真实内核 + 真实 netboard，在真实 WebView 里操作登录页。
// 用法：NETBOARD_DIR=<含 /api/v1 的 netboard 目录> npm run test:app:account（仅 macOS，先 npm run core:build）。
// 不改动系统代理，令牌存在隔离目录的文件里，不碰真实钥匙串。
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { PROJECT, FT, HOME, TMP, DATA, APP, sleep, results, sec, t, ok, eq, rejects, until, js, inv, startVite, launch, killApp, appPids, corePid, alive } from './lib.mjs';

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
  env: { ...process.env, TAURI_CONFIG: JSON.stringify({ identifier: 'io.github.auraclash.ft' }), CARGO_TARGET_DIR: path.join(FT, 'target') },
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
const upstream = http.createServer((_, res) => {
  res.setHeader('Content-Type', 'text/yaml');
  res.end("proxies:\n  - {name: '香港 01', type: socks5, server: 127.0.0.1, port: 1}\nproxy-groups:\n  - {name: '节点选择', type: select, proxies: ['香港 01', DIRECT]}\nrules:\n  - MATCH,节点选择\n");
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
await t('订阅令牌重置后，刷新账号换成新地址', async () => {
  const before = (await profiles()).find((p) => p.managed);
  php('-r', `require 'src/bootstrap.php'; $u = new Netboard\\Subscription\\UserManager($store); $m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('alice_app'); $u->resetToken($u->findByMemberId($m['id'])['id']);`);
  await inv('account_refresh');
  const list = await profiles();
  eq(list.filter((p) => p.managed).length, 1);
  const after = list.find((p) => p.managed);
  eq(after.id, before.id);
  ok(after.url !== before.url, '地址没变');
  eq(after.lastError ?? null, null);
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
for (const f of fail) console.log(`  ✗ [${f.section}] ${f.name}\n     ${f.detail.slice(0, 400)}`);
killApp('SIGTERM');
await sleep(1500);
killApp('SIGKILL');
await stopNetboard();
upstream.close();
fs.rmSync(HOME, { recursive: true, force: true });
fs.rmSync(TMP, { recursive: true, force: true });
fs.rmSync(nbEnv.NETBOARD_DATABASE_PATH, { force: true });
fs.rmSync('/tmp/io_github_auraclash_ft_si.sock', { force: true });
console.log(`\n总计 ${results.length}，通过 ${results.length - fail.length}，失败 ${fail.length}`);
process.exit(fail.length ? 1 : 0);
