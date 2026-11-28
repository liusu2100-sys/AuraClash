import { chromium } from 'playwright';
import { mkdirSync, writeFileSync } from 'node:fs';
const url = process.env.URL || 'http://127.0.0.1:18473/?mock';
const out = process.env.AURA_UI_OUTPUT || '/private/tmp/aura-protection-ui';
mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
const results = [];
const assert = (v, message) => { if (!v) throw new Error(message); };
try {
  for (const colorScheme of ['light', 'dark']) for (const width of [320, 390, 768, 1280]) {
    const page = await browser.newPage({ viewport: { width, height: 900 }, colorScheme });
    const errors = [];
    page.on('pageerror', e => errors.push(String(e)));
    // 模拟数据里有服务商公告，代理连上后会弹出来挡住页面：出现就关掉
    await page.addLocatorHandler(page.getByRole('button', { name: '知道了' }), async (button) => { await button.click(); });
    try {
      await page.goto(url);
      await page.waitForFunction(() => window.__auraStore?.getState().ready);
      await page.evaluate(async () => {
        const store = window.__auraStore.getState();
        await store.backend.patchSettings({ mode: 'global' });
        store.go('safety');
      });
      await page.getByRole('heading', { name: /^安全工具/ }).waitFor();
      const toggle = page.getByRole('switch', { name: 'Claude 专用线路', exact: true });
      await page.getByRole('option', { name: /US-01.*主力/ }).waitFor({ state: 'attached' });
      assert(await toggle.isDisabled(), 'first use requires privacy consent');
      assert((await page.getByRole('switch', { name: '严格防直连', exact: true }).count()) === 0, '全机保护已并入严格隔离，这里不再有严格防直连');
      await page.getByRole('checkbox', { name: '允许查询出口地区' }).check();
      await toggle.click();
      await page.getByText('专用线路已启用', { exact: true }).waitFor();
      assert(await toggle.isChecked(), 'successful enable must stay checked');
      const mode = await page.evaluate(async () => {
        const b = window.__auraStore.getState().backend;
        let refused = false;
        try { await b.patchSettings({ mode: 'direct' }); } catch { refused = true; }
        return { refused, mode: (await b.getSettings()).mode };
      });
      assert(mode.refused && mode.mode === 'rule', 'protection must reject direct mode changes');
      const layout = await page.evaluate(() => ({
        overflow: document.documentElement.scrollWidth > innerWidth,
        // 只看页面主体：顶栏铃铛上的数字角标本来就超出按钮
        buttons: [...document.querySelectorAll('main button')].filter(b => b.getBoundingClientRect().width && b.scrollWidth > b.clientWidth + 1).map(b => b.textContent),
      }));
      assert(!layout.overflow && !layout.buttons.length, JSON.stringify({ width, colorScheme, ...layout }));
      await page.screenshot({ path: out + '/enabled-' + width + '-' + colorScheme + '.png' });
      await page.getByRole('button', { name: '关闭并恢复', exact: true }).click();
      // 严格隔离那一块也写着“未开启”，只看专用线路这一块
      await page.getByRole('region', { name: 'Claude 专用线路' }).getByText('未开启', { exact: true }).waitFor();
      assert(!await toggle.isChecked(), 'restore must finish before showing disabled');
      assert(await page.evaluate(async () => (await window.__auraStore.getState().backend.getSettings()).mode) === 'global', 'previous global mode must be restored');
      await page.getByRole('combobox', { name: '核验节点' }).selectOption({ label: '🇭🇰 HK-01 IEPL [主力·1.5x]' });
      await toggle.click();
      await page.getByRole('alert').waitFor();
      assert(!await toggle.isChecked(), 'failed country check cannot enable protection');
      await page.screenshot({ path: out + '/verification-failed-' + width + '-' + colorScheme + '.png' });
      assert(!errors.length, errors.join('\n'));
      results.push({ width, colorScheme, passed: true, layout });
      console.log('PASS', width, colorScheme);
    } catch (e) {
      await page.screenshot({ path: out + '/failure-' + width + '-' + colorScheme + '.png' }).catch(() => {});
      throw e;
    } finally { await page.close(); }
  }
  writeFileSync(out + '/results.json', JSON.stringify(results, null, 2));
  console.log('Passed ' + results.length + ' isolated UI combinations: ' + out);
} finally { await browser.close(); }
