// 视觉回归辅助：在模拟数据模式下截取各页面（深色/浅色、桌面/手机）
// 用法：node scripts/screenshot.mjs <输出目录> [页面...] [--light] [--mobile]
import { chromium } from 'playwright';

const [out = 'screenshots', ...rest] = process.argv.slice(2);
const pages = rest.filter((a) => !a.startsWith('--'));
const light = rest.includes('--light');
const mobile = rest.includes('--mobile');
const base = process.env.URL || 'http://localhost:1420/?mock';
const NAV = ['dashboard', 'proxies', 'profiles', 'connections', 'rules', 'doctor', 'usage', 'logs', 'settings'];

const browser = await chromium.launch();
const ctx = await browser.newContext({
  viewport: mobile ? { width: 400, height: 860 } : { width: 1360, height: 860 },
  deviceScaleFactor: 2,
  colorScheme: light ? 'light' : 'dark',
});
const page = await ctx.newPage();
const errors = [];
page.on('pageerror', (e) => errors.push(String(e)));
page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
await page.goto(base);
await page.waitForTimeout(2500);
for (const p of pages.length ? pages : NAV) {
  await page.evaluate((id) => window.__aura?.go(id), p);
  await page.waitForTimeout(1800);
  const file = `${out}/${p}${light ? '-light' : ''}${mobile ? '-mobile' : ''}.png`;
  await page.screenshot({ path: file });
  console.log('已保存', file);
}
if (errors.length) console.log('页面错误：\n' + errors.join('\n'));
await browser.close();
