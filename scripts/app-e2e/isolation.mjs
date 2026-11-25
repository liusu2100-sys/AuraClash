// 严格隔离的真实应用实测：隔离测试版应用 + 真实内核 + 真实 netboard + 假隔离服务（真实协议和引擎，系统部分在内存里）。
// 不装服务，不动 PF、TUN、路由、DNS 和系统代理。
// 用法：NETBOARD_DIR=<含 /api/v1 的 netboard 目录> npm run test:app:isolation（仅 macOS，先 npm run core:build）。
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import readline from 'node:readline';
import { execFileSync, spawn } from 'node:child_process';
import { PROJECT, FT, TARGET, HOME, TMP, DATA, sleep, results, sec, t, ok, eq, rejects, until, js, inv, startVite, launch, killApp, appPids, corePid, alive, socksNode, curl } from './lib.mjs';

const NETBOARD = process.env.NETBOARD_DIR;
if (!NETBOARD || !fs.existsSync(path.join(NETBOARD, 'public/api/v1/account/redeem.php'))) {
  console.error('需要用 NETBOARD_DIR 指定包含 /api/v1/account 的 netboard 目录');
  process.exit(2);
}
ok(HOME.startsWith(FT) && DATA.endsWith('io.github.auraclash.ft'), '隔离目录异常');
const proxyBefore = execFileSync('scutil', ['--proxy']).toString();
const routesBefore = execFileSync('netstat', ['-rn', '-f', 'inet']).toString().split('\n').filter((l) => /^(default|0\/1|128\.0\/1)/.test(l)).join('\n');
killApp('SIGKILL');

// —— 编译 ——
const GUARD_TARGET = path.join(FT, 'guard-target');
execFileSync('cargo', ['build', '--features', 'fake', '--bin', 'fake_service'], { cwd: path.join(PROJECT, 'guard'), env: { ...process.env, CARGO_TARGET_DIR: GUARD_TARGET }, stdio: ['ignore', 'ignore', 'inherit'] });
execFileSync('cargo', ['build', '--no-default-features', '--features', 'isolation-test'], {
  cwd: path.join(PROJECT, 'src-tauri'),
  env: { ...process.env, TAURI_CONFIG: JSON.stringify({ identifier: 'io.github.auraclash.ft', build: { devUrl: `http://localhost:${process.env.AURA_E2E_PORT || 1420}` } }), CARGO_TARGET_DIR: TARGET },
  stdio: ['ignore', 'ignore', 'inherit'],
});
const CORE = fs.readdirSync(path.join(PROJECT, 'src-tauri/binaries')).find((f) => f.startsWith('aura-core-') && f.includes('apple-darwin') && f.includes(process.arch === 'arm64' ? 'aarch64' : 'x86_64'));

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

// —— 节点：另起一个内核当 Shadowsocks 服务端 ——
const freePort = () => new Promise((r) => { const s = net.createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => r(port)); }); });
const [ssA, ssB, dead] = [await freePort(), await freePort(), await freePort()];
const SS_HOME = path.join(FT, 'ss-server');
fs.rmSync(SS_HOME, { recursive: true, force: true });
fs.mkdirSync(SS_HOME, { recursive: true });
fs.writeFileSync(path.join(SS_HOME, 'config.yaml'), `mode: rule\nlog-level: warning\nhosts: {fixture.invalid: 127.0.0.1}\nlisteners:\n${[ssA, ssB].map((p, i) => `  - {name: ss${i}, type: shadowsocks, listen: 127.0.0.1, port: ${p}, cipher: aes-256-gcm, password: e2e-ss-password, udp: false}`).join('\n')}\nrules:\n  - MATCH,DIRECT\n`);
const ssServer = spawn(path.join(PROJECT, 'src-tauri/binaries', CORE), ['-d', SS_HOME, '-f', path.join(SS_HOME, 'config.yaml'), '-ext-ctl', '127.0.0.1:27997', '-aura-ctl', '127.0.0.1:27998', '-secret', 'ss'], { stdio: 'ignore' });
process.once('exit', () => ssServer.kill('SIGKILL'));
const socks = await socksNode('socks');

const target = http.createServer((req, res) => {
  const size = Number(/^\/bytes\/(\d+)/.exec(req.url)?.[1] ?? 0);
  if (size) {
    let left = 8;
    const next = () => (left-- ? (res.write(Buffer.alloc(Math.ceil(size / 8), 1)), setTimeout(next, 150)) : res.end());
    return next();
  }
  res.end('ok');
});
await new Promise((r) => target.listen(0, '127.0.0.1', r));
const ssLine = (name, port) => `  - {name: '${name}', type: ss, server: 127.0.0.1, port: ${port}, cipher: aes-256-gcm, password: e2e-ss-password, udp: true}`;
const upstream = http.createServer((_, res) => {
  res.setHeader('Content-Type', 'text/yaml');
  res.end(`proxies:\n${ssLine('香港 01', ssA)}\n${ssLine('日本 01', ssB)}\n${ssLine('坏节点', dead)}\n  - {name: 'SOCKS', type: socks5, server: 127.0.0.1, port: ${socks.port}}\nproxy-groups:\n  - {name: '节点选择', type: select, proxies: ['香港 01', '日本 01', '坏节点', 'SOCKS']}\nrules:\n  - MATCH,节点选择\n`);
});
await new Promise((r) => upstream.listen(0, '127.0.0.1', r));

// —— netboard ——
const NB_PORT = 27990;
const BASE = `http://127.0.0.1:${NB_PORT}`;
const nbEnv = {
  ...process.env,
  NETBOARD_DATABASE_PATH: path.join(FT, 'netboard-isolation.sqlite'), PUBLIC_BASE_URL: BASE, ADMIN_PASSWORD: 'e2e-only',
  UPSTREAM_SUB_URL: `http://127.0.0.1:${upstream.address().port}/upstream.yaml`, ALLOW_PRIVATE_UPSTREAMS: '1', GEOIP_ENABLED: '0',
  CLIENT_API_ENABLED: '1', CLIENT_DEVICE_ACTIVATION_ENABLED: '1', CLIENT_USAGE_REPORT_ENABLED: '1',
  CARD_CODE_PEPPER: 'e2e-pepper-0123456789', NETBOARD_SECRET_KEY: '6'.repeat(64), NETBOARD_LOG_DIR: path.join(FT, 'nb-logs'),
};
fs.rmSync(nbEnv.NETBOARD_DATABASE_PATH, { force: true });
const php = (...args) => execFileSync('php', args, { cwd: NETBOARD, env: nbEnv }).toString();
const run = (code) => php('-r', `require 'src/bootstrap.php'; ${code}`);
php('bin/migrate.php');
await new Promise((resolve, reject) => {
  spawn('php', ['bin/update.php', '--no-alerts'], { cwd: NETBOARD, env: nbEnv, stdio: 'ignore' }).on('exit', (code) => (code === 0 ? resolve() : reject(new Error(`同步上游失败：${code}`))));
});
const nbServer = spawn('php', ['-S', `127.0.0.1:${NB_PORT}`, '-t', 'public', 'bin/router.php'], { cwd: NETBOARD, env: nbEnv, stdio: 'ignore' });
process.once('exit', () => nbServer.kill('SIGKILL'));
await until(() => fetch(`${BASE}/api/v1/config.php`).then((r) => r.ok), 8000, 'netboard 未启动');

// —— 假隔离服务 ——
const SOCKET = '/tmp/aura-isolation-e2e.sock'; // 套接字路径有长度上限
const STATE = path.join(FT, 'isolation-state.json');
fs.rmSync(STATE, { force: true });
fs.rmSync(SOCKET, { force: true });
let service = null;
let replies = [];
const startService = async () => {
  service = spawn(path.join(GUARD_TARGET, 'debug/fake_service'), [SOCKET, STATE, path.join(DATA, 'core/aura-core.pid')], { stdio: ['pipe', 'pipe', 'inherit'] });
  replies = [];
  readline.createInterface({ input: service.stdout }).on('line', (l) => replies.shift()?.(l));
  await new Promise((r) => replies.push(r));
};
const stopService = async () => {
  service?.kill('SIGKILL');
  service = null;
  await sleep(200);
};
process.once('exit', () => service?.kill('SIGKILL'));
const control = (line) => new Promise((r) => { replies.push(r); service.stdin.write(`${line}\n`); });
const dump = async () => JSON.parse(await control('dump'));

process.env.AURA_API_BASE = BASE;
process.env.AURA_TOKEN_STORE = 'file';
process.env.AURA_CONNECTION_TEST_MODE = '1';
process.env.AURA_CONNECTION_TEST_URL = `http://127.0.0.1:${target.address().port}/probe`;
process.env.AURA_ISOLATION_TEST_SOCKET = SOCKET;
await startVite();

const status = () => inv('isolation_status');
const account = () => inv('account_status');
const profiles = () => inv('list_profiles');
const coreRunning = async () => (await inv('get_core_status')).running;
const managed = async () => (await profiles()).find((p) => p.managed);
const pageText = () => js(`return document.body.innerText`);
const panel = () => js(`return document.querySelector('[data-testid="isolation-panel"]')?.innerText ?? ''`);
const summary = () => js(`return document.querySelector('[data-testid="isolation-summary"]')?.textContent ?? ''`);
const click = (text, scope = 'document') => js(`const root = ${scope}; const b = [...root.querySelectorAll('button')].find((x) => x.textContent.trim() === ${JSON.stringify(text)}); if (!b) throw new Error('没有按钮 ' + ${JSON.stringify(text)}); if (b.disabled) throw new Error('按钮不可用 ' + ${JSON.stringify(text)}); b.click();`);
const dialog = `document.querySelector('[role="dialog"]')`;
const check = (label, scope = `document`) => js(`const i = [...${scope}.querySelectorAll('input[type=checkbox]')].find((x) => x.getAttribute('aria-label') === ${JSON.stringify(label)}); if (!i) throw new Error('没有选项 ' + ${JSON.stringify(label)}); i.click(); await new Promise((r) => setTimeout(r, 30));`);
const phase = async (want, ms = 15000) => until(async () => { const s = await status(); return s.phase === want && s; }, ms, `没有变成 ${want}`);
const ackPopups = async () => { for (let i = 0; i < 4; i++) await js(`document.querySelector('[data-testid="notice-popup-ack"]')?.click(); await new Promise((r) => setTimeout(r, 200));`); };
/** 阻断在、没有泄漏的基本检查 */
const sealed = async (want = {}) => {
  const d = await dump();
  eq(d.violations, [], '假系统发现违规');
  eq(d.rules, true, '规则没了');
  for (const [k, v] of Object.entries(want)) eq(d[k], v, k);
  return d;
};

sec('没有隔离服务');
await launch();
await t('界面不出现隔离，普通内核照常', async () => {
  await until(async () => (await account()).enabled, 15000);
  const s = await status();
  eq([s.available, s.enabled], [false, false]);
  ok(s.reason.includes('没有安装'), s.reason);
  await rejects(inv('isolation_enable', { nodes: ['x'], lanPorts: [], consent: true }), /没有安装/);
});
await t('登录并开通套餐', async () => {
  await inv('account_register', { username: 'iso_user', password: 'password1', email: 'iso@example.com', inviteCode: '' }, 120000);
  const card = run(`$p = (new Netboard\\Commerce\\PlanManager($store))->create(['name' => '季卡', 'upstream_id' => 'default', 'duration_days' => 90]); echo (new Netboard\\Commerce\\CardManager($store, $config))->generate($p['id'], 1)['codes'][0];`).trim();
  await inv('account_redeem', { code: card });
  await until(managed, 15000, '订阅没有导入');
  await until(coreRunning, 20000, '内核没有启动');
  await js(`window.__aura.go('safety')`);
  await sleep(800);
  eq(await panel(), '');
});

sec('开启');
await startService();
await t('服务出现后自动可用，列出能用和不能用的节点', async () => {
  await until(async () => (await status()).available, 10000, '没有变成可用');
  await ackPopups();
  await until(() => panel(), 10000, '面板没有出现');
  const list = await inv('isolation_candidates');
  eq(list.filter((c) => c.ok).map((c) => c.name).sort(), ['坏节点', '日本 01', '香港 01'].sort());
  ok(list.find((c) => c.name === 'SOCKS').reason.includes('只支持'), JSON.stringify(list));
});
await t('节点连不通就不开，普通连接不受影响', async () => {
  eq((await inv('connect_proxy')).phase, 'connected');
  const pid = corePid();
  const e = await rejects(inv('isolation_enable', { nodes: ['香港 01', '坏节点'], lanPorts: [22], consent: true }), /坏节点/);
  ok(!e.includes('e2e-ss-password') && !e.includes(String(dead)), '错误里有节点信息');
  await rejects(inv('isolation_enable', { nodes: ['香港 01'], lanPorts: [22], consent: false }), /确认/);
  await rejects(inv('isolation_enable', { nodes: ['SOCKS'], lanPorts: [], consent: true }), /只支持/);
  await rejects(inv('isolation_enable', { nodes: ['不存在'], lanPorts: [], consent: true }), /没有节点/);
  await rejects(inv('isolation_enable', { nodes: ['香港 01'], lanPorts: [0], consent: true }), /端口/);
  const d = await dump();
  eq([d.phase, d.rules, d.core], [null, false, false]);
  eq((await inv('connection_status')).phase, 'connected');
  eq(corePid(), pid);
});
await t('系统里有冲突时不开，什么都没动', async () => {
  await control('conflict OtherVPN');
  await rejects(inv('isolation_enable', { nodes: ['香港 01'], lanPorts: [], consent: true }), /OtherVPN/);
  await control('conflict none');
  eq((await dump()).rules, false);
  eq((await inv('connection_status')).phase, 'connected');
});
await t('在界面上选节点、确认、开启：先阻断，再停普通代理，最后启动隔离代理', async () => {
  // 用掉一点普通流量，确认开启前会报上去
  eq((await curl(`http://fixture.invalid:${target.address().port}/bytes/1200000`, { proxy: 27890 })).code, 200);
  await sleep(1500);
  await js(`window.__aura.go('safety')`);
  await until(() => panel());
  await check('香港 01');
  await check('日本 01');
  await check('确认严格隔离的影响');
  const pid = corePid();
  run(`$store->pdo()->exec('UPDATE aura_devices SET last_report_at = 0');`);
  await click('开启严格隔离');
  await until(async () => (await summary()) === '已隔离，代理正常', 40000, '没有显示已隔离');
  const d = await sealed({ phase: 'active', stage: 'full', core: true, captured: true, nodes: 2 });
  eq(d.servers.sort(), [`127.0.0.1:${ssA}`, `127.0.0.1:${ssB}`].sort());
  ok(!alive(pid), '普通内核还在');
  eq(await coreRunning(), false);
  ok((await inv('connection_status')).phase !== 'connected', '普通连接还显示已连接');
  const s = await status();
  eq([s.nodes, s.lanPorts], [['香港 01', '日本 01'], [22, 3389, 5900]]);
  ok(s.notAfter > Date.now() / 1000, '没有按凭证给期限');
  ok(s.last.ok && s.last.steps.length >= 5, JSON.stringify(s.last));
  return s.last.steps.map((x) => `${x.label} ${x.ms}ms`).join('，');
});
await t('记录文件权限 600，没有节点凭据和地址', () => {
  for (const f of ['isolation.json', 'isolation-usage.json']) {
    const p = path.join(DATA, f);
    if (!fs.existsSync(p)) continue;
    eq(fs.statSync(p).mode & 0o777, 0o600, f);
    const text = fs.readFileSync(p, 'utf8');
    ok(!text.includes('e2e-ss-password') && !text.includes(String(ssA)), `${f} 里有节点信息`);
  }
});

sec('隔离中');
await t('普通内核和普通连接都不能用，界面说明原因', async () => {
  eq((await inv('connect_proxy')).phase, 'error');
  ok((await inv('connection_status')).error.includes('严格隔离已开启'));
  await rejects(inv('restart_core'), /严格隔离已开启/);
  await rejects(inv('enable_protection', { node: '香港 01', strict: false }), /严格隔离已开启/);
  await inv('patch_settings', { patch: { ipv6: false, logLevel: 'warning' } });
  await inv('patch_settings', { patch: { auraPort: 27896 } });
  await inv('patch_settings', { patch: { auraPort: 27898 } });
  eq(await coreRunning(), false);
  await js(`window.__aura.go('dashboard')`);
  await until(() => js(`return !!document.querySelector('[data-testid="isolation-banner"]')`));
  ok(await js(`return document.querySelector('button[aria-label="严格隔离已开启，不能连接普通代理"]').disabled`));
  await sealed({ phase: 'active' });
});
await t('代理断了：仍在隔离，如实显示连不通', async () => {
  await control('probe off');
  await js(`window.__aura.go('safety')`);
  await until(async () => (await summary()) === '代理不可用，公网已阻断', 45000, '没有显示代理不可用');
  const s = await status();
  eq([s.guard, s.capture, s.proxy], ['confirmed', 'ready', 'failed']);
  await control('probe on');
  await until(async () => (await summary()) === '已隔离，代理正常', 45000, '没有恢复');
});
await t('隔离内核退出：先阻断，几秒后自己恢复', async () => {
  await control('core-exit');
  await until(async () => (await dump()).stage === 'sealed', 5000, '没有收紧');
  await sealed({ core: false, phase: 'blocked', endpoints: 0 });
  await until(async () => (await dump()).core, 20000, '没有自动恢复');
  await phase('active', 5000);
  await sealed({ stage: 'full', core: true });
});
await t('规则被别的程序清掉：马上重建', async () => {
  await control('tamper');
  await until(async () => (await dump()).rules, 5000, '规则没有重建');
  // 被清掉的那一刻当然没有规则，这里只看发现以后怎么做
  await control('forgive');
  await phase('active', 20000);
  await sealed({ stage: 'full' });
});
await t('换节点；连不通的退回原来的', async () => {
  await inv('isolation_set_nodes', { nodes: ['日本 01'] });
  eq((await dump()).servers, [`127.0.0.1:${ssB}`]);
  eq((await status()).nodes, ['日本 01']);
  await control('probe off');
  await rejects(inv('isolation_set_nodes', { nodes: ['香港 01'] }), /退回/);
  eq((await dump()).servers, [`127.0.0.1:${ssB}`]);
  eq((await status()).nodes, ['日本 01']);
  await control('probe on');
  await sealed({ stage: 'full', endpoints: 1 });
});
await t('局域网端口可以改', async () => {
  await inv('isolation_set_lan', { ports: [] });
  eq((await status()).lanPorts, []);
  eq((await dump()).lan, 0);
  await inv('isolation_set_lan', { ports: [22] });
  eq((await dump()).lan, 1);
});
await t('程序被强杀再打开：隔离还在，普通内核不启动', async () => {
  killApp('SIGKILL');
  await until(() => !appPids().length, 10000);
  await sealed({ phase: 'active', core: true });
  await launch();
  await until(async () => (await account()).loggedIn, 15000);
  const s = await status();
  eq([s.enabled, s.phase, s.nodes], [true, 'active', ['日本 01']]);
  await sleep(3000);
  eq(await coreRunning(), false);
  await js(`window.__aura.go('dashboard')`);
  await ackPopups();
  // 代理每 30 秒检测一次，上一条用例把它断过
  await until(async () => (await pageText()).includes('严格隔离：已隔离，代理正常'), 45000, '概览没有提示');
});
await t('服务崩溃：显示状态未确认、普通代理仍不可用；服务回来后先阻断再自动恢复', async () => {
  await stopService();
  await js(`window.__aura.go('safety')`);
  await until(async () => (await summary()).startsWith('状态未确认'), 15000, '没有显示未确认');
  ok((await panel()).includes('管理员恢复'));
  ok(!(await panel()).includes('关闭隔离'));
  eq((await inv('connect_proxy')).phase, 'error');
  await startService();
  await until(async () => (await summary()) === '已隔离，代理正常', 30000, '没有恢复');
  await sealed({ phase: 'active', core: true });
});
await t('服务不应答：操作报未确认，不会误以为成功', async () => {
  await control('refuse on');
  await rejects(inv('isolation_set_lan', { ports: [3389] }), /联系不上|未确认/);
  ok((await status()).unknown);
  await control('refuse off');
  await until(async () => !(await status()).unknown, 10000);
  eq((await status()).lanPorts, [22]);
});

sec('账号联动');
const serverBytes = () => Number(run(`echo $store->pdo()->query("SELECT COALESCE(SUM(up + down), 0) FROM aura_usage WHERE dim = 'total'")->fetchColumn();`));
const guard = (daily, action = 'pause') => run(`Netboard\\Aura\\TrafficGuard::save($store, ['enabled' => true, 'daily_bytes' => ${daily}, 'monthly_bytes' => 0, 'action' => '${action}', 'warn_percent' => 80, 'alert_admin' => false]);`);
const report = async () => {
  run(`$store->pdo()->exec('UPDATE aura_devices SET last_report_at = 0');`);
  return inv('report_panel', { id: (await managed()).id });
};
await t('开启前的普通流量已上报；隔离期间的流量接着上报，不会变少', async () => {
  const before = serverBytes();
  ok(before > 1_000_000, `开启前的流量没报：${before}`);
  await control('usage 1000000 4000000');
  await until(async () => (await status()).usageDown >= 4_000_000, 10000, '客户端没有收到隔离流量');
  await report();
  ok(serverBytes() >= before + 5_000_000, `上报前 ${before}，之后 ${serverBytes()}`);
  await report();
  ok(serverBytes() < before + 6_000_000, '重复上报算了两次');
});
await t('流量用完：几十秒内停隔离代理，公网保持阻断', async () => {
  guard(serverBytes() + 4_000_000);
  await inv('account_refresh');
  eq((await status()).suspended, null);
  run(`$store->pdo()->exec('UPDATE aura_devices SET last_report_at = 0');`);
  await control('usage 0 6000000');
  const s = await until(async () => { const v = await status(); return v.suspended === 'traffic' && v; }, 60000, '没有因为流量用完暂停');
  eq([s.phase, s.guard], ['blocked', 'confirmed']);
  ok(s.suspendReason.includes('流量已用完'), s.suspendReason);
  await sealed({ phase: 'blocked', stage: 'sealed', core: false, endpoints: 0 });
  await until(async () => (await summary()) === '代理已暂停，公网已阻断');
  await rejects(inv('isolation_retry'), /暂停/);
  const state = run(`$u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId((new Netboard\\Commerce\\MemberManager($store))->findByUsername('iso_user')['id']); echo (new Netboard\\Aura\\TrafficGuard($store))->status($u, time())['paused'] ? 'paused' : 'running';`).trim();
  eq(state, 'paused', '停之前没有把最后的用量报给后台');
});
await t('管理员放行后，隔离代理自动恢复', async () => {
  run(`$u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId((new Netboard\\Commerce\\MemberManager($store))->findByUsername('iso_user')['id']); (new Netboard\\Aura\\TrafficGuard($store))->pass($u, time());`);
  await inv('account_refresh');
  const s = await phase('active', 20000);
  eq(s.suspended, null);
  guard(0, 'notice');
  await inv('account_refresh');
});
const changeExpiry = (days) => run(`$m = (new Netboard\\Commerce\\MemberManager($store))->findByUsername('iso_user'); $u = (new Netboard\\Subscription\\UserManager($store))->findByMemberId($m['id']); $l = $u['limits']; $l['expires_at'] = date(DATE_ATOM, time() + ${days} * 86400); $store->users()->updateUserProfile($u['id'], $u['name'], $l);`);
await t('到期：停代理、删账号订阅，隔离不解除；续费后恢复', async () => {
  changeExpiry(-1);
  await inv('account_refresh');
  await until(async () => (await status()).suspended === 'expired', 20000, '没有暂停');
  eq((await profiles()).filter((p) => p.managed).length, 0);
  await sealed({ phase: 'blocked', stage: 'sealed', core: false });
  changeExpiry(100);
  await inv('account_refresh');
  await phase('active', 30000);
  await until(managed, 15000, '订阅没有重新导入');
  eq(await coreRunning(), false, '隔离中导入订阅不该启动普通内核');
});

sec('关闭');
await t('在界面上关闭：规则最后移除，普通内核恢复，不自动连接', async () => {
  await js(`window.__aura.go('safety')`);
  await until(() => panel());
  await click('关闭隔离');
  await until(() => js(`return !!${dialog}`));
  ok((await js(`return ${dialog}.innerText`)).includes('流量会直连'));
  await click('关闭隔离', dialog);
  await until(async () => (await summary()) === '未开启', 30000, '没有关闭');
  const d = await dump();
  eq([d.phase, d.rules, d.core, d.captured, d.violations], [null, false, false, false, []]);
  await until(coreRunning, 20000, '普通内核没有恢复');
  eq((await inv('connection_status')).phase !== 'connected', true);
  eq((await inv('connect_proxy')).phase, 'connected');
  eq((await curl(`http://fixture.invalid:${target.address().port}/probe`, { proxy: 27890 })).code, 200);
  await inv('disconnect_proxy');
});
await t('普通内核回来后再上报，隔离期间的流量还在', async () => {
  const before = serverBytes();
  await report();
  ok(serverBytes() >= before, `变少了：${before} → ${serverBytes()}`);
});
await t('系统代理还原不了时也能关闭隔离，不会一直断网，并说明原因', async () => {
  await inv('isolation_enable', { nodes: ['香港 01'], lanPorts: [], consent: true }, 60000);
  const snapshot = path.join(DATA, '.proxy-session.json');
  fs.writeFileSync(snapshot, 'damaged-isolated-test-snapshot', { mode: 0o600 });
  const v = await inv('isolation_disable', {}, 60000);
  eq([v.enabled, (await dump()).rules], [false, false]);
  await until(async () => (await pageText()).includes('系统代理没能还原'), 8000, '没有说明系统代理没还原');
  fs.rmSync(snapshot, { force: true });
  eq((await inv('disconnect_proxy')).phase, 'disconnected');
  await inv('restart_core');
  await until(coreRunning, 20000);
});
await t('服务那边被管理员恢复：客户端发现后恢复普通使用', async () => {
  await inv('isolation_enable', { nodes: ['香港 01'], lanPorts: [], consent: true }, 60000);
  await sealed({ phase: 'active' });
  const v = await inv('isolation_recover', {}, 60000);
  eq([v.enabled, v.phase], [false, 'idle']);
  eq((await dump()).rules, false);
  await until(coreRunning, 20000, '普通内核没有恢复');
});
await t('退出登录：隔离不解除，代理停止；关闭后恢复普通网络', async () => {
  await inv('isolation_enable', { nodes: ['香港 01'], lanPorts: [], consent: true }, 60000);
  await inv('account_logout');
  await until(async () => (await status()).suspended === 'expired', 20000, '退出登录没有停代理');
  await sealed({ phase: 'blocked', stage: 'sealed', core: false });
  const v = await inv('isolation_disable', {}, 60000);
  eq(v.enabled, false);
  eq((await dump()).rules, false);
});
await t('页面没有报错', async () => {
  const errs = (await js(`return window.__ftErrors`)).filter((e) => !/401|ERR_CONNECTION|Failed to load resource|Load failed|Could not connect|WebSocket/.test(e));
  ok(!errs.length, errs.join('|').slice(0, 300));
});
await t('系统代理和默认路由全程未被改动', () => {
  eq(execFileSync('scutil', ['--proxy']).toString(), proxyBefore);
  eq(execFileSync('netstat', ['-rn', '-f', 'inet']).toString().split('\n').filter((l) => /^(default|0\/1|128\.0\/1)/.test(l)).join('\n'), routesBefore);
});

const fail = results.filter((r) => !r.ok);
fs.writeFileSync(path.join(FT, 'isolation-results.json'), JSON.stringify({ system: 'fake-platform', results }, null, 2));
for (const f of fail) console.log(`  ✗ [${f.section}] ${f.name}\n     ${f.detail.slice(0, 400)}`);
killApp('SIGTERM');
await sleep(1500);
killApp('SIGKILL');
await stopService();
nbServer.kill('SIGKILL');
ssServer.kill('SIGKILL');
upstream.close();
socks.close();
target.close();
for (const p of [HOME, TMP, SS_HOME]) fs.rmSync(p, { recursive: true, force: true });
for (const p of [STATE, SOCKET, nbEnv.NETBOARD_DATABASE_PATH, '/tmp/io_github_auraclash_ft_si.sock']) fs.rmSync(p, { force: true });
console.log(`\n总计 ${results.length}，通过 ${results.length - fail.length}，失败 ${fail.length}`);
process.exit(fail.length ? 1 : 0);
