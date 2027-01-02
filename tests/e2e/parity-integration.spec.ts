import { expect, test, type Page } from '@playwright/test';
import { launchLatencyApp } from './latency-helpers.js';

/** Opens a dialog or popover action by its exact title attribute. */
function byTitle(page: Page, title: string) {
  return page.locator(`button[title="${title}"]`).first();
}

/** Resets the shared Electron userData workspace so each test starts from a clean default pane. */
async function resetWorkspace(page: Page): Promise<void> {
  await page.evaluate(async () => {
    const doc = {
      version: 1,
      activeLayoutId: 'layout-default',
      layouts: [{
        id: 'layout-default', name: 'Default', kind: '1', syncCrosshair: true,
        panes: [{
          id: 'pane-1',
          symbol: { symbol: 'BTCUSDT', description: 'Bitcoin / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 },
          timeframe: { id: '1m', value: 1, unit: 'minutes' },
          chartType: 'candles', volume: true,
          priceScale: { mode: 'regular', auto: true, invert: false },
          studies: [], drawings: [],
        }],
      }],
      watchlists: [],
      preferences: { theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true },
    };
    await window.ochart.saveWorkspace(doc);
    await window.ochart.writeWorkspaceFile('appearance.json', '{}');
    await window.ochart.writeWorkspaceFile('layout-links.json', '{}');
    await window.ochart.writeWorkspaceFile('scripts/index.json', '{"version":1,"entries":[]}');
  });
  await page.reload();
  await page.waitForFunction(() => typeof window.ochartLatencyTest === 'object');
  await page.locator('.ochart-pane-canvas').first().waitFor();
}
async function drawTrendline(page: Page): Promise<void> {
  const box = await page.locator('.ochart-pane-canvas').first().boundingBox();
  expect(box).not.toBeNull();
  if (!box) return;
  await byTitle(page, 'Trend line (Alt+T)').click();
  await page.mouse.move(box.x + 120, box.y + 140);
  await page.mouse.down();
  await page.mouse.move(box.x + 240, box.y + 200, { steps: 4 });
  await page.mouse.up();
}

test('context menu, chart settings and core shortcuts are wired', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    const canvas = page.locator('.ochart-pane-canvas').first();
    const box = await canvas.boundingBox();
    expect(box).not.toBeNull();
    if (box) {
      await page.mouse.click(box.x + 120, box.y + 120, { button: 'right' });
      await expect(page.locator('.ochart-context-menu')).toBeVisible();
      await page.getByRole('menuitem', { name: 'Hollow candles' }).click();
      await expect(byTitle(page, 'Chart style')).toContainText('Hollow candles');

      await page.mouse.click(box.x + 120, box.y + 120, { button: 'right' });
      await expect(page.locator('.ochart-context-menu')).toBeVisible();
      await page.getByRole('menuitem', { name: 'Show grid' }).click();
      await expect(page.locator('.ochart-shell')).toHaveCSS('--grid-visible', '0');
    }

    await byTitle(page, 'Chart settings').click();
    await page.getByLabel('Show chart grid').check();
    await page.getByLabel('Crosshair mode').selectOption('magnet');
    await byTitle(page, 'Apply settings').click();
    await expect(page.locator('.ochart-shell')).toHaveCSS('--grid-visible', '1');
    await expect(page.locator('.ochart-shell')).toHaveCSS('--crosshair-magnet', '1');

    await page.keyboard.press('Alt+0');
    await page.keyboard.press('Control+Alt+G');
    await expect(page.locator('.ochart-shell')).toHaveCSS('--grid-visible', '0');
    await page.keyboard.press('Control+Alt+Y');
    await expect(page.locator('.ochart-shell')).toHaveCSS('--sync-crosshair', '0');
    await page.keyboard.press('Control+Alt+X');
    await expect(page.locator('.ochart-shell')).toHaveCSS('--crosshair-magnet', '0');
    await page.keyboard.press('Control+Alt+M');
    await expect(page.locator('[data-magnet-mode]').first()).toHaveAttribute('data-magnet-mode', 'weak');
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('drawing undo, magnet cycle and store-aware object actions', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    const magnet = page.locator('[data-magnet-mode]').first();
    await magnet.click();
    await expect(magnet).toHaveAttribute('data-magnet-mode', 'weak');
    await magnet.click();
    await expect(magnet).toHaveAttribute('data-magnet-mode', 'strong');

    await drawTrendline(page);
    await byTitle(page, 'Objects').click();
    await expect(page.locator('.ochart-object-row')).toHaveCount(1);

    // Store-aware lock/hide/clone/reorder and undo/redo survive through the shell.
    await byTitle(page, 'Lock drawing').first().click();
    await expect(page.locator('.ochart-object-flag').first()).toHaveText('L');
    await byTitle(page, 'Unlock drawing').first().click();
    await byTitle(page, 'Duplicate drawing').first().click();
    await expect(page.locator('.ochart-object-row')).toHaveCount(2);
    await page.keyboard.press('Control+z');
    await expect(page.locator('.ochart-object-row')).toHaveCount(1);
    await page.keyboard.press('Control+y');
    await expect(page.locator('.ochart-object-row')).toHaveCount(2);

    await byTitle(page, 'Delete drawing').first().click();
    await expect(page.locator('.ochart-object-row')).toHaveCount(1);
    await page.keyboard.press('Control+z');
    await expect(page.locator('.ochart-object-row')).toHaveCount(2);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(300);
    const saved = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(saved?.layouts[0]?.panes[0]?.drawings.length).toBe(2);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('indicator settings editor, separate oscillator pane and script reload actions', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.locator('.ochart-picker-list button', { hasText: 'Relative Strength Index' }).first().click();
    await page.getByLabel('Length').fill('7');
    await page.getByLabel('Line color', { exact: true }).fill('#ff00aa');
    await byTitle(page, 'Add selected indicator to the active chart').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(300);
    const rsiDoc = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(rsiDoc?.layouts[0]?.panes[0]?.studies[0]?.pluginId).toBe('rsi');
    expect(rsiDoc?.layouts[0]?.panes[0]?.studies[0]?.pane).toBe(1);

    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    await expect(page.locator('.ochart-object-row').first()).toContainText('rsi');
    await byTitle(page, 'Edit indicator settings').click();
    await expect(page.locator('.ochart-dialog-title')).toContainText('Relative Strength Index settings');
    await page.getByLabel('Length').fill('9');
    await byTitle(page, 'Save indicator settings').click();
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(300);
    const saved = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(saved?.layouts[0]?.panes[0]?.studies[0]?.inputs.period).toBe(9);
    expect(saved?.layouts[0]?.panes[0]?.studies[0]?.styles.line).toBe('#ff00aa');

    // Add, edit, recompile and delete a user script from the Active tab.
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Script editor', exact: true }).click();
    await page.getByLabel('Script name').fill('Integration MA');
    await page.getByLabel('Script source').fill(
      "defineStudy({ name: 'Integration MA', pane: 'overlay', inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 5 }], styles: [{ key: 'line', label: 'Color', default: '#2dd4bf' }] });\nplot('Integration MA', bars.map((b) => b.close));",
    );
    await byTitle(page, 'Compile script and add to the chart').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);

    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    await expect(page.locator('.ochart-object-row').last()).toContainText('script-javascript-');
    await byTitle(page, 'Edit source code').click();
    await expect(page.getByRole('textbox', { name: 'Script source', exact: true })).toHaveValue(/Integration MA/);
    await byTitle(page, 'Save and recompile source').click();
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    await byTitle(page, 'Delete script').click();
    await expect(page.locator('.ochart-object-row')).toHaveCount(1);
    await byTitle(page, 'Close dialog').click();

    // Structured compute errors are surfaced instead of swallowed.
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Script editor', exact: true }).click();
    await page.getByLabel('Script name').fill('Failing script');
    await page.getByLabel('Script source').fill("defineStudy({ name: 'Failing' });\nthrow new Error('boom from script');");
    await byTitle(page, 'Compile script and add to the chart').click();
    await expect(page.locator('.ochart-form-error').last()).toContainText(/boom from script|error/i);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('import/export panel, quarantine warning, alerts, replay and layout links', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await byTitle(page, 'Import / export CSV, JSON and workspace').click();
    await expect(page.locator('.ochart-menu-title').first()).toContainText('Import / export');
    await expect(page.getByRole('button', { name: 'Export bars CSV' })).toBeVisible();
    await byTitle(page, 'Close dialog').click();

    await byTitle(page, 'Alerts').click();
    const ruleId = `integration-alert-${Date.now()}`;
    await expect(page.locator('.ochart-menu-title').first()).toContainText('Alerts (bar close only)');
    await page.getByPlaceholder('Rule id').fill(ruleId);
    await page.getByPlaceholder('Price level').fill('100');
    await page.getByRole('button', { name: 'Add alert' }).click();
    await expect(page.locator('.ochart-menu-section').first()).toContainText(ruleId);
    const state = await page.evaluate(() => window.ochart.alertInvoke('alerts:state'));
    expect(JSON.stringify(state)).toContain(ruleId);
    expect(JSON.stringify(state)).toContain('BTCUSDT');
    await byTitle(page, 'Close dialog').click();

    await byTitle(page, 'Bar replay').click();
    const status = page.locator('.ochart-menu-card').filter({ hasText: 'Bar replay' }).first();
    await expect(status).toContainText(/\d+ \/ \d+ bars/);
    const initial = (await status.textContent()) ?? '';
    const total = Number(/\/ (\d+) bars/.exec(initial)?.[1] ?? '0');
    expect(total).toBeGreaterThan(0);
    await page.getByRole('button', { name: '▶' }).click();
    await expect(status).toContainText(`1 / ${total} bars`);
    await page.getByRole('button', { name: '◀' }).click();
    await expect(status).toContainText(`0 / ${total} bars`);
    await page.getByRole('button', { name: 'Jump to realtime' }).click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await expect(byTitle(page, 'Bar replay')).toHaveAttribute('aria-pressed', 'false');

    await byTitle(page, 'Favourite intervals').click();
    await expect(page.locator('.ochart-menu-title').first()).toContainText('Favourite intervals');
    await expect(byTitle(page, 'Set interval 5m')).toBeVisible();
    await page.keyboard.press('Escape');
    await byTitle(page, 'Range bars (1R–1000R)').click();
    await expect(page.locator('.ochart-menu-title').first()).toContainText('Range bars');
    await page.keyboard.press('Escape');

    await byTitle(page, 'Layouts').click();
    await byTitle(page, '4 charts · grid').click();
    await expect(page.locator('.ochart-pane-canvas')).toHaveCount(4);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(300);
    const saved = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(saved?.layouts[0]?.kind).toBe('2x2');

    // Corrupt workspace quarantine is visible in the running shell after reload.
    await page.evaluate(() => window.ochart.writeWorkspaceFile('workspace.json', '{corrupt'));
    await page.reload();
    await expect(page.locator('.ochart-quarantine-warning')).toContainText(/quarantined/i);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});