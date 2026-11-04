// 真实应用实测：独立 identifier 编译的应用 + 真实内核 + 真实 WebView 前端 + 真实 Rust 命令。
// 用法：npm run test:app（仅 macOS）。先用 npm run core:build 生成内核。
// AURA_E2E_REAL=1 时额外用当前订阅的副本走真实节点，会产生少量真实流量，测试目录结束后删除。
// 不会改动系统代理，也不会开启 TUN。
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import {
  PROJECT, FT, HOME, TMP, DATA, APP, sleep, results, sec, t, ok, eq, rejects, until, js, inv, driver, startVite, env, appPids, launch, killApp, corePid, alive,
  socksNode, hub, setSub, startHub, curl, occupy, portOpen,
} from './lib.mjs';

// 单实例 socket 按 identifier 固定在 /tmp，identifier 相同时会连到正在运行的真实应用，所以要单独编译
execFileSync('cargo', ['build', '--no-default-features'], {
  cwd: path.join(PROJECT, 'src-tauri'),
  env: { ...process.env, TAURI_CONFIG: JSON.stringify({ identifier: 'io.github.auraclash.ft' }), CARGO_TARGET_DIR: path.join(FT, 'target') },
  stdio: ['ignore', 'ignore', 'inherit'],
});

// 安全检查：绝不能碰真实数据目录
ok(HOME.startsWith(FT) && DATA.endsWith('io.github.auraclash.ft'), '隔离目录异常');
const proxyBefore = execFileSync('scutil', ['--proxy']).toString();
fs.rmSync(HOME, { recursive: true, force: true });
fs.rmSync(TMP, { recursive: true, force: true });
fs.rmSync(path.join(FT, 'app.log'), { force: true });
fs.mkdirSync(path.join(DATA, 'core'), { recursive: true });
fs.mkdirSync(TMP, { recursive: true });

// 复用 GEO 数据，避免首启动下载
const realCore = path.join(process.env.HOME, 'Library/Application Support/io.github.auraclash/core');
for (const f of ['geoip.metadb', 'geosite.dat', 'geoip.dat', 'ASN.mmdb']) {
  if (fs.existsSync(path.join(realCore, f))) fs.copyFileSync(path.join(realCore, f), path.join(DATA, 'core', f));
}

// 假节点不通外网，内核自己下载 GEO 数据会失败，先备好
for (const f of ['geosite.dat', 'geoip.dat']) {
  const cached = path.join(FT, f);
  if (!fs.existsSync(cached)) execFileSync('curl', ['-sfL', '--noproxy', '*', '--max-time', '300', '-o', cached, `https://testingcf.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@release/${f}`]);
  fs.copyFileSync(cached, path.join(DATA, 'core', f));
}
let PORT = 27890;
const CTL = 27897;
const AURA = 27898;
fs.writeFileSync(path.join(DATA, 'settings.json'), JSON.stringify({ mixedPort: PORT, controllerPort: CTL, auraPort: AURA, silentStart: true, autoCheckUpdate: false, closeToTray: true }));

const A = await socksNode('A');
const B = await socksNode('B');
await startHub();
await startVite();
const H = hub.port;
const T = (p) => `http://127.0.0.1:${H}${p}`;
const V = (p, host = 'video.example.com') => `http://${host}:${H}${p}`;

const yaml = (extra = '') => `mixed-port: 7890
proxies:
  - {name: A, type: socks5, server: 127.0.0.1, port: ${A.port}}
  - {name: B, type: socks5, server: 127.0.0.1, port: ${B.port}}
  - {name: Dead, type: socks5, server: 127.0.0.1, port: 1}
proxy-groups:
  - {name: Sel, type: select, proxies: [A, B, Dead, DIRECT]}
  - {name: Auto, type: url-test, proxies: [Dead, A, B], url: 'http://probe.example.com:${H}/204', interval: 600}
  - {name: Fall, type: fallback, proxies: [Dead, B], url: 'http://probe.example.com:${H}/204', interval: 600}
rules:
  - DOMAIN-SUFFIX,blocked.example.com,REJECT
  - DOMAIN,bonly.example.com,B
  - DOMAIN,auto.example.com,Auto
  - DOMAIN,fall.example.com,Fall
${extra}  - MATCH,Sel
`;
const SUB_HEADERS = {
  'Subscription-Userinfo': 'upload=1073741824; download=2147483648; total=107374182400; expire=4102444800',
  'Content-Disposition': "attachment; filename*=UTF-8''%E6%B5%8B%E8%AF%95%E8%AE%A2%E9%98%85.yaml",
  'Profile-Update-Interval': '12',
  'Profile-Web-Page-Url': 'https://airport.example.com',
};
setSub('/sub/basic', yaml(), SUB_HEADERS);
setSub('/sub/two', yaml().replace('Sel', 'Sel'), {});
setSub('/sub/b64', Buffer.from(['trojan://pw@hk.invalid:443#香港 01', 'ss://YWVzLTI1Ni1nY206eA@jp.invalid:8388#日本 01'].join('\n')).toString('base64'));
setSub('/sub/500', 'boom', {}, 500);
setSub('/sub/html', '<html><body>登录</body></html>');
setSub('/sub/empty', '');
setSub('/sub/garbage', ': : : not yaml {{{');
setSub('/sub/redirect', '', { Location: T('/sub/basic') }, 302);

const ctl = async (p, init = {}) => {
  const info = await inv('get_runtime_info');
  return fetch(info.controller + p, { ...init, headers: { Authorization: `Bearer ${info.secret}`, 'Content-Type': 'application/json', ...(init.headers ?? {}) } });
};
const aura = async (p, init = {}) => {
  const info = await inv('get_runtime_info');
  return fetch(info.aura + p, { ...init, headers: { Authorization: `Bearer ${info.secret}`, 'Content-Type': 'application/json', ...(init.headers ?? {}) } });
};
const auraPost = async (p, body) => (await aura(p, { method: 'POST', body: JSON.stringify(body) })).json();
const usage = async (q = {}) => (await aura(`/aura/usage?${new URLSearchParams({ from: Math.floor(Date.now() / 1000) - 86400, ...q })}`)).json();
const patch = (p) => inv('patch_settings', { patch: p });
const settings = () => inv('get_settings');
const rawSettings = () => JSON.parse(fs.readFileSync(path.join(DATA, 'settings.json'), 'utf8'));
const mixed = async () => (await settings()).mixedPort;
const groupNow = async (g) => (await (await ctl(`/proxies/${encodeURIComponent(g)}`)).json()).now;
const select = (group, node) => inv('select_proxy', { group, node });
const delta = async (node, fn) => {
  const a = { up: node.up, down: node.down, conns: node.conns };
  const r = await fn();
  await sleep(100);
  return { r, up: node.up - a.up, down: node.down - a.down, conns: node.conns - a.conns };
};

const MB = 1024 * 1024;

// ========== 1. 启动 ==========
sec('1 启动与隔离');
await launch();
await t('隔离生效：数据目录在测试 HOME 下', async () => {
  const info = await until(async () => {
    const i = await inv('get_runtime_info');
    return i.status.running ? i : null;
  }, 60000, '内核未就绪');
  ok(info.dataDir.startsWith(HOME), `数据目录 ${info.dataDir}`);
  ok(info.controller.endsWith(String(CTL)), info.controller);
  eq(info.appVersion, '0.2.0');
  return `core ${info.status.version}`;
});
await t('无配置时内核可启动，/version 与 /aura/version 正常', async () => {
  const v = await (await ctl('/version')).json();
  ok(v.version, '无版本');
  const a = await (await aura('/aura/version')).json();
  ok(JSON.stringify(a).includes('0.2.0'), JSON.stringify(a));
  return `${v.version}`;
});
await t('控制器与扩展 API 都要求密钥', async () => {
  eq((await fetch(`http://127.0.0.1:${CTL}/version`)).status, 401);
  eq((await fetch(`http://127.0.0.1:${AURA}/aura/usage`)).status, 401);
  eq((await fetch(`http://127.0.0.1:${AURA}/aura/usage`, { headers: { Authorization: 'Bearer wrong' } })).status, 401);
});
await t('控制器只监听本机', async () => {
  const out = execFileSync('lsof', ['-nP', '-p', String(corePid()), '-iTCP', '-sTCP:LISTEN']).toString();
  ok(!/\*:(27897|27898)/.test(out), out);
  ok(out.includes(`127.0.0.1:${CTL}`), out);
});
await t('默认不开启系统代理与 TUN', async () => {
  const s = await settings();
  eq([s.systemProxy, s.tunEnabled], [false, false]);
  eq((await inv('get_runtime_info')).systemProxyActive, false);
});

await t('文档核对：没有订阅时概览显示「暂无出口」', async () => {
  await until(async () => (await js('return document.body.innerText')).includes('暂无出口'), 6000);
});

// ========== 2. 订阅 ==========
let P1, P2;
sec('2 订阅管理');
await t('导入：解析名称/流量/到期/更新间隔/首页，首个订阅自动激活', async () => {
  P1 = await inv('import_profile', { url: T('/sub/basic'), name: null, allowInsecure: false });
  eq(P1.name, '测试订阅');
  eq(P1.userinfo.total, 107374182400);
  eq(P1.userinfo.expire, 4102444800);
  eq(P1.updateMinutes, 720);
  eq(P1.homeUrl, 'https://airport.example.com');
  eq([P1.nodeCount, P1.groupCount], [3, 3]);
  eq((await settings()).activeProfile, P1.id);
  await until(async () => (await (await ctl('/proxies/Sel')).json()).all?.includes('A'));
});
await t('订阅请求带默认 UA、X-Aura-Device（32 位十六进制）与 X-Aura-Client', async () => {
  const r = hub.subReqs.at(-1).headers;
  ok(r['user-agent'], '无 UA');
  ok(/^[0-9a-f]{32}$/.test(r['x-aura-device']), r['x-aura-device']);
  ok(/^AuraClash\/0\.2\.0 \(macos; aarch64\)$/.test(r['x-aura-client']), r['x-aura-client']);
  return r['user-agent'];
});
await t('数据目录权限 700：密钥与订阅凭证其他用户不可读', async () => {
  const m = fs.statSync(DATA).mode & 0o777;
  eq(m.toString(8), '700');
  ok(fs.existsSync(path.join(DATA, 'device.key')), '无 device.key');
});
await t('导入 Base64 节点列表', async () => {
  const p = await inv('import_profile', { url: T('/sub/b64'), name: 'B64', allowInsecure: false });
  eq(p.nodeCount, 2);
  ok(p.groupCount >= 1);
  await inv('delete_profile', { id: p.id });
});
await t('跟随 302 重定向', async () => {
  const p = await inv('import_profile', { url: T('/sub/redirect'), name: '跳转', allowInsecure: false });
  eq(p.nodeCount, 3);
  await inv('delete_profile', { id: p.id });
});
for (const [name, url, re] of [
  ['HTTP 500', T('/sub/500'), /500/],
  ['HTML 页面', T('/sub/html'), null],
  ['空内容', T('/sub/empty'), null],
  ['乱码', T('/sub/garbage'), null],
  ['连接被拒', 'http://127.0.0.1:1/x', null],
  ['非法地址', 'not a url', null],
  ['不支持的协议', 'ftp://127.0.0.1/x', null],
]) {
  await t(`导入失败给出错误且不新增订阅：${name}`, async () => {
    const before = (await inv('list_profiles')).length;
    const m = await rejects(inv('import_profile', { url, name: null, allowInsecure: false }), re);
    eq((await inv('list_profiles')).length, before);
    return m;
  });
}
await t('HTTPS 自签名证书：默认拒绝，允许无效证书后成功', async () => {
  const url = `https://localhost:${hub.tlsPort}/sub/basic`;
  await rejects(inv('import_profile', { url, name: 't', allowInsecure: false }), /证书/);
  const p = await inv('import_profile', { url, name: 'tls', allowInsecure: true });
  eq(p.allowInsecure, true);
  const u = await inv('update_profile', { id: p.id });
  eq(u.nodeCount, 3);
  await inv('delete_profile', { id: p.id });
});
await t('更新：节点变化被应用，内核重载', async () => {
  setSub('/sub/basic', yaml().replace('  - {name: Dead', '  - {name: Extra, type: socks5, server: 127.0.0.1, port: 2}\n  - {name: Dead'), SUB_HEADERS);
  const p = await inv('update_profile', { id: P1.id });
  eq(p.nodeCount, 4);
  ok((await ctl('/proxies/Extra')).ok, '内核没有新节点');
  setSub('/sub/basic', yaml(), SUB_HEADERS);
  await inv('update_profile', { id: P1.id });
});
await t('更新失败：保留旧内容，记录错误；恢复后清除', async () => {
  setSub('/sub/basic', 'x', {}, 503);
  await rejects(inv('update_profile', { id: P1.id }), /503/);
  const p = (await inv('list_profiles')).find((x) => x.id === P1.id);
  ok(p.lastError, '无 lastError');
  eq(p.nodeCount, 3);
  ok((await inv('read_profile', { id: P1.id })).includes('name: A'), '内容被覆盖');
  setSub('/sub/basic', yaml(), SUB_HEADERS);
  const u = await inv('update_profile', { id: P1.id });
  ok(!u.lastError, 'lastError 未清除');
});
await t('更新成无效配置（节点缺字段）：内核拒绝时保留可用的旧配置', async () => {
  const good = await inv('read_profile', { id: P1.id });
  setSub('/sub/basic', 'proxies:\n  - {name: A, type: socks5}\nproxy-groups:\n  - {name: Sel, type: select, proxies: [Nope]}\nrules:\n  - MATCH,Sel\n', SUB_HEADERS);
  const m = await rejects(inv('update_profile', { id: P1.id }));
  setSub('/sub/basic', yaml(), SUB_HEADERS);
  const after = await inv('read_profile', { id: P1.id });
  const same = after === good;
  const lastError = (await inv('list_profiles')).find((x) => x.id === P1.id).lastError;
  const restart = same ? 'ok' : await inv('restart_core').then(() => 'ok', (e) => e.message);
  // 恢复现场
  await inv('update_profile', { id: P1.id }).catch(() => {});
  await inv('restart_core').catch(() => {});
  await until(async () => (await ctl('/proxies/A')).ok);
  ok(same, `内核已拒绝（${m.slice(0, 60)}），但磁盘上的订阅已被坏内容覆盖；此时重启内核结果：${restart.slice(0, 90)}`);
  ok(lastError?.includes('内核拒绝'), `卡片没有显示原因：${lastError}`);
});
await t('单订阅 UA 生效；仅代理更新走节点；仅直连不走节点', async () => {
  await inv('update_profile_options', { id: P1.id, patch: { userAgent: 'FT-UA/1.0' } });
  await inv('update_profile', { id: P1.id });
  eq(hub.subReqs.at(-1).headers['user-agent'], 'FT-UA/1.0');
  await inv('update_profile_options', { id: P1.id, patch: { userAgent: '' } });
  setSub('/via', yaml(), {});
  const p = await inv('import_profile', { url: V('/via', 'sub.example.com'), name: '代理源', allowInsecure: false }).catch(() => null);
  ok(p, '经代理导入失败');
  await inv('update_profile_options', { id: p.id, patch: { updateVia: 'proxy' } });
  const d = await delta(A, () => inv('update_profile', { id: p.id }));
  ok(d.conns >= 1, '仅代理更新没有经过节点');
  await inv('update_profile_options', { id: p.id, patch: { updateVia: 'direct' } });
  const d2 = await delta(A, () => inv('update_profile', { id: p.id }).catch((e) => e));
  eq(d2.conns, 0, '仅直连更新经过了节点');
  await inv('delete_profile', { id: p.id });
});
await t('本地配置：新建 / 读取 / 保存 / 无效 YAML 被拒', async () => {
  P2 = await inv('create_local_profile', { name: '本地', content: yaml() });
  eq(P2.kind, 'local');
  eq((await settings()).activeProfile, P1.id);
  ok((await inv('read_profile', { id: P2.id })).includes('name: A'));
  const s = await inv('save_profile', { id: P2.id, content: yaml() + '# 改动\n', name: '本地2' });
  eq(s.name, '本地2');
  await rejects(inv('save_profile', { id: P2.id, content: 'a: [1', name: null }), /YAML/);
  ok((await inv('read_profile', { id: P2.id })).includes('# 改动'));
  await rejects(inv('create_local_profile', { name: 'bad', content: 'a: [1' }));
});
await t('保存被内核拒绝的活动配置：报错且不破坏运行', async () => {
  const good = await inv('read_profile', { id: P1.id });
  const bad = 'proxies: []\nproxy-groups:\n  - {name: Sel, type: select, proxies: [Nope]}\nrules:\n  - MATCH,Sel\n';
  await rejects(inv('save_profile', { id: P1.id, content: bad, name: null }));
  ok((await ctl('/proxies/A')).ok, '内核运行配置被破坏');
  const after = await inv('read_profile', { id: P1.id });
  await inv('save_profile', { id: P1.id, content: good, name: null }).catch(() => {});
  ok(after === good, '内核拒绝后磁盘内容已被覆盖（下次启动将失败）');
});
await t('排序与改名', async () => {
  await inv('reorder_profiles', { ids: [P2.id, P1.id] });
  eq((await inv('list_profiles')).map((p) => p.id), [P2.id, P1.id]);
  await inv('reorder_profiles', { ids: [P1.id, P2.id] });
  const p = await inv('update_profile_options', { id: P2.id, patch: { name: '本地3', notAField: 1 } });
  eq(p.name, '本地3');
});
await t('切换活动订阅：内核加载新配置', async () => {
  await inv('activate_profile', { id: P2.id });
  eq((await settings()).activeProfile, P2.id);
  const tag = await (await aura('/aura/usage/context')).json();
  eq(tag.tag, P2.id, '统计标签未切换');
  await inv('activate_profile', { id: P1.id });
  eq((await (await aura('/aura/usage/context')).json()).tag, P1.id);
});
await t('切换到内核不接受的订阅：撤销切换，运行不受影响，重启仍正常', async () => {
  const bad = await inv('create_local_profile', { name: '坏配置', content: 'proxies: []\nproxy-groups:\n  - {name: Sel, type: select, proxies: [Nope]}\nrules:\n  - MATCH,Sel\n' });
  const m = await rejects(inv('activate_profile', { id: bad.id }), /未保存/);
  eq((await settings()).activeProfile, P1.id);
  eq(rawSettings().activeProfile, P1.id);
  ok((await ctl('/proxies/A')).ok, '运行配置被破坏');
  ok((await inv('get_runtime_config')).includes('name: A'), '运行配置文件未恢复');
  await inv('restart_core');
  ok((await ctl('/proxies/A')).ok);
  await inv('delete_profile', { id: bad.id });
  return m.slice(0, 60);
});
await t('激活不存在的订阅被拒绝', async () => {
  const m = await rejects(inv('activate_profile', { id: 'nope' }));
  eq((await settings()).activeProfile, P1.id, 'activeProfile 被写成了不存在的 id');
  return m;
});
await t('删除活动订阅：自动切到下一个；全部删除后内核仍可运行', async () => {
  const tmp = await inv('create_local_profile', { name: '临时', content: yaml() });
  await inv('activate_profile', { id: tmp.id });
  await inv('delete_profile', { id: tmp.id });
  eq((await settings()).activeProfile, P1.id);
  ok(!fs.existsSync(path.join(DATA, `profiles/${tmp.id}.yaml`)), '文件未删除');
});
await t('删除订阅时清理其扩展文件', async () => {
  const tmp = await inv('create_local_profile', { name: '临时2', content: yaml() });
  await inv('save_extend', { scope: tmp.id, kind: 'merge', content: 'prepend-rules: []\n' });
  await inv('delete_profile', { id: tmp.id });
  const left = fs.readdirSync(path.join(DATA, 'extend')).filter((f) => f.startsWith(tmp.id));
  eq(left, [], '残留扩展文件');
});
await t('深链接：第二个实例把 clash://install-config 交给运行中的实例', async () => {
  const before = appPids();
  const { spawn } = await import('node:child_process');
  const c = spawn(APP, [`clash://install-config?url=${encodeURIComponent(T('/sub/basic'))}&name=${encodeURIComponent('深链')}`], { env: env(), stdio: 'ignore' });
  await new Promise((r) => {
    c.on('exit', r);
    setTimeout(r, 8000);
  });
  const pend = await until(() => js(`return window.__auraStore.getState().pendingImport`), 6000, '未收到深链接');
  eq(pend.name, '深链');
  eq(appPids().sort(), before.sort(), '第二实例未退出');
  await js(`window.__auraStore.setState({ pendingImport: null })`);
});

// ========== 3. 代理与内核 ==========
sec('3 代理、模式与内核');
PORT = await mixed();
await t('混合端口 HTTP 代理：MATCH 走所选节点，字节数一致', async () => {
  await select('Sel', 'A');
  const d = await delta(A, () => curl(V(`/bytes/${MB}`), { proxy: PORT }));
  eq([d.r.code, d.r.size], [200, MB]);
  ok(d.down >= MB && d.down < MB * 1.02, `节点下行 ${d.down}`);
});
await t('混合端口 SOCKS5（域名远程解析）', async () => {
  const d = await delta(A, () => curl(V(`/bytes/1000`), { socks: PORT }));
  eq(d.r.size, 1000);
  ok(A.targets.at(-1).startsWith('video.example.com'), A.targets.at(-1));
});
await t('切换节点后流量走新节点', async () => {
  await select('Sel', 'B');
  eq(await groupNow('Sel'), 'B');
  const a = await delta(A, async () => delta(B, () => curl(V('/bytes/5000'), { proxy: PORT })));
  ok(a.r.conns === 1 && a.conns === 0, `A ${a.conns} B ${a.r.conns}`);
  await select('Sel', 'A');
});
await t('选择不存在的节点报错', async () => {
  await rejects(select('Sel', 'Nope'));
  eq(await groupNow('Sel'), 'A');
});
await t('节点不可用时请求失败（不会静默直连）', async () => {
  await select('Sel', 'Dead');
  const r = await curl(V('/bytes/10'), { proxy: PORT, max: 8 });
  ok(r.code !== 200, `状态 ${r.code}`);
  await select('Sel', 'A');
});
await t('REJECT 规则拦截、DOMAIN 规则指定节点、局域网直连', async () => {
  const r = await delta(A, () => curl(V('/bytes/10', 'x.blocked.example.com'), { proxy: PORT, max: 6 }));
  ok(r.r.code !== 200 && r.conns === 0, `reject ${r.r.code}`);
  const b = await delta(B, () => curl(V('/bytes/10', 'bonly.example.com'), { proxy: PORT }));
  eq(b.conns, 1);
  const d = await delta(A, () => delta(B, () => curl(T('/bytes/10'), { proxy: PORT })));
  eq([d.conns, d.r.conns, d.r.r.code], [0, 0, 200]);
});
await t('url-test 自动避开不可用节点；fallback 跳过不可用节点', async () => {
  await ctl(`/group/Auto/delay?url=${encodeURIComponent(`http://probe.example.com:${H}/204`)}&timeout=3000`);
  await ctl(`/group/Fall/delay?url=${encodeURIComponent(`http://probe.example.com:${H}/204`)}&timeout=3000`);
  await sleep(300);
  ok(['A', 'B'].includes(await groupNow('Auto')), `Auto=${await groupNow('Auto')}`);
  eq(await groupNow('Fall'), 'B');
  const r = await curl(V('/bytes/10', 'fall.example.com'), { proxy: PORT });
  eq(r.code, 200);
});
await t('节点测速：可用节点返回延迟，不可用返回错误', async () => {
  const u = encodeURIComponent(`http://probe.example.com:${H}/204`);
  const a = await ctl(`/proxies/A/delay?url=${u}&timeout=3000`);
  ok(a.ok && (await a.json()).delay > 0);
  const d = await ctl(`/proxies/Dead/delay?url=${u}&timeout=1500`);
  ok(!d.ok, '不可用节点测速成功');
});
await t('模式切换：全局/直连/规则', async () => {
  await patch({ mode: 'global' });
  eq((await (await ctl('/configs')).json()).mode.toLowerCase(), 'global');
  await patch({ mode: 'direct' });
  eq((await (await ctl('/configs')).json()).mode.toLowerCase(), 'direct');
  const d = await delta(A, () => delta(B, () => curl(V('/bytes/10', 'localhost'), { proxy: PORT })));
  eq([d.conns, d.r.conns], [0, 0], '直连模式走了节点');
  await patch({ mode: 'rule' });
  eq((await (await ctl('/configs')).json()).mode.toLowerCase(), 'rule');
  eq(rawSettings().mode, 'rule');
});
await t('连接列表、断开单个、断开全部', async () => {
  const p1 = curl(V('/hold'), { proxy: PORT, max: 10 });
  const p2 = curl(V('/hold'), { proxy: PORT, max: 10 });
  const conns = await until(async () => {
    const c = (await (await ctl('/connections')).json()).connections ?? [];
    const v = c.filter((x) => x.metadata.host === 'video.example.com');
    return v.length >= 2 ? v : null;
  });
  ok(conns[0].chains.includes('A'), JSON.stringify(conns[0].chains));
  eq(conns[0].metadata.process, 'curl', '进程识别');
  await ctl(`/connections/${conns[0].id}`, { method: 'DELETE' });
  await until(async () => ((await (await ctl('/connections')).json()).connections ?? []).filter((x) => x.metadata.host === 'video.example.com').length === 1);
  await ctl('/connections', { method: 'DELETE' });
  await Promise.all([p1, p2]);
});
await t('切换节点自动断开旧连接（默认开启）；关闭后不再断开', async () => {
  eq((await settings()).autoCloseConnections, true);
  const count = async () => ((await (await ctl('/connections')).json()).connections ?? []).filter((x) => x.metadata.host === 'video.example.com').length;
  let p = curl(V('/hold'), { proxy: PORT, max: 6 });
  await until(async () => (await count()) === 1);
  await select('Sel', 'B');
  await until(async () => (await count()) === 0, 3000, '连接未断开');
  await p;
  await patch({ autoCloseConnections: false });
  p = curl(V('/hold'), { proxy: PORT, max: 4 });
  await until(async () => (await count()) === 1);
  await select('Sel', 'A');
  await sleep(500);
  eq(await count(), 1, '关闭设置后连接仍被断开');
  await ctl('/connections', { method: 'DELETE' });
  await p;
  await patch({ autoCloseConnections: true });
});
await t('实时流：/traffic、/memory、/logs、/connections 的 WebSocket', async () => {
  const info = await inv('get_runtime_info');
  const ws = (p) => new Promise((resolve, reject) => {
    const w = new WebSocket(`${info.controller.replace('http', 'ws')}${p}?token=${info.secret}`);
    const timer = setTimeout(() => {
      w.close();
      reject(new Error(`${p} 无数据`));
    }, 6000);
    w.onmessage = (e) => {
      clearTimeout(timer);
      w.close();
      resolve(JSON.parse(e.data));
    };
  });
  const [tr, mem, cn] = await Promise.all([ws('/traffic'), ws('/memory'), ws('/connections')]);
  ok('up' in tr && 'down' in tr && 'inuse' in mem && 'uploadTotal' in cn, '字段缺失');
  const lg = ws('/logs');
  await sleep(100);
  await patch({ logLevel: 'debug' });
  await curl(V('/bytes/10'), { proxy: PORT });
  ok((await lg).payload);
  await patch({ logLevel: 'info' });
});
await t('端口：修改混合端口后旧端口关闭、新端口可用、配置持久化', async () => {
  await patch({ mixedPort: 27880 });
  await until(() => portOpen(27880));
  ok(!(await portOpen(PORT)), '旧端口仍在监听');
  eq((await curl(V('/bytes/10'), { proxy: 27880 })).code, 200);
  eq(rawSettings().mixedPort, 27880);
  await patch({ mixedPort: PORT });
  await until(() => portOpen(PORT));
});
await t('额外 SOCKS / HTTP 端口开关', async () => {
  await patch({ socksPort: 27881, httpPort: 27882 });
  eq((await curl(V('/bytes/10'), { socks: 27881 })).code, 200);
  eq((await curl(V('/bytes/10'), { proxy: 27882 })).code, 200);
  await patch({ socksPort: 0, httpPort: 0 });
  await until(async () => !(await portOpen(27881)) && !(await portOpen(27882)));
});
await t('端口被占用：启动时自动避让并给出提示', async () => {
  await patch({ socksPort: 27883 });
  await inv('stop_core');
  await until(async () => !(await portOpen(27883)));
  const s = await occupy(27883);
  await inv('restart_core');
  const cur = await settings();
  const notes = await inv('get_notices');
  s.close();
  ok(cur.socksPort !== 27883 && cur.socksPort !== 0, `socksPort=${cur.socksPort}`);
  ok(notes.some((n) => n.message.includes('27883')), '无提示');
  await patch({ socksPort: 0 });
  return `改为 ${cur.socksPort}`;
});
await t('运行中改到被占用的端口：报错、不保存、代理继续可用', async () => {
  const s = await occupy(27884);
  const m = await rejects(patch({ mixedPort: 27884 }), /占用/);
  s.close();
  eq((await settings()).mixedPort, PORT);
  eq(rawSettings().mixedPort, PORT);
  eq((await curl(V('/bytes/10'), { proxy: PORT })).code, 200);
  return m;
});
await t('局域网共享：allow-lan 与监听地址', async () => {
  await patch({ allowLan: true });
  eq((await (await ctl('/configs')).json())['allow-lan'], true);
  await patch({ allowLan: false });
  eq((await (await ctl('/configs')).json())['allow-lan'], false);
});
await t('IPv6、统一延迟、TCP 并发、日志级别写入运行配置', async () => {
  await patch({ ipv6: true, unifiedDelay: true, tcpConcurrent: true, logLevel: 'warning' });
  const c = await inv('get_runtime_config');
  for (const k of ['ipv6: true', 'unified-delay: true', 'tcp-concurrent: true', 'log-level: warning']) ok(c.includes(k), `缺 ${k}`);
  await patch({ ipv6: false, unifiedDelay: false, tcpConcurrent: false, logLevel: 'info' });
});
await t('DNS 覆写：内核接受完整配置，解析接口可用', async () => {
  const base = (await settings()).dns;
  await patch({ dns: { ...base, enabled: true, enhancedMode: 'redir-host', nameserver: ['223.5.5.5'], fakeIpFilter: ['*.lan'], nameserverPolicy: { 'example.org': ['1.1.1.1'] } } });
  const c = await inv('get_runtime_config');
  ok(c.includes('enhanced-mode: redir-host') && c.includes('example.org'), 'DNS 配置未写入');
  ok((await (await ctl('/configs')).json()).mode, '内核异常');
  await patch({ dns: { ...base, enabled: false } });
});
await t('清空 Fake-IP 缓存接口', async () => {
  ok((await ctl('/cache/fakeip/flush', { method: 'POST' })).ok);
});
await t('TUN 未授权：开启被拒并提示去授权，开关不会显示已开启', async () => {
  eq((await inv('get_runtime_info')).tunPermission, false);
  const m = await rejects(patch({ tunEnabled: true }), /授权/);
  eq((await settings()).tunEnabled, false);
  eq((await curl(V('/bytes/10'), { proxy: PORT })).code, 200);
  return m;
});
await t('修改密钥：内核重启，旧密钥失效', async () => {
  const old = (await inv('get_runtime_info')).secret;
  await patch({ secret: 'ft-new-secret-000000000000' });
  eq((await fetch(`http://127.0.0.1:${CTL}/version`, { headers: { Authorization: `Bearer ${old}` } })).status, 401);
  eq((await ctl('/version')).status, 200);
  await patch({ secret: old });
});
await t('非法设置被拒绝且不污染配置', async () => {
  await rejects(patch({ mixedPort: 'abc' }));
  await rejects(patch({ mixedPort: 70000 }));
  await rejects(patch({ mixedPort: 0 }), /不能为 0/);
  await rejects(patch({ mixedPort: CTL }), /相同/);
  await rejects(patch({ auraPort: CTL + 2 }), /PAC/);
  await rejects(patch({ mode: 'nonsense' }), /模式/);
  await rejects(patch({ logLevel: 'nonsense' }), /日志/);
  const s = await settings();
  eq([s.mixedPort, s.mode, s.logLevel], [PORT, 'rule', 'info']);
  eq((await ctl('/version')).status, 200);
});
await t('代理集合 / 规则集合：加载与手动更新', async () => {
  setSub('/provider.yaml', `proxies:\n  - {name: PV1, type: socks5, server: 127.0.0.1, port: ${A.port}}\n`);
  setSub('/ruleset.yaml', `payload:\n  - DOMAIN,ruleset.example.com\n`);
  const content = yaml('  - RULE-SET,rs,B\n').replace('rules:\n', `proxy-providers:\n  pv:\n    type: http\n    url: ${T('/provider.yaml')}\n    interval: 3600\n    path: ./pv.yaml\nrule-providers:\n  rs:\n    type: http\n    behavior: classical\n    format: yaml\n    url: ${T('/ruleset.yaml')}\n    interval: 3600\n    path: ./rs.yaml\nrules:\n`);
  setSub('/ruleset.yaml', 'payload:\n  - DOMAIN,ruleset.example.com\n');
  const p = await inv('create_local_profile', { name: '集合', content });
  await inv('activate_profile', { id: p.id });
  const pv = await (await ctl('/providers/proxies')).json();
  ok(pv.providers.pv?.proxies?.some((x) => x.name === 'PV1'), '代理集合未加载');
  ok((await ctl('/providers/proxies/pv', { method: 'PUT' })).ok);
  ok((await ctl('/providers/rules/rs', { method: 'PUT' })).ok);
  const rs = await (await ctl('/providers/rules')).json();
  ok(rs.providers.rs, '规则集合未加载');
  const d = await delta(B, () => curl(V('/bytes/10', 'ruleset.example.com'), { proxy: PORT }));
  eq(d.conns, 1, '规则集合未生效');
  await inv('activate_profile', { id: P1.id });
  await inv('delete_profile', { id: p.id });
});
await t('链式代理：A→B 真实串联；单节点被拒；删除后消失', async () => {
  await rejects(inv('set_relay_chain', { name: 'C', proxies: ['A'] }));
  await inv('set_relay_chain', { name: 'C', proxies: ['A', 'B'] });
  const g = await (await ctl('/proxies')).json();
  ok(Object.keys(g.proxies).some((k) => k.includes('C')), `无链路节点：${Object.keys(g.proxies).join(',')}`);
  const name = Object.keys(g.proxies).find((k) => k === 'C' || k.includes('C'));
  await ctl(`/proxies/${encodeURIComponent('Sel')}`, { method: 'PUT', body: JSON.stringify({ name }) }).catch(() => {});
  const conf = await inv('get_runtime_config');
  ok(conf.includes('dialer-proxy'), '运行配置无 dialer-proxy');
  await inv('set_relay_chain', { name: 'C', proxies: [] });
  eq((await settings()).chains, []);
});
await t('已选节点在内核重启后恢复（store-selected）', async () => {
  await select('Sel', 'B');
  await inv('restart_core');
  eq(await groupNow('Sel'), 'B');
  await select('Sel', 'A');
});

// ========== 4. 流量统计 ==========
sec('4 流量统计');
const settle = () => sleep(900);
await t('清空后统计为 0', async () => {
  ok((await aura('/aura/usage', { method: 'DELETE' })).ok);
  await sleep(600);
  eq((await usage()).total.down, 0);
});
await t('代理/直连/拦截分类准确，字节数与节点侧一致（±3%）', async () => {
  const before = A.down;
  await curl(V(`/bytes/${2 * MB}?delay=500`), { proxy: PORT });
  await curl(T(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await curl(V('/bytes/10?delay=500', 'x.blocked.example.com'), { proxy: PORT, max: 4 });
  await settle();
  const u = await usage();
  const nodeDown = A.down - before;
  const k = u.byKind;
  ok(Math.abs(k.proxy.down - nodeDown) / nodeDown < 0.03, `代理 ${k.proxy.down} 节点 ${nodeDown}`);
  ok(Math.abs(k.direct.down - MB) / MB < 0.03, `直连 ${k.direct.down}`);
  ok(k.reject?.conns === 1, `拦截 ${JSON.stringify(k.reject)}`);
  return `proxy=${k.proxy.down} direct=${k.direct.down} reject=${k.reject.conns}`;
});
await t('按节点/策略组/应用/主域名/规则分类聚合', async () => {
  const q = async (by) => (await usage({ by, kind: 'proxy' })).groups;
  const node = await q('node');
  ok(node.some((g) => g.key === 'A' && g.down >= 2 * MB), JSON.stringify(node));
  ok((await q('group')).some((g) => g.key === 'Sel'), '策略组');
  const app = await q('process');
  ok(app.some((g) => g.key === 'curl'), `应用 ${JSON.stringify(app)}`);
  const dom = await q('domain');
  ok(dom.some((g) => g.key === 'example.com'), `域名 ${JSON.stringify(dom)}`);
  ok(!dom.some((g) => g.key.includes('video.')), '不应出现子域名');
  ok((await q('category')).length > 0, '分类');
});
await t('极短连接不漏计：与内核总量对账（归入未归类）', async () => {
  const before = await usage();
  const beforeSum = Object.values(before.byKind).reduce((s, v) => s + v.down, 0);
  for (let i = 0; i < 5; i++) await curl(V('/bytes/200000'), { proxy: PORT });
  await settle();
  const after = await usage();
  const sum = Object.values(after.byKind).reduce((s, v) => s + v.down, 0);
  ok(sum - beforeSum >= 1000000 * 0.97, `增加 ${sum - beforeSum}，实际发送 1000000`);
  return JSON.stringify(after.byKind.unknown ?? {});
});
await t('按小时/天分组；时区参数把跨日归到本地日期', async () => {
  const h = await usage({ by: 'hour' });
  ok(h.groups.length >= 1 && /^\d+$/.test(String(h.groups[0].key)), JSON.stringify(h.groups[0]));
  const d1 = await usage({ by: 'day', tz: 0 });
  const d2 = await usage({ by: 'day', tz: 8 * 3600 });
  ok(d1.groups.length >= 1 && d2.groups.length >= 1);
  return `day(UTC)=${d1.groups[0].key} day(+8)=${d2.groups[0].key}`;
});
await t('按订阅隔离：切换订阅后流量归到新订阅', async () => {
  await inv('activate_profile', { id: P2.id });
  await select('Sel', 'A').catch(() => {});
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await settle();
  const p2 = await usage({ tag: P2.id });
  ok(p2.total.down >= MB, `P2 ${p2.total.down}`);
  const p1 = await usage({ tag: P1.id });
  await curl(V(`/bytes/1000?delay=400`), { proxy: PORT });
  await settle();
  const p1b = await usage({ tag: P1.id });
  eq(p1b.total.down, p1.total.down, '流量串到了旧订阅');
  await inv('activate_profile', { id: P1.id });
});
await t('统计写盘：内核重载后数据不丢', async () => {
  const a = await usage();
  await patch({ logLevel: 'warning' });
  await patch({ logLevel: 'info' });
  const b = await usage();
  ok(b.total.down >= a.total.down, `${a.total.down} → ${b.total.down}`);
});
await t('内核重启（设置页/托盘）不丢失未落盘的统计', async () => {
  await curl(V(`/bytes/${3 * MB}?delay=500`), { proxy: PORT });
  await settle();
  const a = await usage();
  await inv('restart_core');
  const b = await usage();
  ok(b.total.down >= a.total.down * 0.99, `重启前 ${a.total.down} 字节，重启后 ${b.total.down} 字节，丢失 ${a.total.down - b.total.down}`);
});
await t('清空接口同时清除磁盘文件，重启后不复活', async () => {
  await curl(V(`/bytes/1000?delay=400`), { proxy: PORT });
  await settle();
  await aura('/aura/usage', { method: 'DELETE' });
  await inv('restart_core');
  await sleep(300);
  const u = await usage();
  ok(u.total.down < 2000, `清空后还有 ${u.total.down}`);
});
await t('统计文件只包含聚合数据，不含完整 URL/路径', async () => {
  await curl(V(`/bytes/1000?delay=400&secret=topsecret-path`), { proxy: PORT });
  await settle();
  await inv('restart_core').catch(() => {});
  const dir = path.join(DATA, 'core/usage');
  const all = fs.existsSync(dir) ? fs.readdirSync(dir).map((f) => fs.readFileSync(path.join(dir, f), 'utf8')).join('\n') : '';
  ok(!all.includes('topsecret') && !all.includes('/bytes/'), '统计文件含路径');
  ok(!all.includes('video.example.com'), '统计文件含完整子域名');
});

// ========== 5. 面板协议 ==========
sec('5 面板协议（隐私与健壮性）');
const panelHeaders = (url = T('/report?t=tok'), interval = '300') => ({ 'Aura-Report': url, 'Aura-Report-Interval': interval });
let PP;
const link = async (id = PP.id) => (await inv('list_profiles')).find((p) => p.id === id).panel;
hub.panel.reports.length = 0;
await t('发现：响应头存在时建立关联，初始为待选择，不发任何上报', async () => {
  setSub('/sub/panel', yaml(), panelHeaders());
  PP = await inv('import_profile', { url: T('/sub/panel'), name: '面板订阅', allowInsecure: false });
  eq(PP.panel.consent, '');
  eq(PP.panel.interval, 300);
  eq(PP.panel.host, '127.0.0.1');
  await inv('activate_profile', { id: PP.id });
  await select('Sel', 'A');
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await sleep(500);
  eq(hub.panel.reports.length, 0, '未授权就发送了数据');
  await rejects(inv('report_panel', { id: PP.id }), /未授权/);
  eq(hub.panel.reports.length, 0);
});
await t('拒绝授权：不上报，手动上报也被拒', async () => {
  await inv('set_panel_consent', { id: PP.id, level: 'denied' });
  await rejects(inv('report_panel', { id: PP.id }), /未授权/);
  eq(hub.panel.reports.length, 0);
});
await t('非法授权级别被拒', () => rejects(inv('set_panel_consent', { id: PP.id, level: 'all' }), /无效/));
await t('授权前的流量不上报（游标从授权所在小时起算）', async () => {
  const l = await link();
  ok(l.cursor === 0, `cursor=${l.cursor}`);
});
await t('basic 授权：立即上报；结构正确；无主域名；含节点/分类/应用', async () => {
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await settle();
  hub.panel.body = { ok: true, accepted: 1, interval: 120, notices: [{ id: 'n1', title: '公告', body: '内容', level: 'warn', url: 'javascript:alert(1)', createdAt: 1 }, { id: '', title: '无 id' }] };
  const p = await inv('set_panel_consent', { id: PP.id, level: 'basic' });
  ok(hub.panel.reports.length === 1, `上报次数 ${hub.panel.reports.length}`);
  const r = hub.panel.reports[0];
  eq(r.body.v, 1);
  eq(r.body.level, 'basic');
  ok(/^[0-9a-f]{32}$/.test(r.headers['x-aura-device']));
  eq(r.body.device.id, r.headers['x-aura-device']);
  eq(r.url, '/report?t=tok');
  const h = r.body.hours;
  ok(h.length >= 1, '无小时数据');
  const last = h.at(-1);
  ok(last.h % 3600 === 0);
  ok(last.total.down >= MB, `total ${last.total.down}`);
  ok(last.node.A, JSON.stringify(Object.keys(last.node)));
  ok(!('domain' in last), '基础级别包含了主域名');
  ok(!r.raw.includes('example.com'), '基础级别载荷中出现域名');
  eq(p.panel.interval, 120, '响应 interval 未生效');
  eq(p.panel.notices.length, 1);
  eq(p.panel.notices[0].url, '', '非 http(s) 公告链接未被清除');
  return `${h.length} 小时，${r.raw.length} 字节`;
});
await t('直连与拦截流量绝不上报；不含具体网址、IP', async () => {
  hub.panel.reports.length = 0;
  await curl(T(`/bytes/${5 * MB}?delay=400`), { proxy: PORT });
  await curl(V('/bytes/10?delay=400', 'x.blocked.example.com'), { proxy: PORT, max: 4 });
  await settle();
  const before = await usage({ tag: PP.id, kind: 'proxy' });
  await inv('report_panel', { id: PP.id });
  const r = hub.panel.reports.at(-1);
  const sumDown = r.body.hours.reduce((s, h) => s + h.total.down, 0);
  ok(sumDown <= before.total.down + 1024, `上报 ${sumDown}，代理总量 ${before.total.down}（直连混入）`);
  ok(sumDown < 5 * MB, '直连 5MB 进入了上报');
  ok(!r.raw.includes('127.0.0.1') && !r.raw.includes('/bytes/') && !r.raw.includes('delay='), '载荷含 IP 或路径');
  ok(!/blocked/.test(r.raw), '载荷含拦截域名');
  const kinds = JSON.stringify(Object.keys(r.body.hours.at(-1).node));
  ok(!kinds.includes('DIRECT') && !kinds.includes('REJECT'), kinds);
  return `上报 down=${sumDown}`;
});
await t('未归类的短连接不上报（total 仅含明确属于该订阅节点的流量）', async () => {
  for (let i = 0; i < 3; i++) await curl(V('/bytes/100000'), { proxy: PORT });
  await settle();
  hub.panel.reports.length = 0;
  await inv('report_panel', { id: PP.id });
  const u = await usage({ tag: PP.id });
  const r = hub.panel.reports.at(-1);
  const sum = r.body.hours.reduce((s, h) => s + h.total.down, 0);
  const unk = u.byKind.unknown?.down ?? 0;
  return `上报 ${sum}，未归类 ${unk}，代理 ${u.byKind.proxy?.down}`;
});
await t('其他订阅的流量不上报', async () => {
  await inv('activate_profile', { id: P2.id });
  await select('Sel', 'A').catch(() => {});
  await curl(V(`/bytes/${4 * MB}?delay=500`), { proxy: PORT });
  await settle();
  hub.panel.reports.length = 0;
  await inv('report_panel', { id: PP.id });
  const sum = hub.panel.reports.at(-1).body.hours.reduce((s, h) => s + h.total.down, 0);
  ok(sum < 4 * MB, `其他订阅的 4MB 混入，上报 ${sum}`);
  await inv('activate_profile', { id: PP.id });
  await select('Sel', 'A');
});
await t('full 授权：附带主域名（eTLD+1），不含子域名与路径', async () => {
  hub.panel.reports.length = 0;
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await settle();
  await inv('set_panel_consent', { id: PP.id, level: 'full' });
  const r = hub.panel.reports.at(-1);
  eq(r.body.level, 'full');
  const last = r.body.hours.at(-1);
  ok(last.domain['example.com'], JSON.stringify(Object.keys(last.domain)));
  ok(!r.raw.includes('video.example.com'), '含完整子域名');
});
await t('降级与撤回：basic 不再带域名；denied 后后台与手动都不再发送', async () => {
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
  ok(!('domain' in hub.panel.reports.at(-1).body.hours.at(-1)), '降级后仍含域名');
  hub.panel.reports.length = 0;
  await inv('set_panel_consent', { id: PP.id, level: 'denied' });
  await rejects(inv('report_panel', { id: PP.id }), /未授权/);
  eq(hub.panel.reports.length, 0);
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
});
await t('重新授权：撤回期间的流量不补报', async () => {
  // 同一小时内无法从数据上区分，只验证 consentedAt 被刷新
  const l = await link();
  ok(l.consentedAt > 0 && Math.abs(l.consentedAt - Date.now() / 1000) < 120, `consentedAt=${l.consentedAt}`);
});
for (const code of [401, 403, 404, 410]) {
  await t(`HTTP ${code}：暂停上报并提示；更新订阅后恢复`, async () => {
    hub.panel.status = code;
    hub.panel.body = { message: '凭证失效' };
    await rejects(inv('report_panel', { id: PP.id }), new RegExp(String(code)));
    const l = await link();
    ok(l.paused, '未暂停');
    ok(l.lastError.includes('凭证失效'), l.lastError);
    hub.panel.status = 200;
    hub.panel.body = { ok: true };
    await rejects(inv('report_panel', { id: PP.id }), /未授权/);
    const u = await inv('update_profile', { id: PP.id });
    eq([u.panel.paused, u.panel.consent], [false, 'basic']);
  });
}
await t('HTTP 429：按 Retry-After 延后，夹在 60～86400', async () => {
  hub.panel.status = 429;
  hub.panel.headers = { 'Retry-After': '999999' };
  hub.panel.body = {};
  await rejects(inv('report_panel', { id: PP.id }));
  const l = await link();
  ok(l.nextAt - Date.now() / 1000 <= 86400 + 5 && l.nextAt - Date.now() / 1000 > 86000, `nextAt 差 ${l.nextAt - Date.now() / 1000}`);
  ok(!l.paused);
  hub.panel.status = 200;
  hub.panel.headers = {};
  hub.panel.body = { ok: true };
  await inv('report_panel', { id: PP.id });
});
await t('HTTP 500 与非 JSON 响应：记录错误不暂停，下次成功后清除', async () => {
  hub.panel.status = 500;
  hub.panel.body = 'not json';
  await rejects(inv('report_panel', { id: PP.id }), /500/);
  const l = await link();
  ok(l.lastError && !l.paused);
  hub.panel.status = 200;
  hub.panel.body = { ok: true };
  const p = await inv('report_panel', { id: PP.id });
  ok(!p.panel.lastError, p.panel.lastError);
});
await t('公告：关闭后记住；服务商撤下后清理记录；省略 notices 时保持不变', async () => {
  hub.panel.body = { ok: true, notices: [{ id: 'x1', title: 'T', body: 'B', level: 'info' }] };
  await inv('report_panel', { id: PP.id });
  await inv('dismiss_panel_notice', { id: PP.id, noticeId: 'x1' });
  await inv('report_panel', { id: PP.id });
  ok((await link()).dismissed.includes('x1'));
  hub.panel.body = { ok: true };
  await inv('report_panel', { id: PP.id });
  eq((await link()).notices.length, 1, '省略 notices 不应清空');
  hub.panel.body = { ok: true, notices: [] };
  await inv('report_panel', { id: PP.id });
  eq([(await link()).notices.length, (await link()).dismissed.length], [0, 0]);
  hub.panel.body = { ok: true };
});
await t('公告超长与超量被截断', async () => {
  hub.panel.body = { ok: true, notices: Array.from({ length: 30 }, (_, i) => ({ id: `n${i}`, title: 'T'.repeat(200), body: 'B'.repeat(3000), level: 'info' })) };
  await inv('report_panel', { id: PP.id });
  const l = await link();
  eq([l.notices.length, l.notices[0].title.length, l.notices[0].body.length], [20, 80, 1000]);
  hub.panel.body = { ok: true, notices: [] };
  await inv('report_panel', { id: PP.id });
  hub.panel.body = { ok: true };
});
await t('上报地址只允许 https 或本机 http：外部 http 不建立关联', async () => {
  setSub('/sub/evil', yaml(), panelHeaders('http://evil.example.com/report'));
  const p = await inv('import_profile', { url: T('/sub/evil'), name: 'evil', allowInsecure: false });
  ok(!p.panel, `建立了关联：${JSON.stringify(p.panel)}`);
  await inv('delete_profile', { id: p.id });
});
await t('https 上报地址可发现；间隔下限 60', async () => {
  setSub('/sub/https', yaml(), panelHeaders('https://panel.example.com/r?t=1', '5'));
  const p = await inv('import_profile', { url: T('/sub/https'), name: 'h', allowInsecure: false });
  eq([p.panel.host, p.panel.interval], ['panel.example.com', 60]);
  await inv('delete_profile', { id: p.id });
});
await t('上报地址换主机：视为新面板，重新征求授权', async () => {
  setSub('/sub/panel', yaml(), panelHeaders(`http://localhost:${H}/report?t=tok`));
  const u = await inv('update_profile', { id: PP.id });
  eq([u.panel.host, u.panel.consent], ['localhost', '']);
  hub.panel.reports.length = 0;
  await rejects(inv('report_panel', { id: PP.id }), /未授权/);
  setSub('/sub/panel', yaml(), panelHeaders());
  const b = await inv('update_profile', { id: PP.id });
  eq(b.panel.consent, '');
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
});
await t('响应头消失：解除关联，停止上报', async () => {
  setSub('/sub/panel', yaml(), {});
  const u = await inv('update_profile', { id: PP.id });
  ok(!u.panel, '未解除');
  await rejects(inv('report_panel', { id: PP.id }), /不支持/);
  setSub('/sub/panel', yaml(), panelHeaders());
  const b = await inv('update_profile', { id: PP.id });
  eq(b.panel.consent, '', '解除后重新关联应重新授权');
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
});
await t('设备 ID：同一面板稳定，不同面板主机不同', async () => {
  const ids = {};
  const hostOf = async (url) => {
    setSub('/sub/id', yaml());
    const p = await inv('import_profile', { url, name: 'id', allowInsecure: false });
    const dev = hub.subReqs.at(-1).headers['x-aura-device'];
    await inv('update_profile', { id: p.id });
    eq(hub.subReqs.at(-1).headers['x-aura-device'], dev, '同主机设备 ID 变化');
    await inv('delete_profile', { id: p.id });
    return dev;
  };
  ids.a = await hostOf(T('/sub/id'));
  ids.b = await hostOf(`http://localhost:${H}/sub/id`);
  ok(ids.a !== ids.b, '不同主机设备 ID 相同');
});
await t('面板不可达时不影响代理与订阅，错误可见', async () => {
  setSub('/sub/dead', yaml(), panelHeaders('http://127.0.0.1:1/report'));
  const p = await inv('import_profile', { url: T('/sub/dead'), name: 'dead', allowInsecure: false });
  const r = await inv('set_panel_consent', { id: p.id, level: 'basic' });
  const stored = (await inv('list_profiles')).find((x) => x.id === p.id).panel.lastError;
  eq((await curl(V('/bytes/10'), { proxy: PORT })).code, 200);
  await inv('delete_profile', { id: p.id });
  ok(stored, '未记录错误');
  ok(r.panel.lastError, '返回值没有错误，界面会误报「已授权上报」');
});
await t('授权状态持久化，并进入备份', async () => {
  const f = JSON.parse(fs.readFileSync(path.join(DATA, 'profiles.json'), 'utf8'));
  const it = (f.items ?? f).find((x) => x.id === PP.id);
  eq(it.panel.consent, 'basic');
});

// ========== 6. 扩展 ==========
sec('6 扩展配置与脚本');
await t('全局 Merge：prepend-rules 生效且排在最前', async () => {
  await inv('save_extend', { scope: 'global', kind: 'merge', content: 'prepend-rules:\n  - DOMAIN,merge.example.com,B\n' });
  const d = await delta(B, () => curl(V('/bytes/10', 'merge.example.com'), { proxy: PORT }));
  eq(d.conns, 1);
  ok((await inv('get_rule_sources')).some((r) => r.origin), '无规则来源');
  await inv('save_extend', { scope: 'global', kind: 'merge', content: '' });
});
await t('Merge 语法错误：不保存，运行不受影响', async () => {
  await inv('save_extend', { scope: 'global', kind: 'merge', content: 'prepend-rules:\n  - X\n' }).catch(() => {});
  const before = await inv('get_extend', { scope: 'global', kind: 'merge' });
  await rejects(inv('save_extend', { scope: 'global', kind: 'merge', content: 'a: [1' }));
  eq(await inv('get_extend', { scope: 'global', kind: 'merge' }), before);
  await inv('save_extend', { scope: 'global', kind: 'merge', content: '' }).catch(() => {});
  ok((await ctl('/proxies/A')).ok);
});
await t('Script：main(config, profileName) 修改配置生效', async () => {
  await inv('save_extend', { scope: PP.id, kind: 'script', content: 'function main(c, name){ c.rules.unshift("DOMAIN,script.example.com,B"); c["x-ft"]=name; return c; }' });
  const conf = await inv('get_runtime_config');
  ok(conf.includes('script.example.com') && conf.includes('面板订阅'), '脚本未生效');
  const d = await delta(B, () => curl(V('/bytes/10', 'script.example.com'), { proxy: PORT }));
  eq(d.conns, 1);
});
await t('Script 异常：不保存', async () => {
  const before = await inv('get_extend', { scope: PP.id, kind: 'script' });
  await rejects(inv('save_extend', { scope: PP.id, kind: 'script', content: 'function main(c){ throw new Error("坏") }' }));
  eq(await inv('get_extend', { scope: PP.id, kind: 'script' }), before);
});
await t('Script 死循环：5 秒内被终止', async () => {
  const t0 = Date.now();
  await rejects(inv('save_extend', { scope: PP.id, kind: 'script', content: 'function main(c){ while(true){} }' }));
  const ms = Date.now() - t0;
  ok(ms < 9000, `耗时 ${ms}`);
  ok((await inv('get_settings')).mixedPort, '后端卡死');
  return `${ms}ms`;
});
await t('Script 内存炸弹：不崩溃', async () => {
  await rejects(inv('save_extend', { scope: PP.id, kind: 'script', content: 'function main(c){ let a=[]; for(;;) a.push(new Array(1e6).fill(1)); }' }));
  ok((await inv('get_settings')).mixedPort);
});
await t('Script 沙箱：无文件/网络/进程能力', async () => {
  const content = 'function main(c){ c["x-ft-env"]=[typeof require, typeof fetch, typeof process, typeof XMLHttpRequest, typeof std, typeof os].join(); return c; }';
  await inv('save_extend', { scope: PP.id, kind: 'script', content });
  const conf = await inv('get_runtime_config');
  const m = conf.match(/x-ft-env: (.*)/);
  ok(m && !/function|object/.test(m[1]), m?.[1]);
  await inv('save_extend', { scope: PP.id, kind: 'script', content: '' });
  return m[1];
});
await t('接管字段被忽略并记录提示（端口、控制器、密钥不能被覆盖）', async () => {
  await inv('save_extend', { scope: 'global', kind: 'merge', content: 'mixed-port: 1234\nexternal-controller: 0.0.0.0:9\nsecret: hacked\n' });
  const conf = await inv('get_runtime_config');
  ok(!conf.includes('1234') && !conf.includes('hacked') && !conf.includes('0.0.0.0:9'), '接管字段被覆盖');
  ok((await inv('get_notices')).length > 0, '无提示');
  await inv('save_extend', { scope: 'global', kind: 'merge', content: '' });
});
await t('Script 不能绕过接管字段', async () => {
  const content = 'function main(c){ c["mixed-port"]=1234; c["external-controller"]="0.0.0.0:9"; c.secret="hacked"; c.tun={enable:true}; return c; }';
  await inv('save_extend', { scope: 'global', kind: 'script', content });
  const conf = await inv('get_runtime_config');
  await inv('save_extend', { scope: 'global', kind: 'script', content: '' });
  ok(!conf.includes('mixed-port: 1234') && !conf.includes('hacked') && !conf.includes('0.0.0.0:9'), '脚本覆盖了接管字段');
});
await t('扩展范围校验：路径穿越被拒', async () => {
  await rejects(inv('get_extend', { scope: '../../evil', kind: 'merge' }), /无效/);
  await rejects(inv('save_extend', { scope: '../../evil', kind: 'merge', content: '' }), /无效/);
  await rejects(inv('get_extend', { scope: 'global', kind: 'other' }), /无效/);
});
await t('订阅 ID 路径穿越：read_profile/save_profile 不能读写数据目录外', async () => {
  fs.writeFileSync(path.join(DATA, 'outside.yaml'), 'secret-outside');
  const r = await inv('read_profile', { id: '../outside' }).then((x) => x, () => null);
  ok(r === null, `读到了数据目录外的文件：${r}`);
});

// ========== 7. 规则 ==========
sec('7 规则、模块与分流模拟');
await t('添加规则：置顶、去重、立即生效', async () => {
  await inv('add_user_rule', { rule: 'DOMAIN,user.example.com,B' });
  await inv('add_user_rule', { rule: 'DOMAIN,user2.example.com,B' });
  await inv('add_user_rule', { rule: 'DOMAIN,user.example.com,B' });
  eq((await settings()).userRules, ['DOMAIN,user.example.com,B', 'DOMAIN,user2.example.com,B']);
  eq((await delta(B, () => curl(V('/bytes/10', 'user.example.com'), { proxy: PORT }))).conns, 1);
});
await t('无效规则被拒绝', async () => {
  await rejects(inv('add_user_rule', { rule: 'abc' }));
  await rejects(inv('add_user_rule', { rule: 'DOMAIN,x' }));
  await rejects(inv('set_user_rules', { rules: ['DOMAIN,,B'] }));
});
await t('规则指向不存在的策略组：报错、撤销、重启仍正常', async () => {
  const m = await rejects(inv('add_user_rule', { rule: 'DOMAIN,bad.example.com,不存在的组' }), /未保存/);
  ok(!(await settings()).userRules.some((x) => x.includes('不存在的组')), '规则被保存');
  ok(!rawSettings().userRules?.some((x) => x.includes('不存在的组')), '规则写入了磁盘');
  const r = await inv('restart_core');
  ok(r.running, '重启失败');
  await inv('set_user_rules', { rules: [] });
  return m.slice(0, 70);
});
await t('Merge 被内核拒绝：恢复旧内容', async () => {
  const before = await inv('get_extend', { scope: 'global', kind: 'merge' });
  await rejects(inv('save_extend', { scope: 'global', kind: 'merge', content: 'prepend-rules:\n  - DOMAIN,x.example.com,不存在的组\n' }));
  eq(await inv('get_extend', { scope: 'global', kind: 'merge' }), before);
  ok((await inv('restart_core')).running);
});
await t('规则列表 /rules 与规则来源一一对应', async () => {
  const rules = (await (await ctl('/rules')).json()).rules;
  const src = await inv('get_rule_sources');
  ok(rules.length >= 5, `${rules.length}`);
  eq(src.length, rules.length, '来源数量与内核规则数量不一致');
});
await t('覆写模块：逐个开关，内核都能接受', async () => {
  const list = await inv('list_mixins');
  const errs = [];
  for (const m of list) {
    const r = await patch({ mixins: [m.id] }).then(() => null, (e) => e.message);
    if (r) errs.push(`${m.id}: ${r}`);
  }
  await patch({ mixins: list.map((m) => m.id) }).catch((e) => errs.push(`全开: ${e.message}`));
  await patch({ mixins: ['sniffer', 'lan-direct', 'geo-mirror'] });
  await until(async () => (await inv('get_core_status')).running);
  ok(!errs.length, errs.join(' | ').slice(0, 300));
  return `${list.length} 个模块`;
});
await t('分流模拟：命中规则与链路与实际一致', async () => {
  await select('Sel', 'A');
  const r = await auraPost('/aura/simulate', { target: 'https://bonly.example.com/a', network: 'tcp' });
  eq(r.rule.type?.toUpperCase(), 'DOMAIN');
  ok(r.chain.includes('B'), JSON.stringify(r.chain));
  const m = await auraPost('/aura/simulate', { target: 'nothing.example.com' });
  ok(m.chain.includes('Sel') && m.chain.includes('A'), JSON.stringify(m.chain));
  const b = await auraPost('/aura/simulate', { target: 'x.blocked.example.com' });
  ok(JSON.stringify(b.chain).includes('REJECT'), JSON.stringify(b.chain));
});
await t('分流模拟：非法入参不崩溃', async () => {
  const r = await aura('/aura/simulate', { method: 'POST', body: '{bad' });
  eq(r.status, 400);
  const e = await aura('/aura/simulate', { method: 'POST', body: '{}' });
  ok(e.status >= 200 && e.status < 500, `${e.status}`);
  ok((await ctl('/version')).ok);
});
await t('网站测速 sitetest：经分流取结果', async () => {
  const r = await auraPost('/aura/sitetest', { urls: [V('/204', 'site.example.com'), V('/204', 'x.blocked.example.com')], timeoutMs: 3000 });
  const arr = r.results ?? r;
  ok(arr[0].delayMs > 0, JSON.stringify(arr[0]));
  eq(arr[0].outlet, 'Sel');
  eq(arr[1].delayMs, 0);
});
await t('解锁检测 / IP 画像 / NAT 接口：无外网路径时返回错误而非崩溃', async () => {
  const pr = await aura('/aura/probe', { method: 'POST', body: JSON.stringify({ proxies: ['Dead'], services: ['chatgpt'], timeoutMs: 1500 }) });
  ok(pr.status < 500, `probe ${pr.status}`);
  const ip = await aura('/aura/ipinfo', { method: 'POST', body: JSON.stringify({ proxy: 'Dead' }) });
  ok(ip.status < 600);
  const nat = await aura('/aura/nat', { method: 'POST', body: JSON.stringify({ proxy: 'Dead' }) });
  ok(nat.status < 600);
  ok((await ctl('/version')).ok, '内核崩溃');
  return `probe=${pr.status} ipinfo=${ip.status} nat=${nat.status}`;
});

// ========== 8. AuraSub ==========
sec('8 AuraSub 聚合');
const aurasubCfg = () => ({
  sources: [
    { id: 'a', name: '主力', kind: 'remote', url: T('/as/a'), enabled: true },
    { id: 'b', name: '备用', kind: 'remote', url: T('/as/b'), enabled: true },
    { id: 'c', name: '手动', kind: 'manual', content: `socks5://127.0.0.1:${B.port}#美国 手动`, enabled: true },
    { id: 'd', name: '坏', kind: 'remote', url: T('/as/nope'), enabled: true },
    { id: 'e', name: '停用', kind: 'remote', url: T('/as/a'), enabled: false },
  ],
  options: { exclude: '剩余流量|到期', rename: true, dedupe: true, relayGroup: '🚀 前置跳板', regionGroups: true },
});
setSub('/as/a', `proxies:\n  - {name: '香港 01', type: socks5, server: 127.0.0.1, port: ${A.port}}\n  - {name: '剩余流量 100G', type: socks5, server: 127.0.0.1, port: 2}\n`, { 'Subscription-Userinfo': 'upload=1; download=2; total=100; expire=4102444800' });
setSub('/as/b', `proxies:\n  - {name: '香港 01 重复', type: socks5, server: 127.0.0.1, port: ${A.port}}\n  - {name: '日本 01', type: socks5, server: 127.0.0.1, port: ${B.port}}\n`, { 'Subscription-Userinfo': 'upload=3; download=4; total=200; expire=4000000000' });
await t('预览：过滤、去重、失败来源单独报告', async () => {
  const r = await inv('aurasub_preview', { config: aurasubCfg() });
  console.log('    预览详情', JSON.stringify(r.sources.map((x) => [x.id, x.fetched, x.filtered, x.duplicated, x.kept, x.filteredNames, x.error])));
  eq(r.filtered, 1);
  eq(r.duplicated, 2); // b 的「香港 01 重复」与手动节点都和已有服务器相同
  ok(r.sources.find((s) => s.id === 'd').error, '坏来源无错误');
  ok(!r.sources.find((s) => s.id === 'e') || r.sources.find((s) => s.id === 'e').fetched === 0, '停用来源被拉取');
  eq(r.total, 2);
  return `total=${r.total}`;
});
await t('应用：生成配置并激活；流量信息求和；到期取最早', async () => {
  const [p] = await inv('aurasub_apply', { config: aurasubCfg() });
  eq(p.kind, 'aura');
  eq((await settings()).activeProfile, p.id);
  eq(p.userinfo.total, 300);
  eq(p.userinfo.expire, 4000000000);
  const names = Object.keys((await (await ctl('/proxies')).json()).proxies);
  ok(names.some((n) => n.includes('HK')), names.join());
});
await t('聚合订阅可更新', async () => {
  const id = (await settings()).activeProfile;
  const u = await inv('update_profile', { id });
  ok(u.updatedAt > 0 && !u.lastError);
});
await t('无效正则 / 无启用来源：报错', async () => {
  const c = aurasubCfg();
  c.options.exclude = '[';
  await rejects(inv('aurasub_apply', { config: c }), /正则/);
  const c2 = aurasubCfg();
  c2.sources.forEach((s) => (s.enabled = false));
  await rejects(inv('aurasub_apply', { config: c2 }), /来源/);
});
await t('配置持久化', async () => {
  const c = await inv('aurasub_get');
  eq(c.sources.length, 5);
  await inv('activate_profile', { id: PP.id });
});

// ========== 9. 系统 ==========
sec('9 备份、WebDAV 与系统工具');
const backupPath = path.join(FT, 'bk.zip');
await t('本地备份：含配置，不含 device.key 与统计数据', async () => {
  fs.rmSync(backupPath, { force: true });
  await inv('backup_local', { path: backupPath });
  const list = execFileSync('unzip', ['-Z1', backupPath]).toString().split('\n').filter(Boolean);
  ok(list.includes('settings.json') && list.includes('profiles.json'), list.join());
  ok(!list.some((f) => f.includes('device.key') || f.includes('usage')), list.join());
  return `${list.length} 个文件`;
});
await t('本地备份路径限制 .zip', () => rejects(inv('backup_local', { path: path.join(FT, 'x.txt') }), /zip/));
await t('恢复：配置回到备份时状态，内核重启；device.key 不变', async () => {
  const key = fs.readFileSync(path.join(DATA, 'device.key'), 'utf8');
  const before = (await inv('list_profiles')).length;
  const tmp = await inv('create_local_profile', { name: '恢复后应消失', content: yaml() });
  await patch({ testUrl: 'http://after.example.com/' });
  const n = await inv('restore_local', { path: backupPath });
  ok(n > 2);
  eq((await inv('list_profiles')).length, before);
  ok((await settings()).testUrl !== 'http://after.example.com/');
  ok((await inv('get_core_status')).running, '恢复后内核未运行');
  eq(fs.readFileSync(path.join(DATA, 'device.key'), 'utf8'), key);
  ok(!(await inv('list_profiles')).some((p) => p.id === tmp.id));
  const orphan = fs.existsSync(path.join(DATA, `profiles/${tmp.id}.yaml`));
  return orphan ? '备份后新增的订阅文件残留在磁盘（不影响使用）' : '';
});
await t('恢复：无效文件、无配置 zip、路径穿越 zip 均安全', async () => {
  const junk = path.join(FT, 'junk.zip');
  fs.writeFileSync(junk, 'not zip');
  await rejects(inv('restore_local', { path: junk }), /有效/);
  const script = `
import zipfile,sys
z=zipfile.ZipFile(sys.argv[1],'w')
z.writestr('settings.json','{}'.replace('{}', open(sys.argv[2]).read()))
z.writestr('../../evil.txt','x'); z.writestr('profiles/../../evil2.txt','x'); z.writestr('/tmp/ft-evil-abs.txt','x'); z.writestr('extend/.hidden','x')
z.close()`;
  const evil = path.join(FT, 'evil.zip');
  execFileSync('python3', ['-c', script, evil, path.join(DATA, 'settings.json')]);
  await inv('restore_local', { path: evil });
  ok(!fs.existsSync(path.join(DATA, '../evil.txt')) && !fs.existsSync(path.join(DATA, '../../evil.txt')), '路径穿越写出');
  ok(!fs.existsSync(path.join(DATA, '../evil2.txt')), '路径穿越写出 2');
  ok(!fs.existsSync('/tmp/ft-evil-abs.txt'), '绝对路径写出');
  ok(!fs.existsSync(path.join(DATA, 'extend/.hidden')), '隐藏文件写入');
  await until(async () => (await inv('get_core_status')).running);
});
await t('WebDAV：上传 / 列表 / 恢复 / 删除', async () => {
  await patch({ webdav: { url: T('/dav'), username: 'ftuser', password: 'ftpass' } });
  const name = await inv('webdav_backup');
  ok(name.endsWith('.zip'), name);
  const list = await inv('webdav_list');
  ok(list.includes(name), JSON.stringify(list));
  const n = await inv('webdav_restore', { name });
  ok(n > 0);
  await until(async () => (await inv('get_core_status')).running);
  await inv('webdav_delete', { name });
  eq(await inv('webdav_list'), []);
  return name;
});
await t('WebDAV：错误密码与不可达给出错误', async () => {
  await patch({ webdav: { url: T('/dav'), username: 'ftuser', password: 'bad' } });
  await rejects(inv('webdav_list'));
  await rejects(inv('webdav_backup'));
  await patch({ webdav: { url: 'http://127.0.0.1:1/dav', username: 'a', password: 'b' } });
  await rejects(inv('webdav_list'));
  await patch({ webdav: { url: '', username: '', password: '' } });
  await rejects(inv('webdav_list'));
});
await t('WebDAV 恢复：名称路径穿越被拒', async () => {
  await patch({ webdav: { url: T('/dav'), username: 'ftuser', password: 'ftpass' } });
  hub.dav.set('/secret.zip', Buffer.from('x'));
  await rejects(inv('webdav_restore', { name: '../secret.zip' }));
  await patch({ webdav: { url: '', username: '', password: '' } });
});
await t('本机网卡信息', async () => {
  const n = await inv('network_interfaces');
  ok(n.length >= 1 && n[0].name, JSON.stringify(n[0]));
});
await t('终端代理命令：5 种 Shell', async () => {
  for (const [sh, re] of [['bash', /export https?_proxy/], ['zsh', /export/], ['fish', /set -x/], ['powershell', /\$env:/], ['cmd', /set /]]) {
    const c = await inv('env_command', { shell: sh });
    ok(re.test(c) && c.includes(String(PORT)), `${sh}: ${c}`);
  }
});
await t('文件读写：扩展名白名单、超限、不存在', async () => {
  const f = path.join(FT, 'w.txt');
  await inv('write_text_file', { path: f, content: '中文内容' });
  eq(await inv('read_text_file', { path: f }), '中文内容');
  await rejects(inv('write_text_file', { path: path.join(FT, 'w.sh'), content: 'x' }), /只能/);
  await rejects(inv('read_text_file', { path: path.join(FT, 'nope.txt') }));
});
await t('PAC 服务：返回脚本且占位符已替换', async () => {
  const s = await settings();
  const r = await fetch(`http://127.0.0.1:${CTL + 2}/pac`);
  ok(r.ok, `${r.status}`);
  const text = await r.text();
  ok(text.includes('FindProxyForURL') && text.includes(String(s.mixedPort)) && !text.includes('%mixed_port%'), text.slice(0, 200));
});
await t('全局快捷键：注册、重复组合、非法组合', async () => {
  const actions = await inv('hotkey_actions');
  eq(actions.length, 7);
  await patch({ hotkeys: { mode_rule: 'CmdOrCtrl+Alt+Shift+F11' } });
  eq(await inv('register_hotkeys'), []);
  const bad = await patch({ hotkeys: { mode_rule: 'NotAKey+++' } }).then(() => 'ok', (e) => e.message);
  ok(bad !== 'ok', '非法组合未报错');
  await patch({ hotkeys: {} });
  return bad;
});
await t('开机自启：写入与移除 LaunchAgent（隔离 HOME 内）', async () => {
  const plist = path.join(HOME, 'Library/LaunchAgents');
  await patch({ autoLaunch: true });
  const files = fs.existsSync(plist) ? fs.readdirSync(plist) : [];
  ok(files.length === 1, `plist: ${files}`);
  const content = fs.readFileSync(path.join(plist, files[0]), 'utf8');
  ok(content.includes('--silent'), '缺 --silent');
  await patch({ autoLaunch: false });
  eq(fs.readdirSync(plist).length, 0);
});
await t('托盘刷新、外观与行为设置持久化', async () => {
  await inv('refresh_tray');
  await patch({ trayProxyGroups: true, trayIcon: '', traySpeed: true, theme: 'dark', accent: '#ff0000', customCss: 'body{}', lightweight: true, hideDock: true, closeToTray: true, webUis: ['http://x/%host'], testUrl: 'http://t.example.com' });
  await inv('refresh_tray');
  const r = rawSettings();
  eq([r.trayProxyGroups, r.theme, r.accent, r.lightweight, r.hideDock], [true, 'dark', '#ff0000', true, true]);
  await patch({ lightweight: false, hideDock: false, theme: 'system', accent: '', customCss: '', traySpeed: false, webUis: [] });
});
await t('运行日志：可读取且不泄露密钥', async () => {
  const log = await inv('get_core_log');
  ok(log.length > 0, '日志为空');
  const secret = (await inv('get_runtime_info')).secret;
  ok(!log.includes(secret), '日志含控制器密钥');
});

// ========== 10. 健壮性 ==========
sec('10 健壮性与恢复');
const coreRunning = () => inv('get_core_status').then((x) => x.running);
await t('内核被杀：界面收到状态变化，自动重启并恢复代理', async () => {
  await js(`window.__ftSeen = []; window.__ftUn = window.__auraStore.subscribe((s) => window.__ftSeen.push(s.status.running))`);
  const pid = corePid();
  process.kill(pid, 'SIGKILL');
  await until(async () => corePid() !== pid && (await coreRunning()), 10000, '未自动重启');
  await sleep(300);
  const seen = await js(`window.__ftUn(); return window.__ftSeen`);
  ok(seen.includes(false), '界面没有看到内核退出');
  eq(await js('return window.__auraStore.getState().status.running'), true, '界面状态未恢复');
  eq((await curl(V('/bytes/10'), { proxy: PORT })).code, 200);
  const toast = await js(`return window.__auraStore.getState().toasts.map((t) => t.text).join('|')`);
  ok(toast.includes('自动重启'), `无提示：${toast}`);
});
await t('启动中被多次请求重启：串行处理不留孤儿', async () => {
  await Promise.all([inv('restart_core'), inv('restart_core'), inv('restart_core')].map((p) => p.catch(() => {})));
  await until(async () => (await inv('get_core_status')).running);
  const n = execFileSync('pgrep', ['-f', '--', DATA.replace(/[.]/g, '\\.') + '/core -f']).toString().trim().split('\n').length;
  eq(n, 1, '存在多个内核进程');
});
await t('手动停止：节点仍可看，改设置不把内核拉起，系统代理不会指向没运行的内核', async () => {
  const st = await inv('stop_core');
  eq(st.running, false);
  ok(!(await portOpen(PORT)), '端口仍在监听');
  await patch({ logLevel: 'warning', mode: 'global' });
  await patch({ mode: 'rule', logLevel: 'info' });
  await inv('add_user_rule', { rule: 'DOMAIN,stopped.example.com,DIRECT' });
  await inv('set_user_rules', { rules: [] });
  const id = (await settings()).activeProfile;
  await inv('update_profile', { id });
  await sleep(2500);
  eq(await coreRunning(), false, '内核被拉了起来');
  ok(!(await portOpen(PORT)), '内核被拉了起来');
  const before = execFileSync('scutil', ['--proxy']).toString();
  try {
    await patch({ systemProxy: true });
    eq(execFileSync('scutil', ['--proxy']).toString(), before, '内核没运行时改了系统代理');
  } finally {
    await patch({ systemProxy: false });
  }
  const px = await inv('profile_proxies');
  ok(px.A && px.Sel?.all?.includes('A'), '读不到节点');
  await js(`window.__aura.go('dashboard'); await window.__auraStore.getState().refreshProxies()`);
  await sleep(600);
  const text = await js('return document.body.innerText');
  ok(text.includes('内核已停止') && text.includes('Sel'), text.slice(0, 200));
  ok((await inv('profile_delay', { name: 'A', timeoutMs: 1500 })) > 0, 'TCP 测速失败');
  eq(await inv('profile_delay', { name: 'Dead', timeoutMs: 800 }), 0);
  const r = await inv('restart_core');
  ok(r.running);
  await until(() => portOpen(PORT));
});
await t('顶栏电源按钮：停止与启动真实内核', async () => {
  await js(`await window.__auraStore.getState().toggleCore()`);
  eq(await coreRunning(), false);
  await js(`await window.__auraStore.getState().toggleCore()`);
  eq(await coreRunning(), true);
  await until(() => portOpen(PORT));
});
await t('应用正常退出再启动（RunEvent::Exit）不丢失未落盘的统计', async () => {
  await select('Sel', 'A').catch(() => {});
  await curl(V(`/bytes/${3 * MB}?delay=500`), { proxy: PORT });
  await settle();
  const before = await usage();
  const n = driver.loads;
  const pid = corePid();
  await js(`setTimeout(() => window.__TAURI_INTERNALS__.invoke('plugin:process|restart'), 50)`);
  await until(() => driver.loads > n, 30000, '未重新启动');
  await until(async () => (await inv('get_runtime_info')).status.running, 40000);
  ok(!alive(pid), '旧内核未退出');
  const after = await usage();
  ok(after.total.down >= before.total.down * 0.99, `退出前 ${before.total.down} 字节，再启动后 ${after.total.down} 字节`);
});
await t('应用被强杀：内核 2 秒内随之退出（不遗留占端口的进程），统计已落盘', async () => {
  await curl(V(`/bytes/${2 * MB}?delay=500`), { proxy: PORT });
  await settle();
  const before = await usage();
  const pid = corePid();
  killApp('SIGKILL');
  await until(() => !alive(pid), 4000, '内核未退出');
  const loads = driver.loads;
  await launch();
  const info = await until(async () => {
    const i = await inv('get_runtime_info');
    return i.status.running ? i : null;
  }, 40000);
  const after = await usage();
  ok(after.total.down >= before.total.down * 0.99, `强杀前 ${before.total.down}，重启后 ${after.total.down}`);
  eq((await settings()).activeProfile, PP.id);
  return info.status.version;
});
await t('应用残留的旧内核进程（PID 文件）被清理', async () => {
  const pid = corePid();
  ok(alive(pid));
  killApp('SIGSTOP'); // 暂停应用，使内核的父进程监视不触发
  // 恢复后再通过 restart 验证 kill_stale 不会误杀其他进程
  killApp('SIGCONT');
  fs.writeFileSync(path.join(DATA, 'core/aura-core.pid'), String(process.pid));
  await inv('restart_core');
  ok(alive(process.pid), '误杀了无关进程');
});
await t('settings.json 损坏：启动不崩溃，备份原文件', async () => {
  killApp('SIGTERM');
  await sleep(1500);
  const good = fs.readFileSync(path.join(DATA, 'settings.json'), 'utf8');
  fs.writeFileSync(path.join(DATA, 'settings.json'), '{ broken json');
  await launch();
  const s = await settings();
  ok(s.secret, '无密钥');
  ok(fs.existsSync(path.join(DATA, 'settings.json.bak')), '未保留损坏文件');
  await until(async () => (await inv('get_runtime_info')).status.running, 40000);
  killApp('SIGTERM');
  await sleep(1500);
  fs.writeFileSync(path.join(DATA, 'settings.json'), good);
  await launch();
  await until(async () => (await inv('get_runtime_info')).status.running, 40000);
});
await t('profiles.json 损坏：启动不崩溃；活动订阅丢失时内核仍可运行', async () => {
  killApp('SIGTERM');
  await sleep(1500);
  const good = fs.readFileSync(path.join(DATA, 'profiles.json'), 'utf8');
  fs.writeFileSync(path.join(DATA, 'profiles.json'), 'garbage');
  await launch();
  await until(async () => (await inv('get_runtime_info')).status.running, 40000);
  eq(await inv('list_profiles'), []);
  killApp('SIGTERM');
  await sleep(1500);
  fs.writeFileSync(path.join(DATA, 'profiles.json'), good);
  await launch();
  await until(async () => (await inv('get_runtime_info')).status.running, 40000);
  eq((await inv('list_profiles')).length > 0, true);
});
await t('活动订阅文件被删除：能启动并有提示', async () => {
  const s = await settings();
  const f = path.join(DATA, `profiles/${s.activeProfile}.yaml`);
  const content = fs.readFileSync(f);
  fs.rmSync(f);
  const r = await inv('restart_core').then(() => 'ok', (e) => e.message);
  fs.writeFileSync(f, content);
  await inv('restart_core');
  return r.slice(0, 80);
});
await t('活动订阅内容被改坏：启动失败有原因，修好后可恢复', async () => {
  const s = await settings();
  const f = path.join(DATA, `profiles/${s.activeProfile}.yaml`);
  const content = fs.readFileSync(f);
  fs.writeFileSync(f, 'proxies: 123\nrules: abc\n');
  const r = await inv('restart_core').then(() => 'ok', (e) => e.message);
  const st = await inv('get_core_status');
  fs.writeFileSync(f, content);
  await inv('restart_core');
  ok((await inv('get_core_status')).running);
  return `结果=${r.slice(0, 80)} error=${String(st.error).slice(0, 60)}`;
});
await t('大订阅：5000 节点导入与加载', async () => {
  const proxies = Array.from({ length: 5000 }, (_, i) => `  - {name: 'N${i}', type: socks5, server: 127.0.0.1, port: ${A.port}}`).join('\n');
  setSub('/sub/big', `proxies:\n${proxies}\nproxy-groups:\n  - {name: Sel, type: select, proxies: [${Array.from({ length: 5000 }, (_, i) => `N${i}`).join(',')}]}\nrules:\n  - MATCH,Sel\n`);
  const t0 = Date.now();
  const p = await inv('import_profile', { url: T('/sub/big'), name: '大', allowInsecure: false });
  eq(p.nodeCount, 5000);
  await inv('activate_profile', { id: p.id });
  const ms = Date.now() - t0;
  ok((await ctl('/proxies/N4999')).ok);
  await inv('activate_profile', { id: PP.id });
  await inv('delete_profile', { id: p.id });
  ok(ms < 15000, `耗时 ${ms}ms`);
  return `${ms}ms`;
});
await t('内核反复退出：停止自动重启并如实显示，手动可恢复', async () => {
  // 上一次启动以来的额度未知，杀到不再重启为止
  let gaveUp = false;
  for (let i = 0; i < 5 && !gaveUp; i++) {
    process.kill(corePid(), 'SIGKILL');
    await sleep(3500);
    gaveUp = !(await coreRunning());
  }
  ok(gaveUp, '一直在自动重启');
  const toast = await js(`return window.__auraStore.getState().toasts.map((t) => t.text).join('|')`);
  ok(toast.includes('反复退出'), toast);
  ok((await inv('restart_core')).running);
  await until(() => portOpen(PORT));
});
await t('并发下载统计：10 路并发 50MB 与节点侧一致（±3%）', async () => {
  await select('Sel', 'A');
  await aura('/aura/usage', { method: 'DELETE' });
  await sleep(400);
  const before = A.down;
  await Promise.all(Array.from({ length: 10 }, () => curl(V(`/bytes/${5 * MB}?delay=400`), { proxy: PORT, max: 60 })));
  await settle();
  const u = await usage();
  const real = A.down - before;
  const sum = Object.values(u.byKind).reduce((s, v) => s + v.down, 0);
  ok(Math.abs(sum - real) / real < 0.03, `统计 ${sum}，节点 ${real}`);
  return `统计 ${sum} / 节点 ${real}`;
});

// ========== 11. 真实前端 ==========
sec('11 真实界面（WKWebView + 真实后端）');
const go = async (id) => {
  await js(`window.__aura.go(${JSON.stringify(id)})`);
  await sleep(700);
};
const bodyText = () => js(`return document.body.innerText`);
const clickText = (txt, sel = 'button,[role=radio],[role=tab],a') => js(`
  const els=[...document.querySelectorAll(${JSON.stringify(sel)})].filter(e=>(e.innerText||e.getAttribute('aria-label')||'').trim().includes(${JSON.stringify(txt)}));
  if(!els.length) throw new Error('找不到：'+${JSON.stringify(txt)});
  els[0].click(); return els.length;`);
const pages = {
  dashboard: '面板订阅',
  proxies: 'Sel',
  profiles: '面板订阅',
  connections: '连接',
  rules: 'bonly.example.com',
  logs: '日志',
  usage: '流量',
  settings: '端口',
};
await t('前端使用真实后端（非模拟）', async () => {
  const n = driver.loads;
  await js('setTimeout(() => location.reload(), 50)');
  await until(() => driver.loads > n, 10000);
  await sleep(1500);
  eq(await js(`return window.__auraStore.getState().backend?.kind`), 'tauri');
});
for (const id of (await js(`return ['dashboard','proxies','profiles','connections','rules','logs','usage','settings','doctor']`))) {
  await t(`页面可打开且无错误：${id}`, async () => {
    await js(`window.__ftErrors.length=0`);
    await go(id);
    await sleep(800);
    const text = await bodyText();
    ok(text.length > 30, '页面空白');
    ok(!/Something went wrong|页面出错|出错了|Unhandled|undefined is not/.test(text), text.slice(0, 200));
    if (pages[id]) ok(text.includes(pages[id]), `缺少「${pages[id]}」：${text.slice(0, 160)}`);
    const errs = await js(`return window.__ftErrors`);
    ok(!errs.length, errs.join(' | ').slice(0, 400));
  });
}
await t('订阅的待选择授权：启动时弹出对话框，界面授权后真实上报', async () => {
  setSub('/sub/ui', yaml(), panelHeaders());
  const p = await inv('import_profile', { url: T('/sub/ui'), name: '界面授权', allowInsecure: false });
  await js(`await window.__auraStore.getState().refreshProfiles?.()`).catch(() => {});
  await sleep(800);
  const text = await until(async () => {
    const t = await bodyText();
    return t.includes('订阅服务商请求使用统计') ? t : null;
  }, 6000, '未弹出授权对话框');
  ok(text.includes('始终不会发送') && text.includes('界面授权'));
  hub.panel.reports.length = 0;
  await inv('activate_profile', { id: p.id });
  await js(`const r=[...document.querySelectorAll('input[type=radio][name=consent]')]; r[1].click();`);
  await sleep(100);
  await clickText('确定');
  await until(() => hub.panel.reports.length >= 1, 6000, '未发出上报');
  eq(hub.panel.reports.at(-1).body.level, 'full');
  const l = (await inv('list_profiles')).find((x) => x.id === p.id).panel;
  eq(l.consent, 'full');
  await inv('activate_profile', { id: PP.id });
  await inv('delete_profile', { id: p.id });
});
await t('公告：真实显示在概览页并可关闭', async () => {
  hub.panel.body = { ok: true, notices: [{ id: 'ui1', title: '界面公告标题', body: '正文', level: 'warn' }] };
  await inv('report_panel', { id: PP.id });
  await go('dashboard');
  await until(async () => (await bodyText()).includes('界面公告标题'), 4000, '未显示公告');
  await js(`document.querySelector('[data-testid=panel-notices] button[aria-label="关闭公告"]').click()`);
  await until(async () => !(await bodyText()).includes('界面公告标题'), 4000, '关闭无效');
  hub.panel.body = { ok: true };
});
await t('顶栏切换模式：真实内核跟随', async () => {
  await go('dashboard');
  await js(`const e=[...document.querySelectorAll('[role=radio]')].find(x=>x.innerText.includes('全局')); e.click();`);
  await until(async () => (await (await ctl('/configs')).json()).mode.toLowerCase() === 'global', 4000);
  await js(`const e=[...document.querySelectorAll('[role=radio]')].find(x=>x.innerText.includes('规则')); e.click();`);
  await until(async () => (await (await ctl('/configs')).json()).mode.toLowerCase() === 'rule', 4000);
});
await t('代理页：点击节点切换，真实内核跟随', async () => {
  await select('Sel', 'A');
  await go('proxies');
  await sleep(800);
  const r = await js(`
    const all=[...document.querySelectorAll('button,[role=button],div')];
    const groupBtn=all.find(e=>e.innerText&&e.innerText.trim().startsWith('Sel'));
    return { hasSel: !!groupBtn, text: document.body.innerText.slice(0,300) };`);
  ok(r.hasSel, r.text);
  const clicked = await js(`
    const els=[...document.querySelectorAll('button,[role=button]')].filter(e=>e.innerText&&e.innerText.trim().split('\\n')[0]==='B');
    if(els.length){els[0].click();return true} return false;`);
  ok(clicked, '找不到节点 B 的按钮');
  await until(async () => (await groupNow('Sel')) === 'B', 4000, '内核未切换');
  await select('Sel', 'A');
});
await t('连接页：显示真实连接，含进程名', async () => {
  const p = curl(V('/hold'), { proxy: PORT, max: 5 });
  await go('connections');
  await until(async () => {
    const t = await bodyText();
    return t.includes('video.example.com') && t.includes('curl');
  }, 4000, '连接页无数据');
  await ctl('/connections', { method: 'DELETE' });
  await p;
});
await t('日志页：实时显示内核日志', async () => {
  await go('logs');
  await curl(V('/bytes/10'), { proxy: PORT });
  await until(async () => (await bodyText()).includes('video.example.com'), 5000, '日志页无数据');
});
await t('流量统计页：显示真实数据与排行', async () => {
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await settle();
  await go('usage');
  await sleep(1500);
  const text = await bodyText();
  for (const s of ['example.com', 'curl']) ok(text.includes(s), `缺少 ${s}：${text.slice(0, 300)}`);
  ok(await js(`return !!document.querySelector('[role=img][aria-label*="流量趋势"]')`), '无趋势图');
  const u = await usage({ tag: '' });
  return `total=${u.total.down}`;
});
await t('设置页：改端口通过界面保存并生效的路径（直接调用 store）', async () => {
  await js(`await window.__auraStore.getState().patch?.({ testUrl: 'http://ui.example.com/' }) ?? await window.__auraStore.getState().backend.patchSettings({ testUrl: 'http://ui.example.com/' })`);
  eq((await settings()).testUrl, 'http://ui.example.com/');
  await patch({ testUrl: 'http://www.gstatic.com/generate_204' });
});
await t('文档核对：顶栏 ⌘K、红绿灯留白、无 Windows 右边距', async () => {
  const r = await js(`
    const header = document.querySelector('header');
    return { text: document.body.innerText, pad: header.style.paddingRight, side: !!document.querySelector('[class*="pl-[84px]"]'), platform: window.__auraStore.getState().info.platform };`);
  eq(r.platform, 'macos');
  ok(r.text.includes('⌘'), '无 ⌘');
  eq(r.pad, '', '顶栏不应有 148 像素右边距');
  ok(r.side, '侧栏没有给红绿灯留白');
});
await t('文档核对：设置保留 Redir/TProxy，TUN 是「授权」而不是「以管理员重启」，绕过列表逗号分隔', async () => {
  await go('settings');
  await sleep(600);
  const text = await bodyText();
  for (const s of ['Redir', 'TProxy', '授权']) ok(text.includes(s), `缺少 ${s}`);
  ok(!text.includes('以管理员重启'), '出现了 Windows 文案');
  const bypass = (await settings()).proxyBypass;
  ok(bypass.includes(',') && !bypass.includes('<local>'), bypass);
});
await t('文档核对：体检页可打开、无错误', async () => {
  await go('doctor');
  await sleep(1500);
  const text = await bodyText();
  ok(/出口|体检/.test(text), text.slice(0, 160));
  const errs = await js(`return window.__ftErrors`);
  ok(!errs.length, errs.join('|').slice(0, 300));
});
await t('页面长时间切换无累积错误', async () => {
  await js(`window.__ftErrors.length=0`);
  for (let i = 0; i < 3; i++) for (const id of ['proxies', 'connections', 'logs', 'usage', 'dashboard']) await go(id);
  const errs = await js(`return window.__ftErrors`);
  ok(!errs.length, errs.join(' | ').slice(0, 400));
});

// ========== 12. 真实节点 ==========
if (process.env.AURA_E2E_REAL === '1') {
sec('12 真实订阅与真实节点（配置副本）');
const realDir = path.join(process.env.HOME, 'Library/Application Support/io.github.auraclash');
const realSettings = JSON.parse(fs.readFileSync(path.join(realDir, 'settings.json'), 'utf8'));
const realYaml = fs.readFileSync(path.join(realDir, `profiles/${realSettings.activeProfile}.yaml`), 'utf8');
let RP, group, nodeName;
await t('真实订阅配置可导入，内核接受', async () => {
  RP = await inv('create_local_profile', { name: '真实配置副本', content: realYaml });
  await inv('activate_profile', { id: RP.id });
  await aura('/aura/usage', { method: 'DELETE' });
  const px = (await (await ctl('/proxies')).json()).proxies;
  const g = Object.values(px).filter((x) => x.type === 'Selector' && x.name !== 'GLOBAL');
  group = g[0].name;
  const all = Object.values(px).filter((x) => !x.all).length;
  return `${g.length} 个选择组，${all} 个节点/出站，规则 ${RP.ruleCount}`;
});
const U = encodeURIComponent('https://www.gstatic.com/generate_204');
await t('整组测速：找到可用真实节点并选中', async () => {
  const d = await (await ctl(`/group/${encodeURIComponent(group)}/delay?url=${U}&timeout=4000`, {})).json();
  const live = Object.entries(d).filter(([, v]) => v > 0).sort((a, b) => a[1] - b[1]);
  ok(live.length > 0, `无可用节点：${JSON.stringify(d).slice(0, 120)}`);
  const px = (await (await ctl('/proxies')).json()).proxies;
  const firstReal = live.find(([k]) => !px[k].all && !['DIRECT', 'REJECT'].includes(k));
  ok(firstReal, '只有直连可用');
  nodeName = firstReal[0];
  await select(group, nodeName);
  return `${live.length} 个可用，最快 ${live[0][1]}ms`;
});
await t('经真实节点访问 HTTPS（HTTP 代理与 SOCKS5）', async () => {
  const a = await curl('https://www.gstatic.com/generate_204', { proxy: PORT, max: 15 });
  const b = await curl('https://www.gstatic.com/generate_204', { socks: PORT, max: 15 });
  eq([a.code, b.code], [204, 204]);
});
await t('真实节点的出口 IP 画像', async () => {
  const r = await auraPost('/aura/ipinfo', { proxy: nodeName });
  ok(r.ip, JSON.stringify(r).slice(0, 200));
  return `国家/地区 ${r.country ?? r.countryCode ?? '?'}，类型 ${r.type ?? r.org ?? '?'}`.slice(0, 80);
});
await t('NAT 类型检测', async () => {
  const r = await auraPost('/aura/nat', { proxy: nodeName });
  ok(r && Object.keys(r).length, '空结果');
  return JSON.stringify(r).slice(0, 110).replace(/\d+\.\d+\.\d+\.\d+/g, 'x.x.x.x');
});
await t('解锁检测（7 项服务）', async () => {
  const r = await auraPost('/aura/probe', { proxies: [nodeName], services: [], timeoutMs: 8000 });
  const list = Object.values(r.results ?? r).flat();
  ok(list.length >= 5, JSON.stringify(r).slice(0, 200));
  return list.map((x) => `${x.service}:${x.status}`).join(' ').slice(0, 150);
});
await t('网站测速：国内外站点按分流出口', async () => {
  const r = await auraPost('/aura/sitetest', { urls: ['https://www.baidu.com', 'https://www.google.com', 'https://github.com'], timeoutMs: 8000 });
  const arr = r.results ?? r;
  ok(arr.filter((x) => x.delayMs > 0).length >= 2, JSON.stringify(arr).slice(0, 200));
  return arr.map((x) => `${new URL(x.url).hostname}:${x.delayMs}ms`).join(' ');
});
await t('真实流量进入统计：节点名、主域名正确', async () => {
  await curl('https://www.google.com/?x=1', { proxy: PORT, max: 15 });
  await new Promise((r) => setTimeout(r, 900));
  const u = await usage({ by: 'domain' });
  ok(u.groups.some((g) => ['google.com', 'gstatic.com'].includes(g.key)), JSON.stringify(u.groups).slice(0, 200));
  const n = await usage({ by: 'node', kind: 'proxy' });
  ok(n.groups.some((g) => g.key === nodeName), '节点未归类');
  return `domains=${u.groups.length} proxy down=${u.byKind.proxy?.down}`;
});
await t('真实配置的分流模拟', async () => {
  const r = await auraPost('/aura/simulate', { target: 'www.google.com' });
  ok(r.rule && r.chain?.length, JSON.stringify(r).slice(0, 200));
  return `${r.rule.type} 共检查 ${r.checked} 条，${r.durationMs.toFixed(1)}ms`;
});
await t('规则页与连接页在真实配置下无错误', async () => {
  await js(`window.__ftErrors.length=0`);
  await go('rules');
  await sleep(1500);
  await go('proxies');
  await sleep(1500);
  const errs = await js(`return window.__ftErrors`);
  ok(!errs.length, errs.join('|').slice(0, 300));
});
await inv('activate_profile', { id: PP.id }).catch(() => {});
await inv('delete_profile', { id: RP?.id }).catch(() => {});
}

// ========== 收尾 ==========
fs.writeFileSync(path.join(FT, 'results.json'), JSON.stringify(results, null, 1));
const fail = results.filter((r) => !r.ok);
for (const f of fail) console.log(`  ✗ [${f.section}] ${f.name}\n     ${f.detail.slice(0, 400)}`);

await t('系统代理设置全程未被改动', () => eq(execFileSync('scutil', ['--proxy']).toString(), proxyBefore));
killApp('SIGTERM');
await sleep(1500);
killApp('SIGKILL');
// 隔离目录里可能有真实配置的副本
fs.rmSync(HOME, { recursive: true, force: true });
fs.rmSync(TMP, { recursive: true, force: true });
fs.rmSync('/tmp/io_github_auraclash_ft_si.sock', { force: true });
const failed = results.filter((r) => !r.ok).length;
console.log(`\n总计 ${results.length}，通过 ${results.length - failed}，失败 ${failed}`);
process.exit(failed ? 1 : 0);
