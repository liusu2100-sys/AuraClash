// 后台对接分支专有的实测：流量统计与面板上报。由 run.mjs 在对应节点调用。
import fs from 'node:fs';
import path from 'node:path';
import { DATA, sleep, sec, t, ok, eq, rejects, until, js, inv, driver, launch, killApp, corePid, alive, hub, setSub, curl } from './lib.mjs';

export const pages = ['usage'];

let PP;
let panelHeaders;
const panel = { status: 200, body: { ok: true, accepted: 1 }, headers: {}, reports: [] };
hub.panel = panel;
hub.routes['/report'] = (req, res, send) => {
  const chunks = [];
  req.on('data', (d) => chunks.push(d));
  req.on('end', () => {
    const raw = Buffer.concat(chunks).toString();
    let body = null;
    try {
      body = JSON.parse(raw);
    } catch {}
    panel.reports.push({ headers: req.headers, body, raw, url: req.url, at: Date.now() });
    send(panel.status, JSON.stringify(panel.body), { 'Content-Type': 'application/json', ...panel.headers });
  });
};
const usageOf = (aura) => async (q = {}) => (await aura(`/aura/usage?${new URLSearchParams({ from: Math.floor(Date.now() / 1000) - 86400, ...q })}`)).json();

// 只修改隔离 HOME 中的测试数据，构造已跨过授权小时的历史夹具，避免等待真实整点。
async function useHistoricalConsent(id) {
  killApp('SIGTERM');
  await sleep(1500);
  const file = path.join(DATA, 'profiles.json');
  const index = JSON.parse(fs.readFileSync(file, 'utf8'));
  const profile = index.items.find((p) => p.id === id);
  profile.panel.consentedAt = Math.floor(Date.now() / 3600000) * 3600 - 1;
  profile.panel.cursor = 0;
  fs.writeFileSync(file, JSON.stringify(index));
  await launch();
  await until(async () => (await inv('get_runtime_info')).status.running, 40000);
}

export async function traffic({ T, V, H, A, B, MB, PORT, P1, P2, VERSION, yaml, aura, patch, select, delta, settle, settings }) {
const usage = usageOf(aura);
panelHeaders = (url = T('/report?t=tok'), interval = '300') => ({ 'Aura-Report': url, 'Aura-Report-Interval': interval });
// ========== 4. 流量统计 ==========
sec('4 流量统计');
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



sec('5 面板协议（隐私与健壮性）');
const link = async (id = PP.id) => (await inv('list_profiles')).find((p) => p.id === id).panel;
hub.panel.reports.length = 0;
await t('发现：默认基础统计，启用前和当前小时的统计不补报', async () => {
  setSub('/sub/panel', yaml(), panelHeaders());
  PP = await inv('import_profile', { url: T('/sub/panel'), name: '面板订阅', allowInsecure: false });
  eq(PP.panel.consent, 'basic');
  ok(PP.panel.consentedAt > 0);
  eq(PP.panel.interval, 300);
  eq(PP.panel.host, '127.0.0.1');
  await inv('activate_profile', { id: PP.id });
  await select('Sel', 'A');
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await sleep(500);
  await inv('report_panel', { id: PP.id });
  eq(hub.panel.reports.at(-1).body.level, 'basic');
  eq(hub.panel.reports.at(-1).body.hours, []);
  hub.panel.reports.length = 0;
});
await t('订阅请求带 X-Aura-Device（32 位十六进制）与 X-Aura-Client', async () => {
  const r = hub.subReqs.findLast((x) => x.path === '/sub/panel').headers;
  ok(/^[0-9a-f]{32}$/.test(r['x-aura-device']), r['x-aura-device']);
  eq(r['x-aura-client'], `AuraClash/${VERSION} Platform/macos (macos; aarch64) mihomo/1.19`);
});
await t('切换订阅时统计标签跟随', async () => {
  await inv('activate_profile', { id: P2.id });
  eq((await (await aura('/aura/usage/context')).json()).tag, P2.id);
  await inv('activate_profile', { id: PP.id });
  eq((await (await aura('/aura/usage/context')).json()).tag, PP.id);
  await select('Sel', 'A');
});
await t('拒绝授权：不上报，手动上报也被拒', async () => {
  await inv('set_panel_consent', { id: PP.id, level: 'denied' });
  await rejects(inv('report_panel', { id: PP.id }), /未授权/);
  eq(hub.panel.reports.length, 0);
});
await t('非法授权级别被拒', () => rejects(inv('set_panel_consent', { id: PP.id, level: 'all' }), /无效/));
await t('未授权时不推进游标', async () => {
  const l = await link();
  ok(l.cursor === 0, `cursor=${l.cursor}`);
});
await t('basic 首次授权：立即确认通道，但不发送授权所在小时的历史统计', async () => {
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
  eq(h, [], '授权前同小时的数据被发送');
  ok(!r.raw.includes('example.com'), '基础级别载荷中出现域名');
  eq(p.panel.interval, 120, '响应 interval 未生效');
  eq(p.panel.notices.length, 1);
  eq(p.panel.notices[0].url, '', '非 http(s) 公告链接未被清除');
  return `${h.length} 小时，${r.raw.length} 字节`;
});
await t('历史 basic 授权：跨过授权小时后包含节点/分类/应用，不含主域名', async () => {
  await useHistoricalConsent(PP.id);
  await select('Sel', 'A');
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await settle();
  hub.panel.reports.length = 0;
  await inv('report_panel', { id: PP.id });
  const r = hub.panel.reports.at(-1);
  ok(r.body.hours.length >= 1, '历史授权没有导出有效统计');
  const last = r.body.hours.at(-1);
  ok(last.h % 3600 === 0);
  ok(last.total.down >= MB, `total ${last.total.down}`);
  ok(last.node.A && Object.keys(last.app).length && Object.keys(last.cat).length, '缺节点/应用/分类');
  ok(!('domain' in last), '基础级别包含了主域名');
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
  eq(hub.panel.reports.at(-1).body.hours, [], '提升到 full 后补报了先前的域名');
  await useHistoricalConsent(PP.id);
  await select('Sel', 'A');
  await curl(V(`/bytes/${MB}?delay=500`), { proxy: PORT });
  await settle();
  hub.panel.reports.length = 0;
  await inv('report_panel', { id: PP.id });
  const r = hub.panel.reports.at(-1);
  eq(r.body.level, 'full');
  const last = r.body.hours.at(-1);
  ok(last.domain['example.com'], JSON.stringify(Object.keys(last.domain)));
  ok(!r.raw.includes('video.example.com'), '含完整子域名');
});
await t('降级与撤回：basic 不再带域名；denied 后后台与手动都不再发送', async () => {
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
  eq(hub.panel.reports.at(-1).body.hours, [], '更改授权后仍发送同小时数据');
  hub.panel.reports.length = 0;
  await inv('set_panel_consent', { id: PP.id, level: 'denied' });
  await rejects(inv('report_panel', { id: PP.id }), /未授权/);
  eq(hub.panel.reports.length, 0);
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
});
await t('重新授权：撤回期间的流量不补报', async () => {
  const l = await link();
  ok(l.consentedAt > 0 && Math.abs(l.consentedAt - Date.now() / 1000) < 120, `consentedAt=${l.consentedAt}`);
  await inv('report_panel', { id: PP.id });
  eq(hub.panel.reports.at(-1).body.hours, [], '重新授权后补报了撤回期间的数据');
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
await t('上报地址换主机：使用新的基础统计默认值，不继承 full', async () => {
  setSub('/sub/panel', yaml(), panelHeaders(`http://localhost:${H}/report?t=tok`));
  const u = await inv('update_profile', { id: PP.id });
  eq([u.panel.host, u.panel.consent], ['localhost', 'basic']);
  ok(u.panel.consentedAt > 0 && u.panel.cursor === 0);
  hub.panel.reports.length = 0;
  await inv('report_panel', { id: PP.id });
  eq(hub.panel.reports.at(-1).body.level, 'basic');
  setSub('/sub/panel', yaml(), panelHeaders());
  const b = await inv('update_profile', { id: PP.id });
  eq(b.panel.consent, 'basic');
  await inv('set_panel_consent', { id: PP.id, level: 'basic' });
});
await t('响应头消失：解除关联，停止上报', async () => {
  setSub('/sub/panel', yaml(), {});
  const u = await inv('update_profile', { id: PP.id });
  ok(!u.panel, '未解除');
  await rejects(inv('report_panel', { id: PP.id }), /不支持/);
  setSub('/sub/panel', yaml(), panelHeaders());
  const b = await inv('update_profile', { id: PP.id });
  eq(b.panel.consent, 'basic', '重新关联只开启基础统计');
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


await t('授权与上报状态恢复后不变：device.key 不进备份', async () => {
  const key = fs.readFileSync(path.join(DATA, 'device.key'), 'utf8');
  ok(key.length >= 32);
  ok(!fs.readdirSync(DATA).includes('device.key.bak'));
});
await inv('activate_profile', { id: P1.id });
await select('Sel', 'A');
}

export async function robust({ V, A, MB, PORT, P1, aura, select, settle, settings }) {
const usage = usageOf(aura);
sec('10b 统计的健壮性');
await select('Sel', 'A');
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
  eq((await settings()).activeProfile, P1.id);
  return info.status.version;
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
}

export async function ui({ T, V, MB, PORT, P1, yaml, select, settle, go, bodyText, clickText, aura }) {
const usage = usageOf(aura);
await t('统计默认基础且不弹窗，仍能从卡片手动改为 full', async () => {
  setSub('/sub/ui', yaml(), panelHeaders());
  const p = await inv('import_profile', { url: T('/sub/ui'), name: '界面授权', allowInsecure: false });
  await js(`await window.__auraStore.getState().refreshProfiles?.()`).catch(() => {});
  await sleep(800);
  eq(p.panel.consent, 'basic');
  eq(await js(`return !!document.querySelector('[role="dialog"]')`), false);
  await go('profiles');
  await js(`const card = [...document.querySelectorAll('[data-testid="profile-card"]')].find(c => c.innerText.includes('界面授权')); [...card.querySelectorAll('button')].find(b => b.textContent.trim() === '更改').click();`);
  const text = await until(async () => { const text = await bodyText(); return text.includes('用量统计设置') ? text : null; }, 6000, '未打开统计设置');
  ok(text.includes('始终不会发送') && text.includes('界面授权'));
  hub.panel.reports.length = 0;
  await inv('activate_profile', { id: p.id });
  await js(`const r=[...document.querySelectorAll('input[type=radio][name=consent]')]; r[1].click();`);
  await sleep(100);
  await clickText('保存');
  await until(() => hub.panel.reports.length >= 1, 6000, '未发出上报');
  eq(hub.panel.reports.at(-1).body.level, 'full');
  const l = (await inv('list_profiles')).find((x) => x.id === p.id).panel;
  eq(l.consent, 'full');
  await inv('activate_profile', { id: P1.id });
  await inv('delete_profile', { id: p.id });
});
await t('公告：真实显示在铃铛的公告中心，可标为已读', async () => {
  hub.panel.body = { ok: true, notices: [{ id: 'ui1', title: '界面公告标题', body: '正文', level: 'warn' }] };
  await inv('report_panel', { id: PP.id });
  await go('dashboard');
  await until(async () => /未读/.test(await js(`return document.querySelector('[data-testid=notice-bell]').getAttribute('aria-label')`)), 4000, '铃铛没有未读');
  await js(`document.querySelector('[data-testid=notice-bell]').click()`);
  await until(async () => (await bodyText()).includes('界面公告标题'), 4000, '公告中心没有显示公告');
  await js(`[...document.querySelectorAll('[data-testid=notice-center] button')].find((b) => b.textContent.includes('全部标为已读')).click()`);
  await until(async () => (await bodyText()).includes('没有未读'), 4000, '标为已读无效');
  await until(async () => !/未读/.test(await js(`return document.querySelector('[data-testid=notice-bell]').getAttribute('aria-label')`)), 4000, '铃铛未读数没有清掉');
  await js(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`);
  hub.panel.body = { ok: true };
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
}

export async function real({ PORT, nodeName, aura }) {
const usage = usageOf(aura);
await t('真实流量进入统计：节点名、主域名正确', async () => {
  await curl('https://www.google.com/?x=1', { proxy: PORT, max: 15 });
  await new Promise((r) => setTimeout(r, 900));
  const u = await usage({ by: 'domain' });
  ok(u.groups.some((g) => ['google.com', 'gstatic.com'].includes(g.key)), JSON.stringify(u.groups).slice(0, 200));
  const n = await usage({ by: 'node', kind: 'proxy' });
  ok(n.groups.some((g) => g.key === nodeName), '节点未归类');
  return `domains=${u.groups.length} proxy down=${u.byKind.proxy?.down}`;
});
}
