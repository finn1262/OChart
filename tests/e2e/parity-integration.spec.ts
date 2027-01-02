import { expect, test, type Page } from '@playwright/test';
import { launchLatencyApp } from './latency-helpers.js';

/** Opens a dialog or popover action by its exact title attribute. */
function byTitle(page: Page, title: string) {
  return page.locator(`button[title="${title}"]`).first();
}

/** Opens the grouped More menu and clicks the named overflow action. */
async function viaMore(page: Page, title: string): Promise<void> {
  await byTitle(page, 'More tools').click();
  await byTitle(page, title).click();
}

/** Opens the grouped More menu and returns the named row locator. */
async function moreRow(page: Page, title: string) {
  await byTitle(page, 'More tools').click();
  return byTitle(page, title);
}

/** Resets the per-launch isolated userData workspace so each test starts from a clean default pane. */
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
    for (const key of [
      'cache/binance/btcusdt/1m.json', 'cache/binance/btcusdt/5m.json',
      'cache/bybit/btcusdt/5m.json',
    ]) await window.ochart.writeWorkspaceFile(key, '{}');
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
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.drawings.length,
    ).toBe(2);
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
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies[0]?.pluginId,
    ).toBe('rsi');
    const rsiDoc = await page.evaluate(() => window.ochart.loadWorkspace());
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
    await viaMore(page, 'Import / export CSV, JSON and workspace');
    await expect(page.locator('.ochart-menu-title').first()).toContainText('Import / export');
    await expect(page.getByRole('button', { name: 'Export bars CSV' })).toBeVisible();
    await byTitle(page, 'Close dialog').click();

    await viaMore(page, 'Alerts');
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

    await viaMore(page, 'Bar replay');
    const status = page.locator('.ochart-menu-card').filter({ hasText: 'Bar replay' }).first();
    await expect(status).toContainText(/\d+ \/ \d+ bars/);
    const initial = (await status.textContent()) ?? '';
    const total = Number(/\/ (\d+) bars/.exec(initial)?.[1] ?? '0');
    expect(total).toBeGreaterThan(0);
    // #239: replay opens at the latest closed bar with the full history visible.
    await expect(status).toContainText(`${total} / ${total} bars · 100%`);
    await expect(page.locator('.ochart-status-ohlc')).toContainText('O ');
    await page.getByRole('button', { name: '◀' }).click();
    await expect(status).toContainText(`${total - 1} / ${total} bars`);
    await page.getByRole('button', { name: '▶' }).click();
    await expect(status).toContainText(`${total} / ${total} bars`);
    await page.getByRole('button', { name: 'Jump to realtime' }).click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await expect(await moreRow(page, 'Bar replay')).toHaveAttribute('aria-checked', 'false');

    await viaMore(page, 'Favourite intervals');
    await expect(page.locator('.ochart-menu-title').first()).toContainText('Favourite intervals');
    await expect(byTitle(page, 'Set interval 5m')).toBeVisible();
    await page.keyboard.press('Escape');
    await viaMore(page, 'Range bars (1R–1000R)');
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

test('quarantine warning strip is bounded, dismissible and never covers the status bar (#209)', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await page.setViewportSize({ width: 1366, height: 768 });
    // Create several quarantined corrupt files to exceed the baseline 951-character overflow.
    for (let i = 0; i < 12; i++) {
      await page.evaluate(() => window.ochart.writeWorkspaceFile('workspace.json', '{corrupt'));
      await page.reload();
      await page.locator('.ochart-pane-canvas').first().waitFor();
    }
    const warning = page.locator('.ochart-quarantine-warning');
    await expect(warning).toContainText(/quarantined/i);
    const warnBox = await warning.boundingBox();
    const statusBox = await page.locator('.ochart-status').boundingBox();
    expect(warnBox).not.toBeNull();
    expect(statusBox).not.toBeNull();
    if (warnBox && statusBox) {
      expect(warnBox.height).toBeLessThanOrEqual(40);
      expect(warnBox.y + warnBox.height).toBeLessThanOrEqual(statusBox.y + 1);
      expect(statusBox.y + statusBox.height).toBeLessThanOrEqual(769);
    }
    await warning.getByRole('button', { name: 'Dismiss' }).click();
    await expect(warning).toBeHidden();
    await expect(page.locator('.ochart-status')).toBeVisible();
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
test('replay dismissal via Escape, close button and backdrop restores live commits and OHLC', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    const liveOhlc = (await page.locator('.ochart-status-ohlc').textContent()) ?? '';
    expect(liveOhlc).toContain('O ');
    const emitForming = async (close: string, step: number): Promise<void> => {
      const bucket = Math.floor(Date.now() / 60_000) * 60_000 + step * 60_000;
      await page.evaluate(async ({ bucket, close }) => {
        await window.ochartLatencyTest!.emitMockMessage(JSON.stringify({
          e: 'kline',
          k: { t: bucket, o: close, h: close, l: close, c: close, v: '10', x: false },
        }));
      }, { bucket, close });
    };

    let expectedLiveOhlc = liveOhlc;
    const dismissals: readonly ('Escape' | 'close' | 'backdrop')[] = ['Escape', 'close', 'backdrop'];
    const closes = ['777.77', '888.88', '999.99'];
    for (let i = 0; i < dismissals.length; i++) {
      await viaMore(page, 'Bar replay');
      // #239: replay opens at the latest closed bar with full history visible, then steps back one bar.
      const openedOhlc = (await page.locator('.ochart-status-ohlc').textContent()) ?? '';
      expect(openedOhlc).toContain('O ');
      expect(openedOhlc).not.toContain('O —  H —');
      await page.getByRole('button', { name: '◀' }).click();
      const replayOhlc = (await page.locator('.ochart-status-ohlc').textContent()) ?? '';
      expect(replayOhlc).not.toBe(openedOhlc);
      expect(replayOhlc).not.toContain('O —  H —');
      await page.getByRole('button', { name: 'Play', exact: true }).click();

      const dismissal = dismissals[i];
      if (dismissal === 'Escape') await page.keyboard.press('Escape');
      else if (dismissal === 'close') await byTitle(page, 'Close dialog').click();
      else await page.locator('.ochart-dialog-backdrop').click({ position: { x: 4, y: 4 } });

      await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
      await expect(await moreRow(page, 'Bar replay')).toHaveAttribute('aria-checked', 'false');
      await expect(page.locator('.ochart-status-ohlc')).toHaveText(expectedLiveOhlc);
      const close = closes[i]!;
      await emitForming(close, i + 1);
      const formatted = Number(close).toFixed(4);
      expectedLiveOhlc = `O ${formatted}  H ${formatted}  L ${formatted}  C ${formatted} *`;
      await expect(page.locator('.ochart-status-ohlc')).toHaveText(expectedLiveOhlc);
    }
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('syncCrosshair=false and magnet off persist across reloads', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await page.keyboard.press('Control+Alt+Y');
    await expect(page.locator('.ochart-shell')).toHaveCSS('--sync-crosshair', '0');
    await page.keyboard.press('Control+s');
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.syncCrosshair,
    ).toBe(false);

    await page.reload();
    await page.waitForFunction(() => typeof window.ochartLatencyTest === 'object');
    await page.locator('.ochart-pane-canvas').first().waitFor();
    await expect(page.locator('.ochart-shell')).toHaveCSS('--sync-crosshair', '0');
    await page.keyboard.press('Control+Alt+Y');
    await expect(page.locator('.ochart-shell')).toHaveCSS('--sync-crosshair', '1');

    const magnet = page.locator('[data-magnet-mode]').first();
    await magnet.click(); // weak
    await magnet.click(); // strong
    await magnet.click(); // off
    await expect(magnet).toHaveAttribute('data-magnet-mode', 'off');
    // setMagnet writes appearance.json asynchronously; poll until the persisted file reflects the click.
    await expect.poll(async () => {
      const appearance = await page.evaluate(() => window.ochart.readWorkspaceFile('appearance.json'));
      return JSON.parse(appearance).magnetMode;
    }).toBe('off');
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(900);
    await page.reload();
    await page.waitForFunction(() => typeof window.ochartLatencyTest === 'object');
    await page.locator('.ochart-pane-canvas').first().waitFor();
    await expect(page.locator('[data-magnet-mode]').first()).toHaveAttribute('data-magnet-mode', 'off');

    const box = await page.locator('.ochart-pane-canvas').first().boundingBox();
    if (box) {
      await page.mouse.click(box.x + box.width - 10, box.y + 100, { button: 'right' });
      await expect(page.locator('[data-action="magnet-weak"]')).toHaveAttribute('aria-checked', 'true');
      await expect(page.locator('[data-action="magnet-strong"]')).not.toHaveAttribute('aria-checked', 'true');
      await page.getByRole('menuitem', { name: 'Strong magnet' }).click();
    }
    await expect(page.locator('[data-magnet-mode]').first()).toHaveAttribute('data-magnet-mode', 'strong');
    await byTitle(page, 'Chart settings').click();
    await expect(page.getByLabel('Magnet mode')).toHaveValue('strong');
    await page.getByLabel('Magnet mode').selectOption('off');
    await byTitle(page, 'Apply settings').click();
    await expect(page.locator('[data-magnet-mode]').first()).toHaveAttribute('data-magnet-mode', 'off');
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('unchanged panes do not reload or fetch on symbol/timeframe changes', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await page.addInitScript(() => {
      const probe = { fetches: 0 };
      (window as unknown as { __fetchProbe?: typeof probe }).__fetchProbe = probe;
      const original = JSON.parse;
      JSON.parse = function patched(text: string, reviver?: (this: unknown, key: string, value: unknown) => unknown): unknown {
        const value = original.call(JSON, text, reviver);
        if (Array.isArray(value) && value.length > 0 && Array.isArray(value[0])) probe.fetches++;
        else if (value && typeof value === 'object' && !Array.isArray(value)
          && Array.isArray((value as { bars?: unknown }).bars)) probe.fetches++;
        return value;
      };
    });
    await resetWorkspace(page);
    const fetches = (): Promise<number> => page.evaluate(() =>
      (window as unknown as { __fetchProbe?: { fetches: number } }).__fetchProbe?.fetches ?? -1);
    const resetFetches = (): Promise<void> => page.evaluate(() => {
      const probe = (window as unknown as { __fetchProbe?: { fetches: number } }).__fetchProbe;
      if (probe) probe.fetches = 0;
    });

    await byTitle(page, 'Layouts').click();
    await byTitle(page, '4 charts · grid').click();
    await expect(page.locator('.ochart-pane-canvas')).toHaveCount(4);
    await page.waitForFunction(() =>
      ((window as unknown as { __fetchProbe?: { fetches: number } }).__fetchProbe?.fetches ?? 0) >= 4);
    await resetFetches();

    // Selecting the identical venue+symbol on pane 0 must not reload any pane.
    await page.keyboard.press('Control+k');
    await page.getByLabel('Symbol search').fill('BTCUSDT');
    await page.getByRole('option', { name: /BTCUSDT.*BINANCE/ }).first().click();
    await page.waitForTimeout(400);
    expect(await fetches()).toBe(0);

    // With linking off, only the source pane reloads; other BTCUSDT@BINANCE panes stay untouched.
    await byTitle(page, 'Change interval').click();
    await byTitle(page, 'Set interval 5m').click();
    await page.waitForTimeout(400);
    expect(await fetches()).toBe(1);

    await resetFetches();
    // Same symbol at a different venue is a different identity: only pane 0 reloads.
    await page.keyboard.press('Control+k');
    await page.getByLabel('Symbol search').fill('BTCUSDT');
    await page.getByRole('option', { name: /BTCUSDT.*BYBIT/ }).first().click();
    await page.waitForTimeout(400);
    // Bybit's mock response is not a kline array, so the Binance kline probe stays 0;
    // the Bybit cache proves only the source pane loaded the new venue.
    expect(await fetches()).toBe(0);
    const bybitCache = await page.evaluate(() =>
      window.ochart.readWorkspaceFile('cache/bybit/btcusdt/5m.json').then(() => true, () => false));
    expect(bybitCache).toBe(true);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('script source edit and deletion update every pane referencing the script', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await byTitle(page, 'Layouts').click();
    await byTitle(page, '2 charts · vertical').click();
    await expect(page.locator('.ochart-pane-canvas')).toHaveCount(2);

    const sourceV1 = "defineStudy({ name: 'Shared MA', pane: 'overlay', inputs: [], styles: [{ key: 'line', label: 'Color', default: '#2dd4bf' }] });\nplot('Shared MA', bars.map((b) => b.close));";
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Script editor', exact: true }).click();
    await page.getByLabel('Script name').fill('Shared MA');
    await page.getByLabel('Script source').fill(sourceV1);
    await byTitle(page, 'Compile script and add to the chart').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(900);
    const firstId = (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies[0]?.pluginId ?? '';
    expect(firstId).toMatch(/^script-javascript-/);

    // Add the same compiled script to pane 1.
    await page.locator('.ochart-pane-canvas').nth(1).click();
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByLabel('Filter indicators').fill('Shared MA');
    await page.locator('.ochart-picker-list button', { hasText: 'Shared MA' }).first().click();
    await byTitle(page, 'Add selected indicator to the active chart').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(900);
    const twoPanes = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(twoPanes?.layouts[0]?.panes[1]?.studies[0]?.pluginId).toBe(firstId);

    // Edit source from pane 0; pane 1 must switch to the new ID with no dangling old ID.
    await page.locator('.ochart-pane-canvas').first().click();
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    await byTitle(page, 'Edit source code').click();
    await page.getByRole('textbox', { name: 'Script source', exact: true }).fill(`${sourceV1}\n// v2`);
    await byTitle(page, 'Save and recompile source').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(900);
    const edited = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(edited?.layouts[0]?.panes[0]?.studies[0]?.pluginId).not.toBe(firstId);
    expect(edited?.layouts[0]?.panes[1]?.studies[0]?.pluginId).toBe(edited?.layouts[0]?.panes[0]?.studies[0]?.pluginId);

    // Delete from pane 0; both panes must lose the study.
    await byTitle(page, 'Indicators and scripts (/)').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    await byTitle(page, 'Delete script').click();
    await byTitle(page, 'Close dialog').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(900);
    const deleted = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(deleted?.layouts[0]?.panes[0]?.studies).toEqual([]);
    expect(deleted?.layouts[0]?.panes[1]?.studies).toEqual([]);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
test('collapsible side and bottom panels persist and keep canvases valid (#211)', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await expect(page.locator('.ochart-right-panel')).toBeVisible();
    await expect(page.locator('.ochart-bottom-panel')).toBeHidden();
    await byTitle(page, 'Toggle bottom panel (Alt+2)').click();
    await expect(page.locator('.ochart-bottom-panel')).toBeVisible();
    await byTitle(page, 'Toggle right panel (Alt+1)').click();
    await expect(page.locator('.ochart-right-panel')).toBeHidden();
    const canvasBox = await page.locator('.ochart-pane-canvas').first().boundingBox();
    expect(canvasBox?.width ?? 0).toBeGreaterThan(300);
    expect(canvasBox?.height ?? 0).toBeGreaterThan(200);
    await page.locator('button[title="Activity log"]').click();
    await expect(page.locator('.ochart-bottom-content')).toContainText(/No activity|quarantined|workspace/i);
    // Resize the bottom panel by dragging its separator, then verify height persists.
    const resizer = page.locator('.ochart-bottom-resizer');
    const resizerBox = await resizer.boundingBox();
    expect(resizerBox).not.toBeNull();
    if (resizerBox) {
      await page.mouse.move(resizerBox.x + resizerBox.width / 2, resizerBox.y + resizerBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(resizerBox.x + resizerBox.width / 2, resizerBox.y - 60, { steps: 5 });
      await page.mouse.up();
    }
    const draggedHeight = await page.locator('.ochart-bottom-panel').evaluate((e) => e.getBoundingClientRect().height);
    expect(draggedHeight).toBeGreaterThan(200);
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.preferences.bottomPanelHeight,
    ).toBe(Math.round(draggedHeight));
    const saved = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(saved?.preferences.showRightPanel).toBe(false);
    expect(saved?.preferences.showBottomPanel).toBe(true);
    await page.reload();
    await expect.poll(async () =>
      page.locator('.ochart-bottom-panel').evaluate((e) => e.getBoundingClientRect().height),
    ).toBe(Math.round(draggedHeight));
    await expect(page.locator('.ochart-right-panel')).toBeHidden();
    await expect(page.locator('.ochart-bottom-panel')).toBeVisible();
    for (const [width, height] of [[1366, 768], [1920, 1080], [2560, 1440]] as const) {
      await page.setViewportSize({ width, height });
      await page.waitForTimeout(150);
      const geom = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        clientWidth: document.documentElement.clientWidth,
        status: document.querySelector('.ochart-status')?.getBoundingClientRect().toJSON(),
        canvas: document.querySelector('.ochart-pane-canvas')?.getBoundingClientRect().toJSON(),
      }));
      expect(geom.scrollWidth).toBeLessThanOrEqual(geom.clientWidth + 1);
      expect(geom.status?.bottom ?? 0).toBeLessThanOrEqual(height + 1);
      expect(geom.canvas?.width ?? 0).toBeGreaterThan(300);
      expect(geom.canvas?.height ?? 0).toBeGreaterThan(150);
    }
    await page.keyboard.press('Alt+1');
    await page.keyboard.press('Alt+2');
    await expect(page.locator('.ochart-right-panel')).toBeVisible();
    await expect(page.locator('.ochart-bottom-panel')).toBeHidden();
    await page.keyboard.press('Alt+2');
    await expect(page.locator('.ochart-bottom-panel')).toBeVisible();
    const expanded = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
      canvas: document.querySelector('.ochart-pane-canvas')?.getBoundingClientRect().toJSON(),
    }));
    expect(expanded.scrollWidth).toBeLessThanOrEqual(expanded.clientWidth + 1);
    expect(expanded.canvas?.width ?? 0).toBeGreaterThan(300);
    expect(expanded.canvas?.height ?? 0).toBeGreaterThan(150);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('canvas hit-testing opens drawing and study context menus (#213)', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    const canvas = page.locator('.ochart-pane-canvas').first();
    const box = await canvas.boundingBox();
    expect(box).not.toBeNull();
    if (!box) return;

    await drawTrendline(page);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(250);
    await page.mouse.click(box.x + 180, box.y + 170, { button: 'right' });
    const menu = page.locator('.ochart-context-menu');
    await expect(menu).toBeVisible();
    await expect(menu).toContainText('Drawing');
    await expect(menu.getByRole('menuitem', { name: 'Lock' })).toBeVisible();
    await menu.getByRole('menuitem', { name: 'Lock' }).click();
    await page.mouse.click(box.x + 180, box.y + 170, { button: 'right' });
    await expect(menu.getByRole('menuitem', { name: 'Unlock' })).toBeVisible();
    await menu.getByRole('menuitem', { name: 'Unlock' }).click();
    await page.mouse.click(box.x + 180, box.y + 170, { button: 'right' });
    await menu.getByRole('menuitem', { name: 'Delete' }).click();
    await page.keyboard.press('Control+s');
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.drawings,
    ).toEqual([]);

    await page.locator('button[title="Indicators and scripts (/)"]').click();
    await page.getByRole('button', { name: 'RSI', exact: false }).first().click();
    await page.locator('button[title="Add selected indicator to the active chart"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await page.mouse.click(box.x + 180, box.y + Math.round(box.height * 0.68), { button: 'right' });
    await expect(menu).toBeVisible();
    await expect(menu).toContainText('Edit indicator…');
    await expect(menu.getByRole('menuitem', { name: 'Remove indicator' })).toBeVisible();
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('live range-bar presets select and persist trade-derived range timeframes (#212)', async () => {
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await resetWorkspace(page);
    await byTitle(page, 'More tools').click();
    await byTitle(page, 'Range bars (1R–1000R)').click();
    const menu = page.locator('.ochart-menu-card');
    await expect(menu).toContainText('Range bars (1R–1000R)');
    await expect(menu).not.toContainText('not wired to live feeds');
    await byTitle(page, 'Range 5R').click();
    await expect(page.locator('.ochart-pane-title').first()).toContainText('5R');
    await page.waitForTimeout(450);
    await page.keyboard.press('Control+s');
    await page.waitForTimeout(400);
    const saved = await page.evaluate(() => window.ochart.loadWorkspace());
    expect(saved?.layouts[0]?.panes[0]?.timeframe).toMatchObject({ id: '5R', value: 5, unit: 'ranges' });
    await page.reload();
    await expect(page.locator('.ochart-pane-title').first()).toContainText('5R');
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
