// 界面端到端测试（模拟数据模式）：逐项操作与 Clash Verge Rev 对齐的功能，断言结果并收集页面错误
// 用法：先 npm run dev，再 node scripts/ui-e2e.mjs
import { mkdirSync } from 'node:fs';
import { chromium } from 'playwright';

const base = process.env.URL || 'http://localhost:1420/?mock';
const browser = await chromium.launch();
const page = await (await browser.newContext({ viewport: { width: 1360, height: 900 } })).newPage();
const errors = [];
page.on('pageerror', (e) => errors.push(String(e)));
page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
// 客户端不应为了显示图标向公网发请求
page.on('request', (r) => /iconify|simplesvg|unisvg/.test(new URL(r.url()).hostname) && errors.push(`公网图标请求：${r.url()}`));

let passed = 0;
const failed = [];
async function step(name, fn) {
  try {
    await fn();
    passed++;
    console.log(`✓ ${name}`);
  } catch (e) {
    failed.push(name);
    console.log(`✗ ${name}\n    ${String(e).split('\n')[0]}`);
    // 失败现场留给 CI 上传
    mkdirSync('ui-e2e-failures', { recursive: true });
    await page.screenshot({ path: `ui-e2e-failures/${failed.length}.png` }).catch(() => {});
    await page.keyboard.press('Escape').catch(() => {});
  }
}
const go = async (id) => {
  await page.evaluate((p) => window.__aura.go(p), id);
  await page.waitForTimeout(500);
};
const text = (t, opts) => page.getByText(t, opts);
const btn = (name) => page.getByRole('button', { name, exact: false });
const toast = async (t) => text(t).first().waitFor({ timeout: 4000 });

await page.goto(base);
await page.waitForTimeout(2000);

// 公告弹窗放在最前：后面的步骤失败时会按 Esc，会把刚弹出的公告当成已读关掉
await step('公告：要求弹窗的公告弹一次，点“知道了”后不再弹', async () => {
  const popup = page.getByTestId('notice-popup');
  await popup.waitFor({ timeout: 8000 });
  await text('本周六凌晨香港节点维护').waitFor();
  await page.getByTestId('notice-popup-ack').click();
  await popup.waitFor({ state: 'detached', timeout: 3000 });
  await page.waitForTimeout(3500);
  if (await popup.count()) throw new Error('已读的公告又弹出来了');
});
// 启动时不再弹上报授权说明：授权改在「流量统计」页和订阅卡片里做，见后面的「授权上报」「改为拒绝上报」
await step('公告：铃铛显示未读数，公告中心能看到服务商公告并全部标为已读', async () => {
  const bell = page.getByTestId('notice-bell');
  if (!/未读/.test((await bell.getAttribute('aria-label')) ?? '')) throw new Error('铃铛没有未读数');
  await bell.click();
  const center = page.getByTestId('notice-center');
  await center.getByText('十一月线路维护').waitFor({ timeout: 3000 });
  await center.getByText('本周六凌晨香港节点维护').waitFor();
  await center.getByRole('button', { name: '全部标为已读' }).click();
  await center.getByText('没有未读').waitFor({ timeout: 3000 });
  await page.keyboard.press('Escape');
  await center.waitFor({ state: 'detached', timeout: 3000 });
});

// —— 概览 ——
await step('概览：出口卡片显示出口 IP', async () => {
  await text('103.152.220.18').first().waitFor({ timeout: 4000 });
});
await step('国旗：图标来自本地数据', async () => {
  await page.waitForFunction(() => document.querySelector('svg[viewBox="0 0 512 512"]'), null, { timeout: 4000 });
});
await step('概览：切换网络接管方式（系统代理 / 虚拟网卡）', async () => {
  const group = page.getByRole('radiogroup', { name: '网络接管方式' }).first();
  const tun = group.getByRole('radio', { name: '虚拟网卡' });
  const system = group.getByRole('radio', { name: '系统代理' });
  // 单选框本身是隐藏的，点它的标签
  await tun.check({ force: true });
  await page.waitForTimeout(400);
  if (!(await tun.isChecked())) throw new Error('没有切到虚拟网卡');
  await system.check({ force: true });
  await page.waitForTimeout(400);
  if (!(await system.isChecked())) throw new Error('没有切回系统代理');
});
await step('顶栏：切换全局/规则模式', async () => {
  await page.getByRole('radio', { name: '全局' }).first().click();
  await page.getByRole('radio', { name: '规则' }).first().click();
});
await step('命令面板：⌘K 打开并跳转页面', async () => {
  await page.keyboard.press('Meta+k');
  await page.getByPlaceholder('输入页面、操作或节点名').fill('日志');
  await page.keyboard.press('Enter');
  await page.getByPlaceholder('搜索日志').waitFor({ timeout: 3000 });
});

// —— 订阅 ——
await go('profiles');
await step('订阅：导入远程订阅（含允许无效证书开关）', async () => {
  await page.getByRole('switch', { name: '允许无效证书' }).click();
  await page.getByPlaceholder('粘贴订阅链接').fill('https://sub.test.com/api?token=1');
  await btn('导入订阅').click();
  await toast('已导入');
});
await step('订阅：订阅选项（更新间隔/方式/UA/无效证书）', async () => {
  await page.getByRole('button', { name: '订阅选项' }).nth(1).click();
  await page.getByRole('dialog').getByRole('combobox').first().selectOption('360');
  await page.getByRole('dialog').getByRole('combobox').nth(1).selectOption('proxy');
  await page.getByRole('dialog').getByPlaceholder('clash.meta').fill('clash-verge/v2');
  await page.getByRole('dialog').getByRole('button', { name: '保存' }).click();
  await toast('订阅选项已保存');
  await text('每 6 小时').first().waitFor({ timeout: 2000 });
});
await step('订阅：订阅扩展（YAML 合并）保存并热重载', async () => {
  await page.getByRole('button', { name: '扩展配置与脚本' }).first().click();
  await text('扩展配置 YAML').waitFor();
  await page.getByRole('dialog').getByRole('button', { name: '校验并保存' }).click();
  await toast('已保存并热重载');
  await page.keyboard.press('Escape');
});
await step('订阅：扩展脚本校验失败时给出错误且不保存', async () => {
  await page.getByRole('button', { name: '扩展配置与脚本' }).first().click();
  await page.getByRole('radio', { name: '扩展脚本 JS' }).click();
  await page.waitForTimeout(400);
  await page.locator('.cm-content').click();
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.type('var x = 1;');
  await page.getByRole('dialog').getByRole('button', { name: '校验并保存' }).click();
  await text('没有定义 main').first().waitFor({ timeout: 3000 });
  await page.keyboard.press('Escape');
});
await step('订阅：全局扩展、运行时配置、扩展日志', async () => {
  await btn('全局扩展').click();
  await text('全局扩展（作用于所有订阅）').waitFor();
  await page.keyboard.press('Escape');
  await btn('运行时配置').click();
  await text('内核实际使用的配置').waitFor();
  await page.keyboard.press('Escape');
  await btn('扩展日志').click();
  await text('mixed-port 由应用设置接管').waitFor();
  await page.keyboard.press('Escape');
});
await step('订阅：二维码分享与机场首页按钮', async () => {
  await page.getByRole('button', { name: '二维码分享' }).first().click();
  await page.getByAltText('订阅二维码').waitFor({ timeout: 4000 });
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: '打开机场首页' }).first().waitFor();
});
await step('订阅：拖拽排序', async () => {
  const cards = page.locator('[draggable="true"]');
  const before = await cards.nth(0).innerText();
  await cards.nth(2).dragTo(cards.nth(0));
  await page.waitForTimeout(400);
  const after = await cards.nth(0).innerText();
  if (before === after) throw new Error('顺序未改变');
});
await step('订阅：clash:// 深链接导入提示', async () => {
  await page.evaluate(() => window.__auraStore.getState().setPendingImport({ url: 'https://deep.link/sub', name: '深链测试' }));
  await text('来自 clash:// 链接「深链测试」').waitFor();
  await btn('忽略').click();
});

// —— 代理 ——
await go('proxies');
await step('代理：置顶节点', async () => {
  await page.locator('[data-node="🇹🇼 TW-01 [主力]"]').first().hover();
  await page.locator('[data-node="🇹🇼 TW-01 [主力]"] button[aria-label="置顶"]').first().click();
  await page.locator('[aria-label="取消置顶"]').first().waitFor();
});
await step('代理：定位当前节点', async () => {
  await page.getByRole('button', { name: '定位当前节点' }).click();
});
await step('代理：切换节点', async () => {
  await page.locator('[data-node="🇯🇵 JP-01 IPLC [主力·2x]"]').first().click();
  await page.waitForTimeout(500);
  await text('当前链路').first().waitFor();
});
await step('代理：代理集合（更新/健康检查）', async () => {
  await page.getByRole('radio', { name: '代理集合' }).click();
  await btn('健康检查').first().click();
  await toast('健康检查完成');
  await page.getByRole('radio', { name: /策略组/ }).click();
});
await step('代理：链式代理构建并以全局模式使用', async () => {
  await btn('链式代理').click();
  const dlg = page.getByRole('dialog');
  await dlg.getByRole('button', { name: /节点选择/ }).first().click();
  await dlg.getByRole('button', { name: /US-01 家宽/ }).first().click();
  await dlg.getByRole('button', { name: '保存并以全局模式使用' }).click();
  await toast('链路已生效');
});

// —— 连接 / 规则 / 日志 ——
await go('connections');
await step('连接：规则回溯与一键改写', async () => {
  await page.locator('.absolute.inset-x-0.grid').first().click();
  await page.getByRole('dialog').getByText('一键改写分流').waitFor();
  await btn('添加到「我的规则」并立即生效').click();
  await toast('规则已置顶');
});
await go('rules');
await step('规则：分流模拟', async () => {
  await page.getByRole('button', { name: '模拟', exact: true }).click();
  await text('最终出口').first().waitFor();
});
await step('规则：规则集合更新', async () => {
  await btn('全部更新').click();
  await toast('已更新 2 个规则集合');
});
await go('logs');
await step('日志：导出', async () => {
  const dl = page.waitForEvent('download', { timeout: 4000 });
  await btn('导出').click();
  await dl;
});

// —— 体检 ——
await go('doctor');
await step('体检：网站测速', async () => {
  await btn('全部测速').click();
  await text(/经 .* · HTTP 200/).first().waitFor({ timeout: 4000 });
});
await step('体检：添加自定义测速网站', async () => {
  await page.getByPlaceholder('https://example.com').fill('https://www.wikipedia.org');
  await page.getByRole('button', { name: '添加' }).last().click();
  await text('www.wikipedia.org').first().waitFor();
});

// —— 设置 ——
await go('settings');
await step('设置：独立端口 SOCKS/HTTP', async () => {
  const socks = page.locator('label:has-text("SOCKS") input');
  await socks.fill('7891');
  await socks.press('Enter');
  await page.waitForTimeout(300);
});
await step('设置：TUN 高级设置（MTU/排除路由）', async () => {
  await page.getByRole('button', { name: 'TUN 高级设置' }).click();
  await page.getByRole('dialog').locator('input[type=number]').fill('1400');
  await page.getByRole('dialog').getByRole('button', { name: '保存并应用' }).click();
});
await step('设置：DNS 覆写', async () => {
  await page.getByRole('button', { name: '配置' }).click();
  await page.getByRole('dialog').getByRole('switch').first().click();
  await page.getByRole('dialog').getByRole('button', { name: '保存并应用' }).click();
  await text('已启用').first().waitFor();
});
await step('设置：PAC 脚本编辑与开关', async () => {
  await btn('编辑脚本').click();
  await text('%proxy_host%').first().waitFor();
  await page.getByRole('dialog').getByRole('button', { name: '保存' }).click();
});
await step('设置：本机网卡', async () => {
  await btn('本机网卡').click();
  await text('192.168.1.23').waitFor();
  await page.keyboard.press('Escape');
});
await step('设置：强调色与自定义 CSS', async () => {
  await page.getByRole('button', { name: '#14b8a6' }).click();
  await page.waitForTimeout(200);
  const accent = await page.evaluate(() => document.documentElement.style.getPropertyValue('--accent'));
  if (accent !== '#14b8a6') throw new Error(`强调色未生效：${accent}`);
  await page.getByRole('button', { name: '默认' }).first().click();
});
await step('设置：快捷键录制', async () => {
  await page.getByRole('button', { name: '未设置' }).first().click();
  await page.keyboard.press('Meta+Shift+KeyP');
  await text(/⌘⇧P|Ctrl\+Shift\+P/).first().waitFor({ timeout: 2000 });
});
await step('设置：外部面板添加', async () => {
  await page.getByPlaceholder(/hostname=%host/).fill('https://example.com/ui?h=%host&p=%port&s=%secret');
  await page.locator('#settings-webui').getByRole('button', { name: '添加' }).click();
  await text('https://example.com/ui?h=%host').waitFor();
});
await step('设置：WebDAV 备份', async () => {
  const url = page.getByPlaceholder('https://dav.jianguoyun.com/dav/');
  await url.fill('https://dav.example.com/dav/');
  await url.press('Enter');
  await page.waitForTimeout(300);
  await btn('立即备份').click();
  await toast('备份完成');
  await text(/office-pc/).first().waitFor({ timeout: 3000 });
});
await step('设置：复制终端代理命令', async () => {
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await btn('Bash / Zsh').click();
  await toast('已复制到剪贴板');
});
await step('设置：检查更新', async () => {
  await btn('检查更新').click();
  await toast('浏览器预览不支持在线更新');
});

// —— 流量统计与上报授权 ——
await go('usage');
await step('流量统计：汇总卡片、趋势图、热力图与排行', async () => {
  await text('经代理').first().waitFor({ timeout: 4000 });
  await page.getByRole('img', { name: '流量趋势' }).waitFor();
  await text('最活跃：').waitFor();
  for (const t of ['节点', '应用', '分类', '主域名']) await page.getByText(t, { exact: true }).first().waitFor();
});
await step('流量统计：切换时间范围与订阅筛选', async () => {
  await page.getByRole('radio', { name: '今天' }).click();
  await text('今日每小时流量').waitFor({ timeout: 3000 });
  await page.getByRole('combobox', { name: '订阅' }).selectOption('p2');
  await page.getByRole('radio', { name: '30 天' }).click();
  await text('每日流量').waitFor({ timeout: 3000 });
  await page.getByRole('combobox', { name: '订阅' }).selectOption('');
});
await step('流量统计：授权上报（基础统计）', async () => {
  await page.getByRole('button', { name: '更改授权' }).click();
  await text('用量统计设置').waitFor({ timeout: 3000 });
  await text('始终不会发送').waitFor();
  await text('允许基础统计').first().click();
  await btn('保存').click();
  await toast('已授权上报');
  await page.getByText('基础统计', { exact: true }).first().waitFor();
});
await go('profiles');
await step('订阅卡片：显示上报状态并可立即上报', async () => {
  const status = page.getByTestId('panel-status');
  await status.getByText('基础统计').waitFor({ timeout: 3000 });
  await status.getByRole('button', { name: '立即上报' }).click();
  await toast('上报成功');
});
await step('订阅卡片：改为拒绝上报', async () => {
  await page.getByTestId('panel-status').getByRole('button', { name: '更改' }).click();
  await text('不允许').first().click();
  await btn('保存').click();
  await toast('已拒绝上报');
  await page.getByTestId('panel-status').getByText('已拒绝').waitFor();
});
await go('usage');
await step('流量统计：清空本机统计', async () => {
  page.once('dialog', (d) => d.accept());
  await btn('清空').click();
  await toast('已清空流量统计');
  await text('这段时间还没有流量').waitFor({ timeout: 3000 });
});

const ignorable = errors.filter((e) => !/Failed to load resource|favicon/.test(e));
console.log(`\n通过 ${passed} 项，失败 ${failed.length} 项${failed.length ? '：' + failed.join('、') : ''}`);
if (ignorable.length) console.log('页面错误：\n' + ignorable.join('\n'));
await browser.close();
process.exit(failed.length || ignorable.length ? 1 : 0);
