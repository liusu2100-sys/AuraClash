import { chromium } from 'playwright';
import { mkdirSync, writeFileSync } from 'node:fs';
const base = process.env.URL || 'http://127.0.0.1:18473/?mock';
const out = process.env.AURA_UI_OUTPUT || '/private/tmp/aura-strict-ui';
mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
const results = [];
const assert = (v, message) => { if (!v) throw new Error(message); };
try {
  for (const colorScheme of ['light', 'dark']) for (const width of [320, 390, 768, 1280]) {
    const page = await browser.newPage({ viewport: { width, height: 1000 }, colorScheme });
    const errors = [];
    page.on('pageerror', e => errors.push(String(e)));
    try {
      await page.goto(base);
      await page.waitForFunction(() => window.__auraStore?.getState().ready);
      await page.evaluate(async () => {
        const s = window.__auraStore.getState();
        await s.backend.patchSettings({ connectionMode: 'tun' });
        s.go('safety');
      });
      await page.getByRole('heading', { name: /^安全工具/ }).waitFor();
      await page.getByRole('option', { name: /US-01.*主力/ }).waitFor({ state: 'attached' });
      await page.getByRole('checkbox', { name: '允许查询出口地区' }).check();
      await page.getByRole('switch', { name: 'Claude 专用线路', exact: true }).click();
      await page.getByText('专用线路已启用', { exact: true }).waitFor();
      await page.getByRole('button', { name: '安装系统助手', exact: true }).click();
      await page.getByText('服务就绪', { exact: true }).waitFor();
      const strict = page.getByRole('switch', { name: '严格防直连', exact: true });
      assert(await strict.isDisabled(), 'global scope requires explicit confirmation');
      await page.getByRole('checkbox', { name: '确认全机公网保护' }).check();
      await strict.click();
      await page.getByText('系统阻断已核验', { exact: true }).waitFor();
      assert(await page.getByRole('button', { name: '卸载助手', exact: true }).isDisabled(), 'cannot uninstall an active guard');
      const live = await page.evaluate(async () => {
        const b = window.__auraStore.getState().backend;
        return { protection: await b.protectionStatus(), guard: await b.guardServiceStatus() };
      });
      assert(live.protection.strictEnabled && live.protection.systemGuardVerified && live.guard.armed, 'strict state must agree with the helper');
      assert(!await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), 'page must not overflow');
      await page.getByRole('heading', { name: '严格防直连' }).scrollIntoViewIfNeeded();
      await page.screenshot({ path: out + '/strict-' + width + '-' + colorScheme + '.png' });
      await strict.click();
      await page.waitForFunction(async () => !(await window.__auraStore.getState().backend.protectionStatus()).strictEnabled);
      assert(await page.getByRole('switch', { name: 'Claude 专用线路', exact: true }).isChecked(), 'strict-only restore must preserve routing');
      await page.getByRole('checkbox', { name: '确认全机公网保护' }).check();
      await strict.click();
      await page.getByText('系统阻断已核验', { exact: true }).waitFor();
      await page.getByRole('button', { name: '关闭并恢复', exact: true }).click();
      await page.getByText('未开启', { exact: true }).waitFor();
      const ended = await page.evaluate(async () => {
        const b = window.__auraStore.getState().backend;
        return { protection: await b.protectionStatus(), guard: await b.guardServiceStatus() };
      });
      assert(!ended.protection.enabled && !ended.protection.strictEnabled && !ended.guard.armed, 'master restore must also release the system guard');
      await page.getByRole('switch', { name: 'Claude 专用线路', exact: true }).click();
      await page.getByText('专用线路已启用', { exact: true }).waitFor();
      await strict.click();
      await page.getByText('系统阻断已核验', { exact: true }).waitFor();
      await page.getByRole('button', { name: '紧急恢复网络', exact: true }).click();
      await page.getByText('未开启', { exact: true }).waitFor();
      const recovered = await page.evaluate(async () => {
        const b = window.__auraStore.getState().backend;
        return { protection: await b.protectionStatus(), guard: await b.guardServiceStatus(), connection: await b.connectionStatus() };
      });
      assert(!recovered.protection.enabled && !recovered.protection.strictEnabled && !recovered.guard.armed, 'emergency recovery must also restore runtime routing');
      assert(recovered.connection.phase === 'disconnected', 'emergency recovery must disconnect the connection owned by protection');
      assert(!errors.length, errors.join('\n'));
      results.push({ width, colorScheme, passed: true });
      console.log('PASS', width, colorScheme);
    } catch (e) {
      await page.screenshot({ path: out + '/failure-' + width + '-' + colorScheme + '.png' }).catch(() => {});
      throw e;
    } finally { await page.close(); }
  }
  writeFileSync(out + '/results.json', JSON.stringify(results, null, 2));
  console.log('Passed ' + results.length + ' simulated strict-mode combinations: ' + out);
} finally { await browser.close(); }
