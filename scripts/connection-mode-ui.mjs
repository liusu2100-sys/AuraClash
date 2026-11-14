// Targeted mock UI regression. URL can point at Vite dev or a production preview.
import { chromium } from 'playwright';
import { mkdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

const base = process.env.URL || 'http://localhost:1420/?mock';
const out = process.env.AURA_UI_OUTPUT || path.join(tmpdir(), 'auraclash-network-mode-ui');
mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
const results = [];
const errors = [];
const assert = (condition, message) => { if (!condition) throw new Error(message); };
const saved = page => page.waitForFunction(() => !window.__auraStore.getState().connectionModeBusy);
const state = page => page.evaluate(() => {
  const { settings, connection } = window.__auraStore.getState();
  return { mode: settings.connectionMode, system: settings.systemProxy, tun: settings.tunEnabled, phase: connection.phase };
});
const geometry = selector => selector.evaluate(el => {
  const box = el.getBoundingClientRect();
  const labels = [...el.querySelectorAll('label > span')];
  const luminance = value => {
    const rgb = value.match(/[\d.]+/g).slice(0, 3).map(Number).map(v => v / 255).map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
  };
  const contrast = labels.map(label => {
    const style = getComputedStyle(label);
    const pair = [luminance(style.color), luminance(style.backgroundColor)].sort((a, b) => b - a);
    return Number(((pair[0] + 0.05) / (pair[1] + 0.05)).toFixed(2));
  });
  return { x: box.x, width: box.width, viewport: innerWidth,
    height: box.height,
    pageOverflow: document.documentElement.scrollWidth > innerWidth,
    textOverflow: labels.some(label => label.scrollWidth > label.clientWidth + 1),
    outside: labels.some(label => { const r = label.getBoundingClientRect(); return r.left < box.left - 1 || r.right > box.right + 1; }),
    buttonHeights: labels.map(label => label.getBoundingClientRect().height), contrast };
});
const connectionLayout = page => page.getByTestId('proxy-connection-panel').evaluate(panel => {
  const rect = el => { const { x, y, width, height, right, bottom } = el.getBoundingClientRect(); return { x, y, width, height, right, bottom }; };
  return {
    panel: rect(panel),
    availableWidth: panel.clientWidth - parseFloat(getComputedStyle(panel).paddingLeft) - parseFloat(getComputedStyle(panel).paddingRight),
    summary: rect(panel.querySelector('[data-testid="connection-summary"]')),
    mode: rect(panel.querySelector('[data-testid="connection-mode-selector"]')),
    actions: rect(panel.querySelector('[data-testid="connection-actions"]')),
    timerOverflow: (() => { const timer = panel.querySelector('[data-testid="connection-duration"]'); return timer.scrollWidth > timer.clientWidth + 1; })(),
  };
});
const assertConnectionLayout = layout => {
  const { panel, summary, mode, actions } = layout;
  for (const box of [summary, mode, actions]) assert(box.x >= panel.x - 1 && box.right <= panel.right + 1, `connection region overflows: ${JSON.stringify(layout)}`);
  assert(!layout.timerOverflow, `timer overflows: ${JSON.stringify(layout)}`);
  if (layout.availableWidth >= 576) {
    assert(summary.right <= mode.x && mode.right <= actions.x, `desktop regions must be side by side: ${JSON.stringify(layout)}`);
    assert(Math.abs(summary.y + summary.height / 2 - mode.y - mode.height / 2) < 2 && Math.abs(mode.y + mode.height / 2 - actions.y - actions.height / 2) < 2, 'desktop regions must align vertically');
    assert(panel.height <= 192, `desktop connection area should be compact: ${panel.height}`);
  } else {
    assert(summary.right <= actions.x, 'narrow layout must keep the summary beside the power button');
    assert(mode.y >= summary.bottom && mode.x >= summary.x && mode.right <= summary.right + 1, 'narrow mode toolbar must stay directly below its summary, not become a centered full-width region');
    assert(panel.height <= 240, `narrow connection area should stay compact: ${panel.height}`);
  }
};

try {
  for (const colorScheme of ['light', 'dark']) for (const width of [320, 390, 640, 768, 1024, 1280, 1598]) {
    const page = await browser.newPage({ viewport: { width, height: 900 }, colorScheme });
    page.on('pageerror', error => errors.push(String(error)));
    try {
      await page.goto(base);
      const selector = page.getByTestId('connection-mode-selector');
      await selector.waitFor();
      const tunDescription = selector.getByText('虚拟网卡', { exact: true });
      assert(await tunDescription.isVisible(), 'TUN must have a visible virtual adapter caption');
      assert(await tunDescription.evaluate(el => getComputedStyle(el).fontSize === '10px'), 'TUN caption must remain secondary small text');
      await page.waitForTimeout(200);
      assert((await state(page)).mode === 'system', 'default mode must be system');
      await selector.getByText('TUN', { exact: true }).click();
      await saved(page);
      await page.waitForTimeout(200);
      const preferred = await state(page);
      assert(preferred.mode === 'tun' && !preferred.system && !preferred.tun && preferred.phase === 'disconnected', 'selecting TUN must not connect or take over');
      assert((await selector.getByTestId('connection-mode-state').textContent()).includes('虚拟网卡未连接'), 'preference must not be shown as active');
      const overview = await geometry(selector);
      const layout = await connectionLayout(page);
      assertConnectionLayout(layout);
      assert(!overview.pageOverflow && !overview.textOverflow && !overview.outside, `overview layout: ${JSON.stringify(overview)}`);
      assert(overview.width <= 240 && overview.height <= 64 && overview.buttonHeights.every(height => height === 24), `mode selector must stay a tiny toolbar: ${JSON.stringify(overview)}`);
      const power = await page.getByRole('button', { name: '连接代理', exact: true }).boundingBox();
      assert(power.width === 96 && power.height === 96, 'primary power button size must stay unchanged');
      assert(overview.contrast.every(value => value >= 4.5), `text contrast: ${JSON.stringify(overview.contrast)}`);
      await page.screenshot({ path: path.join(out, `overview-${width}-${colorScheme}-tun.png`) });
      await page.getByRole('button', { name: 'TUN 授权设置', exact: true }).click();
      await page.waitForFunction(() => window.__auraStore.getState().page === 'settings');
      await selector.getByRole('radio', { name: '虚拟网卡', exact: true }).waitFor();
      assert(await selector.getByRole('radio', { name: '虚拟网卡', exact: true }).isChecked(), 'settings must share saved mode');
      await page.waitForFunction(() => window.__auraStore.getState().settingsFocus === null && document.getElementById('settings-net')?.getBoundingClientRect().top < 200);
      await selector.scrollIntoViewIfNeeded();
      const settings = await geometry(selector);
      assert(!settings.pageOverflow && !settings.textOverflow && !settings.outside, `settings layout: ${JSON.stringify(settings)}`);
      await page.screenshot({ path: path.join(out, `settings-${width}-${colorScheme}.png`) });
      await selector.getByText('系统代理', { exact: true }).click();
      await saved(page);
      await page.evaluate(() => window.__aura.go('dashboard'));
      await selector.getByRole('radio', { name: '系统代理', exact: true }).waitFor();
      const system = selector.getByRole('radio', { name: '系统代理', exact: true });
      await system.focus();
      await page.keyboard.press('ArrowRight');
      await saved(page);
      assert((await state(page)).mode === 'tun', 'keyboard arrow must select TUN');
      await page.keyboard.press('ArrowLeft');
      await saved(page);
      assert((await state(page)).mode === 'system', 'keyboard arrow must restore system mode');
      await page.getByRole('button', { name: '连接代理', exact: true }).click();
      await page.getByRole('button', { name: '断开代理', exact: true }).waitFor();
      assert(await selector.getByRole('radio', { name: '虚拟网卡', exact: true }).isDisabled(), 'mode must be locked while connected');
      await page.waitForTimeout(1100);
      assert(await page.getByTestId('connection-duration').textContent() !== '00:00:00', 'connected timer must run');
      await page.getByRole('button', { name: '断开代理', exact: true }).click();
      await page.getByRole('button', { name: '连接代理', exact: true }).waitFor();
      assert(await selector.getByRole('radio', { name: '虚拟网卡', exact: true }).isEnabled(), 'mode must unlock after disconnect');
      results.push({ width, colorScheme, overview, settings, layout, passed: true });
      console.log(`PASS ${width} ${colorScheme}`);
    } catch (error) {
      await page.screenshot({ path: path.join(out, `failure-${width}-${colorScheme}.png`) }).catch(() => {});
      throw error;
    } finally { await page.close(); }
  }
  assert(!errors.length, errors.join('\n'));
  writeFileSync(path.join(out, 'results.json'), JSON.stringify(results, null, 2));
  console.log(`Passed ${results.length} viewport/theme combinations. Evidence: ${out}`);
} finally { await browser.close(); }
