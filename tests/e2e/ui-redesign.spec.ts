import { _electron as electron, expect, test, type ElectronApplication, type Page } from '@playwright/test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

/**
 * UI redesign E2E (#233, also #239 #240 #243 #247 #248).
 *
 * Every test launches the built app against its own temporary --user-data-dir and removes
 * it afterwards; the real %APPDATA%/O-Chart profile is never touched.
 */

const DEMO_SYMBOL = { symbol: 'DEMO-BTC', description: 'Synthetic BTC / USD (DEMO)', venue: 'demo', market: 'spot', tickSize: 0.01 };
const BTC_SYMBOL = { symbol: 'BTCUSDT', description: 'Bitcoin / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 };

interface AppHandle {
  readonly app: ElectronApplication;
  readonly page: Page;
  close(): Promise<void>;
}

interface LaunchOptions {
  readonly scale?: number;
  readonly latencyMock?: boolean;
}

async function launchUi(options: LaunchOptions = {}): Promise<AppHandle> {
  const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'ochart-ui-e2e-'));
  const args: string[] = [];
  if (options.scale !== undefined) args.push(`--force-device-scale-factor=${options.scale}`);
  args.push('.', '--disable-gpu', `--user-data-dir=${userData}`);
  const env = { ...process.env };
  delete env.OCHART_LATENCY_TEST;
  if (options.latencyMock) env.OCHART_LATENCY_TEST = '1';
  const app = await electron.launch({ args, env });
  const page = await app.firstWindow();
  await page.waitForLoadState('domcontentloaded');
  await page.waitForFunction(() => typeof (window as { ochart?: unknown }).ochart === 'object');
  if (options.latencyMock) {
    await page.waitForFunction(() => typeof (window as { ochartLatencyTest?: unknown }).ochartLatencyTest === 'object');
  }
  await page.locator('.ochart-pane-canvas canvas').first().waitFor();
  return {
    app,
    page,
    close: async () => {
      await app.close();
      try {
        fs.rmSync(userData, { recursive: true, force: true });
      } catch {
        // Temp cleanup is best effort.
      }
    },
  };
}

async function setSize(app: ElectronApplication, page: Page, width: number, height: number): Promise<{ w: number; h: number }> {
  await app.evaluate(({ BrowserWindow }, size) => {
    const win = BrowserWindow.getAllWindows()[0];
    win?.setContentSize(size.width, size.height);
  }, { width, height });
  await page.waitForTimeout(220);
  return page.evaluate(() => ({ w: window.innerWidth, h: window.innerHeight }));
}

interface SeedOptions {
  readonly symbol?: Record<string, unknown>;
  readonly timeframe?: { id: string; value: number; unit: string };
  readonly chartType?: string;
  readonly volume?: boolean;
  readonly withWatchlist?: boolean;
}

async function seedWorkspace(page: Page, options: SeedOptions = {}): Promise<void> {
  const symbol = options.symbol ?? DEMO_SYMBOL;
  const doc = {
    version: 1,
    activeLayoutId: 'layout-default',
    layouts: [{
      id: 'layout-default',
      name: 'Default',
      kind: '1',
      syncCrosshair: true,
      panes: [{
        id: 'pane-1',
        symbol,
        timeframe: options.timeframe ?? { id: '1m', value: 1, unit: 'minutes' },
        chartType: options.chartType ?? 'candles',
        volume: options.volume ?? true,
        priceScale: { mode: 'regular', auto: true, invert: false },
        studies: [],
        drawings: [],
      }],
    }],
    watchlists: options.withWatchlist === false ? [] : [{ id: 'watchlist-default', name: 'Watchlist', entries: [{ symbol }] }],
    preferences: {
      theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true,
      showRightPanel: true, showBottomPanel: false, bottomPanelHeight: 180,
    },
  };
  await page.evaluate(async (document) => {
    await window.ochart.saveWorkspace(document as never);
    await window.ochart.writeWorkspaceFile('appearance.json', '{}');
    await window.ochart.writeWorkspaceFile('layout-links.json', '{}');
    await window.ochart.writeWorkspaceFile('scripts/index.json', '{"version":1,"entries":[]}');
  }, doc);
  await page.reload();
  await page.waitForFunction(() => typeof (window as { ochart?: unknown }).ochart === 'object');
  await page.locator('.ochart-pane-canvas canvas').first().waitFor();
  await page.waitForTimeout(350);
}

async function readAppearance(page: Page): Promise<Record<string, unknown>> {
  return page.evaluate(async () => {
    try {
      return JSON.parse(await window.ochart.readWorkspaceFile('appearance.json')) as Record<string, unknown>;
    } catch {
      return {};
    }
  });
}

interface Geometry {
  readonly dpr: number;
  readonly innerWidth: number;
  readonly innerHeight: number;
  readonly docScrollW: number;
  readonly docClientW: number;
  readonly bodyScrollW: number;
  readonly rail: { readonly clientH: number; readonly scrollH: number; readonly clientW: number; readonly scrollW: number };
  readonly topbar: { readonly clientH: number; readonly scrollH: number; readonly clientW: number; readonly scrollW: number };
  readonly topButtonsOutOfBounds: readonly string[];
  readonly status: { readonly y: number; readonly bottom: number; readonly h: number } | null;
  readonly canvas: { readonly w: number; readonly h: number } | null;
  readonly canvasBacking: { readonly width: number; readonly height: number; readonly cssWidth: number } | null;
  readonly rightPanel: { readonly w: number; readonly h: number } | null;
  readonly bottomPanel: { readonly w: number; readonly h: number } | null;
  readonly countdown: string | null;
  readonly countdownActive: string | null;
}

async function measure(page: Page): Promise<Geometry> {
  return page.evaluate(() => {
    const box = (selector: string): { x: number; y: number; w: number; h: number; right: number; bottom: number } | null => {
      const element = document.querySelector(selector);
      if (!element) return null;
      const r = element.getBoundingClientRect();
      return { x: r.x, y: r.y, w: r.width, h: r.height, right: r.right, bottom: r.bottom };
    };
    const rail = document.querySelector<HTMLElement>('.ochart-rail')!;
    const top = document.querySelector<HTMLElement>('.ochart-topbar')!;
    const topRect = top.getBoundingClientRect();
    const buttons = [...document.querySelectorAll<HTMLElement>('.ochart-topbar button')].map((button) => {
      const r = button.getBoundingClientRect();
      return { title: button.title, x: r.x, right: r.right, w: r.width };
    });
    const canvas = document.querySelector<HTMLCanvasElement>('.ochart-pane-canvas canvas');
    const canvasRect = canvas?.getBoundingClientRect();
    const docEl = document.documentElement;
    const status = box('.ochart-status');
    const canvasBox = box('.ochart-pane-canvas');
    const rightBox = box('.ochart-right-panel');
    const bottomBox = box('.ochart-bottom-panel');
    const countdownEl = document.querySelector('.ochart-pane-countdown');
    return {
      dpr: window.devicePixelRatio,
      innerWidth: window.innerWidth,
      innerHeight: window.innerHeight,
      docScrollW: docEl.scrollWidth,
      docClientW: docEl.clientWidth,
      bodyScrollW: document.body.scrollWidth,
      rail: { clientH: rail.clientHeight, scrollH: rail.scrollHeight, clientW: rail.clientWidth, scrollW: rail.scrollWidth },
      topbar: { clientH: top.clientHeight, scrollH: top.scrollHeight, clientW: top.clientWidth, scrollW: top.scrollWidth },
      topButtonsOutOfBounds: buttons.filter((b) => b.right > topRect.right + 1 || b.x < topRect.left - 1).map((b) => b.title),
      status: status ? { y: status.y, bottom: status.bottom, h: status.h } : null,
      canvas: canvasBox ? { w: canvasBox.w, h: canvasBox.h } : null,
      canvasBacking: canvas && canvasRect
        ? { width: canvas.width, height: canvas.height, cssWidth: Number.parseFloat(canvas.style.width) || canvasRect.width }
        : null,
      rightPanel: rightBox ? { w: rightBox.w, h: rightBox.h } : null,
      bottomPanel: bottomBox ? { w: bottomBox.w, h: bottomBox.h } : null,
      countdown: countdownEl?.textContent ?? null,
      countdownActive: countdownEl?.getAttribute('data-countdown-active') ?? null,
    };
  });
}

function expectNoOverflow(geometry: Geometry, label: string): void {
  expect(geometry.docScrollW, `${label}: document horizontal overflow`).toBeLessThanOrEqual(geometry.docClientW);
  expect(geometry.bodyScrollW, `${label}: body horizontal overflow`).toBeLessThanOrEqual(geometry.docClientW);
  expect(geometry.rail.scrollH, `${label}: rail vertical scroll`).toBeLessThanOrEqual(geometry.rail.clientH);
  expect(geometry.rail.scrollW, `${label}: rail horizontal scroll`).toBeLessThanOrEqual(geometry.rail.clientW);
  expect(geometry.topbar.scrollH, `${label}: topbar vertical scroll`).toBeLessThanOrEqual(geometry.topbar.clientH);
  expect(geometry.topbar.scrollW, `${label}: topbar horizontal scroll`).toBeLessThanOrEqual(geometry.topbar.clientW);
  expect(geometry.topButtonsOutOfBounds, `${label}: topbar buttons clipped`).toEqual([]);
  expect(geometry.status, `${label}: status bar present`).not.toBeNull();
  if (geometry.status) {
    expect(geometry.status.bottom, `${label}: status bar inside viewport`).toBeLessThanOrEqual(geometry.innerHeight + 1);
    expect(geometry.status.h, `${label}: status bar height`).toBeGreaterThanOrEqual(25);
  }
  expect(geometry.canvas?.w ?? 0, `${label}: canvas width`).toBeGreaterThan(100);
  expect(geometry.canvas?.h ?? 0, `${label}: canvas height`).toBeGreaterThan(100);
}

const DEFAULT_SIZES: readonly (readonly [number, number])[] = [
  [1280, 720], [1366, 768], [1920, 1080], [2560, 1440],
];

test('rail and top bar fit without scrollbars at 1280x720, 1366x768, 1920x1080 and 2560x1440', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    for (const [width, height] of DEFAULT_SIZES) {
      const inner = await setSize(app, page, width, height);
      const label = `${width}x${height}`;
      expect(Math.abs(inner.w - width), `${label}: innerWidth ${inner.w}`).toBeLessThanOrEqual(4);
      expect(Math.abs(inner.h - height), `${label}: innerHeight ${inner.h}`).toBeLessThanOrEqual(4);
      const geometry = await measure(page);
      expectNoOverflow(geometry, label);
      expect(geometry.rightPanel?.w ?? 0, `${label}: right panel width`).toBe(268);
      expect(geometry.canvasBacking?.width ?? 0, `${label}: canvas backing store`).toBeGreaterThan(200);
    }

    // Panels toggle without breaking the layout at the smallest target size.
    await setSize(app, page, 1280, 720);
    const base = await measure(page);
    await page.locator('button[title="Toggle right panel (Alt+1)"]').click();
    await page.waitForTimeout(150);
    const noRight = await measure(page);
    expect(noRight.rightPanel?.w ?? 0).toBe(0);
    expect(noRight.canvas?.w ?? 0).toBeGreaterThan(base.canvas?.w ?? 0);
    expectNoOverflow(noRight, '1280x720 right panel hidden');
    await page.locator('button[title="Toggle right panel (Alt+1)"]').click();
    await page.waitForTimeout(150);

    await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
    await page.waitForTimeout(200);
    const withBottom = await measure(page);
    expect(withBottom.bottomPanel?.h ?? 0).toBeGreaterThan(100);
    expect(withBottom.canvas?.h ?? 0).toBeLessThan(base.canvas?.h ?? 0);
    expectNoOverflow(withBottom, '1280x720 bottom panel open');
    await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
    await page.waitForTimeout(150);
  } finally {
    await close();
  }
});

test('grouped flyout rail exposes all 24 tools, closes on Escape/outside and records most-used tools', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);
    const rail = page.locator('[aria-label="Drawing tools"]');
    await expect(rail.locator('button[title="Trend line (Alt+T)"]').first()).toBeVisible();
    await expect(rail.locator('button[title="Cursor (Alt+Q)"]').first()).toBeVisible();
    await expect(page.locator('.ochart-rail-flyout')).toHaveCount(5);
    await expect(page.locator('.ochart-rail-flyout:not([hidden])')).toHaveCount(0);

    // Every non-cursor tool lives in one of the four flyout panels; cursor is a rail button.
    const groupCounts: Record<string, number> = { trend: 8, shapes: 6, annotate: 6, forecast: 3 };
    let flyoutTools = 0;
    for (const [group, count] of Object.entries(groupCounts)) {
      await page.locator(`[data-rail-flyout="${group}"]`).click();
      const panel = page.locator(`[data-rail-flyout-panel="${group}"]`);
      await expect(panel).toBeVisible();
      await expect(panel.locator('[data-rail-flyout-item]')).toHaveCount(count);
      flyoutTools += await panel.locator('[data-rail-flyout-item]').count();
      await page.keyboard.press('Escape');
      await expect(panel).toBeHidden();
      await expect(page.locator(`[data-rail-flyout="${group}"]`)).toBeFocused();
    }
    expect(flyoutTools).toBe(23);
    const toolIds = await page.evaluate(() => {
      const ids = new Set<string>();
      document.querySelectorAll<HTMLElement>('.ochart-rail-flyout [data-rail-flyout-item]').forEach((node) => ids.add(node.dataset.railFlyoutItem ?? ''));
      const cursor = document.querySelector<HTMLElement>('.ochart-rail-single');
      if (cursor?.dataset.toolId) ids.add(cursor.dataset.toolId);
      return [...ids].sort();
    });
    expect(toolIds).toHaveLength(24);

    // Outside click closes a flyout.
    await page.locator('[data-rail-flyout="annotate"]').click();
    await expect(page.locator('[data-rail-flyout-panel="annotate"]')).toBeVisible();
    await page.mouse.click(640, 420);
    await expect(page.locator('[data-rail-flyout-panel="annotate"]')).toBeHidden();

    // Selecting Ray from the trend flyout activates it, promotes it to the group button and records usage.
    await page.locator('[data-rail-flyout="trend"]').click();
    await page.locator('[data-rail-flyout-panel="trend"] [data-rail-flyout-item="ray"]').click();
    await expect(page.locator('[data-rail-flyout-panel="trend"]')).toBeHidden();
    await expect(page.locator('[data-rail-group="trend"]')).toHaveAttribute('data-tool-id', 'ray');
    await expect(page.locator('[data-rail-group="trend"]')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('[data-rail-group="trend"]')).toHaveAttribute('title', 'Ray (Alt+J)');
    await expect.poll(async () => ((await readAppearance(page)).railUsage as Record<string, number> | undefined)?.ray ?? 0).toBeGreaterThanOrEqual(1);

    // After reload the most-used tool is still the group primary and first flyout row.
    await page.reload();
    await page.waitForFunction(() => typeof (window as { ochart?: unknown }).ochart === 'object');
    await page.locator('.ochart-pane-canvas canvas').first().waitFor();
    await expect(page.locator('[data-rail-group="trend"]')).toHaveAttribute('data-tool-id', 'ray');
    await page.locator('[data-rail-flyout="trend"]').click();
    const firstItem = page.locator('[data-rail-flyout-panel="trend"] [data-rail-flyout-item]').first();
    await expect(firstItem).toHaveAttribute('data-rail-flyout-item', 'ray');
    await page.keyboard.press('Escape');
  } finally {
    await close();
  }
});

test('pinned favourites persist across reload, cap at four, and keep the rail scroll-free', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);
    const pin = async (group: string, id: string): Promise<void> => {
      await page.locator(`[data-rail-flyout="${group}"]`).click();
      await page.locator(`[data-rail-flyout-panel="${group}"] [data-pin-id="${id}"]`).click();
      await page.keyboard.press('Escape');
    };
    await pin('trend', 'ray');
    await expect(page.locator('[data-pinned-id="tool:ray"]')).toBeVisible();
    await pin('shapes', 'fib-retracement');
    await pin('annotate', 'text');
    // Pin an action from the favourites manager flyout.
    await page.locator('[data-rail-flyout="favourites"]').click();
    await page.locator('[data-rail-flyout-panel="favourites"] [data-pin-id="action:stay"]').click();
    await page.keyboard.press('Escape');
    await expect(page.locator('.ochart-rail-pinned-btn')).toHaveCount(4);
    expect(await page.locator('.ochart-rail-pinned-btn').evaluateAll((nodes) => nodes.map((node) => (node as HTMLElement).dataset.pinnedId)))
      .toEqual(['tool:ray', 'tool:fib-retracement', 'tool:text', 'action:stay']);
    await expect.poll(async () => ((await readAppearance(page)).railFavorites as string[] | undefined)?.length ?? 0).toBe(4);

    // A fifth pin is refused with an explicit message.
    await pin('annotate', 'brush');
    await expect(page.locator('.ochart-toast')).toContainText('Favourites are full');
    await expect(page.locator('.ochart-rail-pinned-btn')).toHaveCount(4);

    // Pinned buttons fire their actions; pinned stay toggles stay-in-drawing-mode and persists.
    const stayPinned = page.locator('[data-pinned-id="action:stay"]');
    await stayPinned.click();
    await expect(stayPinned).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('[data-rail-stay="true"]')).toHaveAttribute('aria-pressed', 'true');
    await expect.poll(async () => (await readAppearance(page)).stayInDrawingMode).toBe(true);

    // Reload: pins, stay mode survive.
    await page.reload();
    await page.waitForFunction(() => typeof (window as { ochart?: unknown }).ochart === 'object');
    await page.locator('.ochart-pane-canvas canvas').first().waitFor();
    await expect(page.locator('.ochart-rail-pinned-btn')).toHaveCount(4);
    await expect(page.locator('[data-pinned-id="tool:ray"]')).toBeVisible();
    await expect(page.locator('[data-pinned-id="action:stay"]')).toHaveAttribute('aria-pressed', 'true');

    // Geometry with 4 pins: default and bottom panel open (compact rail).
    await setSize(app, page, 1280, 720);
    let geometry = await measure(page);
    expectNoOverflow(geometry, '1280x720 with 4 pinned favourites');
    await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
    await page.waitForTimeout(200);
    geometry = await measure(page);
    expectNoOverflow(geometry, '1280x720 with 4 pinned favourites and bottom panel');
    await expect(page.locator('.ochart-rail-pinned-btn')).toHaveCount(4);
    await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
    await page.waitForTimeout(150);

    // Unpin through the flyout star and verify persistence.
    await page.locator('[data-rail-flyout="trend"]').click();
    await expect(page.locator('[data-rail-flyout-panel="trend"] [data-pin-id="ray"]')).toHaveAttribute('aria-pressed', 'true');
    await page.locator('[data-rail-flyout-panel="trend"] [data-pin-id="ray"]').click();
    await page.keyboard.press('Escape');
    await expect(page.locator('.ochart-rail-pinned-btn')).toHaveCount(3);
    await expect(page.locator('[data-pinned-id="tool:ray"]')).toHaveCount(0);
    await expect.poll(async () => ((await readAppearance(page)).railFavorites as string[] | undefined)?.length ?? 0).toBe(3);
  } finally {
    await close();
  }
});

test('forming-bar countdown ticks on 1m, resets on a new bar, and is inactive for closed/tick bars', async () => {
  test.setTimeout(90_000);
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);
    const paneCountdown = page.locator('.ochart-pane-countdown');
    const statusCountdown = page.locator('.ochart-status-countdown');
    await expect(paneCountdown).toHaveAttribute('data-countdown-active', 'true', { timeout: 10_000 });
    const initial = (await paneCountdown.textContent()) ?? '';
    expect(initial).toMatch(/^0[0-5]:\d{2}$/);
    await expect(statusCountdown).toHaveText(`CLOSE ${initial}`);

    // Two samples 2.3s apart: 1m countdown must decrease (or wrap at the bar boundary).
    const first = initial;
    await page.waitForTimeout(2300);
    const second = (await paneCountdown.textContent()) ?? '';
    const seconds = (label: string): number => Number(label.slice(0, 2)) * 60 + Number(label.slice(3, 5));
    const delta = (seconds(first) - seconds(second) + 60) % 60;
    expect(delta, `countdown ${first} -> ${second}`).toBeGreaterThanOrEqual(1);
    expect(delta, `countdown ${first} -> ${second}`).toBeLessThanOrEqual(4);
    await expect(statusCountdown).toHaveText(`CLOSE ${second}`);

    // Switch to 5s: countdown resets on each new bar and never exceeds the 5s bucket.
    await page.locator('button[title="Change interval"]').click();
    await page.locator('button[title="Set interval 5s"]').click();
    await expect(page.locator('.ochart-pane-title')).toContainText('5s');
    await expect(paneCountdown).toHaveAttribute('data-countdown-active', 'true', { timeout: 10_000 });
    const samples: string[] = [];
    for (let i = 0; i < 16; i++) {
      await page.waitForTimeout(450);
      const text = (await paneCountdown.textContent()) ?? '';
      expect(text).toMatch(/^00:0[0-5]$/);
      samples.push(text);
    }
    expect(samples.some((value, index) => index > 0 && seconds(value) > seconds(samples[index - 1] ?? '00:00'))).toBe(true);

    // Switch to tick bars: no wall-clock close, so both countdowns show the inactive dash immediately.
    await page.locator('button[title="Change interval"]').click();
    await page.locator('button[title="Set interval 1T"]').click();
    await expect(page.locator('.ochart-pane-title')).toContainText('1T');
    await expect(paneCountdown).toHaveText('—', { timeout: 5000 });
    await expect(paneCountdown).toHaveAttribute('data-countdown-active', 'false');
    await expect(statusCountdown).toHaveText('CLOSE —');
    await expect(statusCountdown).toHaveAttribute('data-state', 'inactive');

    // Back to 1m: countdown resumes without waiting for a new bar.
    await page.locator('button[title="Change interval"]').click();
    await page.locator('button[title="Set interval 1m"]').click();
    await expect(page.locator('.ochart-pane-title')).toContainText('1m');
    await expect(paneCountdown).toHaveAttribute('data-countdown-active', 'true', { timeout: 10_000 });
    await expect(paneCountdown).toHaveText(/^0[0-5]:\d{2}$/);
    await expect(statusCountdown).toHaveAttribute('data-state', 'running');
  } finally {
    await close();
  }
});

test('personalization (colours, chart style, layout, pins, stay mode) is restored and Reset restores defaults', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);

    // Change colours + stay mode through the settings dialog.
    await page.locator('button[title="Chart settings"]').click();
    await expect(page.locator('.ochart-dialog')).toBeVisible();
    await page.getByLabel('Chart background').fill('#123456');
    await page.getByLabel('Rising bars').fill('#00ff88');
    await page.getByRole('checkbox', { name: 'Stay in drawing mode' }).check();
    await page.locator('button[title="Apply settings"]').click();
    await expect(page.locator('.ochart-dialog')).toHaveCount(0);
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--up').trim())).toBe('#00ff88');
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--bg').trim())).toBe('#123456');
    await expect(page.locator('[data-rail-stay="true"]')).toHaveAttribute('aria-pressed', 'true');
    await expect.poll(async () => {
      const saved = await readAppearance(page);
      return [saved.background, saved.up, saved.stayInDrawingMode];
    }).toEqual(['#123456', '#00ff88', true]);

    // Pin a favourite, switch chart style, hide volume, open bottom panel.
    await page.locator('[data-rail-flyout="favourites"]').click();
    await page.locator('[data-rail-flyout-panel="favourites"] [data-pin-id="action:stay"]').click();
    await page.keyboard.press('Escape');
    await page.locator('button[title="Chart style"]').click();
    await page.getByRole('button', { name: 'Line', exact: true }).click();
    await page.locator('button[title="Toggle volume"]').click();
    await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
    await expect.poll(async () => {
      const doc = await page.evaluate(() => window.ochart.loadWorkspace());
      const pane = doc?.layouts[0]?.panes[0];
      return [pane?.chartType, pane?.volume, doc?.preferences.showBottomPanel];
    }).toEqual(['line', false, true]);

    // Reload: appearance, pins, chart style, layout and panels all restored.
    await page.reload();
    await page.waitForFunction(() => typeof (window as { ochart?: unknown }).ochart === 'object');
    await page.locator('.ochart-pane-canvas canvas').first().waitFor();
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--up').trim())).toBe('#00ff88');
    await expect(page.locator('[data-pinned-id="action:stay"]')).toBeVisible();
    await expect(page.locator('[data-rail-stay="true"]')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('button[title="Chart style"]')).toContainText('Line');
    await expect(page.locator('button[title="Toggle volume"]')).toHaveAttribute('aria-pressed', 'false');
    await expect(page.locator('.ochart-bottom-panel')).toBeVisible();
    await page.locator('button[title="Chart settings"]').click();
    await expect(page.getByRole('checkbox', { name: 'Stay in drawing mode' })).toBeChecked();
    await page.keyboard.press('Escape');

    // Reset to defaults restores appearance, pins, stay mode, chart style and layout.
    await page.locator('button[title="Chart settings"]').click();
    await page.locator('button[title="Reset to defaults"]').click();
    await expect(page.locator('.ochart-dialog')).toHaveCount(0);
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--up').trim())).toBe('#34d399');
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--bg').trim())).toBe('#0b0f14');
    await expect(page.locator('.ochart-rail-pinned-btn')).toHaveCount(0);
    await expect(page.locator('[data-rail-stay="true"]')).toHaveAttribute('aria-pressed', 'false');
    await expect.poll(async () => {
      const saved = await readAppearance(page);
      return {
        background: saved.background, up: saved.up, stay: saved.stayInDrawingMode,
        favorites: saved.railFavorites, usage: saved.railUsage,
      };
    }).toEqual({ background: '#0b0f14', up: '#34d399', stay: false, favorites: [], usage: {} });
    await expect.poll(async () => {
      const doc = await page.evaluate(() => window.ochart.loadWorkspace());
      const pane = doc?.layouts[0]?.panes[0];
      return [doc?.layouts.length, doc?.layouts[0]?.kind, pane?.chartType, pane?.volume, doc?.preferences.showBottomPanel];
    }).toEqual([1, '1', 'candles', true, false]);
    await expect(page.locator('button[title="Chart style"]')).toContainText('Candles');
    await expect(page.locator('.ochart-bottom-panel')).toBeHidden();
  } finally {
    await close();
  }
});

test('alerts, import/export and replay dialogs fill the dialog width with no clipped fields at 1280x720', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);
    const dialogAudit = async () => page.evaluate(() => {
      const dialog = document.querySelector<HTMLElement>('.ochart-dialog')!;
      const dialogRect = dialog.getBoundingClientRect();
      const body = dialog.querySelector<HTMLElement>('.ochart-dialog-body, .ochart-feature-panel')!;
      const bodyRect = body.getBoundingClientRect();
      const controls = [...dialog.querySelectorAll<HTMLElement>('input, select, textarea, button')]
        .filter((el) => el.getBoundingClientRect().width > 0)
        .map((el) => {
          const r = el.getBoundingClientRect();
          return {
            tag: el.tagName,
            label: el.getAttribute('placeholder') ?? el.getAttribute('title') ?? el.textContent?.trim().slice(0, 24) ?? '',
            w: Math.round(r.width), right: r.right, left: r.left,
            scrollW: el.scrollWidth, clientW: el.clientWidth,
          };
        });
      return {
        dialogW: dialogRect.width,
        bodyW: bodyRect.width,
        dialogRight: dialogRect.right,
        dialogLeft: dialogRect.left,
        bodyScrollW: body.scrollWidth,
        bodyClientW: body.clientWidth,
        clipped: controls.filter((c) => c.right > dialogRect.right - 4 || c.left < dialogRect.left + 4),
        inputs: controls.filter((c) => c.tag === 'INPUT'),
      };
    });
    const quickAudit = async (label: string, extra?: (audit: Awaited<ReturnType<typeof dialogAudit>>) => void): Promise<void> => {
      const audit = await dialogAudit();
      expect(audit.bodyScrollW, `${label}: body horizontal overflow`).toBeLessThanOrEqual(audit.bodyClientW + 1);
      expect(audit.clipped, `${label}: controls outside dialog`).toEqual([]);
      expect(audit.bodyW, `${label}: content fills dialog`).toBeGreaterThanOrEqual(audit.dialogW - 40);
      extra?.(audit);
    };

    // Alerts (#240): full-width fields, webhook inputs not clipped.
    await page.locator('button[title="More tools"]').click();
    await page.locator('button[title="Alerts"]').first().click();
    await expect(page.locator('.ochart-dialog-title')).toHaveText('Alerts');
    await quickAudit('alerts', (audit) => {
      const webhook = audit.inputs.find((input) => input.label.includes('Webhook URL'));
      const secret = audit.inputs.find((input) => input.label.includes('Webhook secret'));
      expect(webhook?.clientW ?? 0).toBeGreaterThan(300);
      expect(secret?.clientW ?? 0).toBeGreaterThan(300);
      expect(webhook?.scrollW ?? 1).toBeLessThanOrEqual((webhook?.clientW ?? 0) + 1);
    });
    await page.keyboard.press('Escape');

    // Import / export (#240).
    await page.locator('button[title="More tools"]').click();
    await page.locator('button[title="Import / export CSV, JSON and workspace"]').first().click();
    await expect(page.locator('.ochart-dialog-title')).toHaveText('Import / export');
    await quickAudit('import-export');
    await page.keyboard.press('Escape');

    // Bar replay (#240 + #239): no nested narrow card, and the chart stays visible on open.
    await page.locator('button[title="More tools"]').click();
    await page.locator('button[title="Bar replay"]').first().click();
    await expect(page.locator('.ochart-dialog-title')).toHaveText('Bar replay');
    await quickAudit('replay');
    await expect(page.locator('.ochart-replay-status')).toHaveText(/^(\d+) \/ \1 bars · 100%$/);
    const beforeReplayOhlc = await page.locator('.ochart-status-ohlc').textContent();
    expect(beforeReplayOhlc ?? '').toMatch(/O \d/);
    // Replay disables the forming-bar countdown and stepping back hides exactly one bar.
    await expect(page.locator('.ochart-pane-countdown')).toHaveText('—');
    const total = Number(/(\d+) \/ (\d+) bars/.exec((await page.locator('.ochart-replay-status').textContent()) ?? '')?.[2] ?? '0');
    expect(total).toBeGreaterThan(10);
    await page.getByRole('button', { name: '◀' }).click();
    await expect(page.locator('.ochart-replay-status')).toContainText(`${total - 1} / ${total} bars`);
    expect((await page.locator('.ochart-status-ohlc').textContent()) ?? '').toMatch(/O \d/);
    await page.getByRole('button', { name: 'Jump to realtime' }).click();
    await expect(page.locator('.ochart-dialog')).toHaveCount(0);
    await expect(page.locator('.ochart-pane-countdown')).toHaveAttribute('data-countdown-active', 'true', { timeout: 10_000 });
  } finally {
    await close();
  }
});

test('drawing rail flyout tools stay reachable and Objects panel shows full labels at 268px (#243)', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);
    const canvas = page.locator('.ochart-pane-canvas').first();
    const box = await canvas.boundingBox();
    expect(box).not.toBeNull();
    if (!box) return;
    for (const offset of [0, 60]) {
      // Escape clears any still-armed one-shot tool before picking trend line again.
      await page.keyboard.press('Escape');
      await page.locator('[aria-label="Drawing tools"] button[title="Trend line (Alt+T)"]').first().click();
      await page.mouse.move(box.x + 140, box.y + 140 + offset);
      await page.mouse.down();
      await page.mouse.move(box.x + 260, box.y + 200 + offset, { steps: 4 });
      await page.mouse.up();
      await page.waitForTimeout(150);
    }
    await page.locator('button[title="Objects"]').click();
    await expect(page.locator('.ochart-object-row').first()).toBeVisible();
    await expect.poll(async () => page.locator('.ochart-object-row').count()).toBeGreaterThanOrEqual(1);
    const rows = await page.evaluate(() => {
      const panel = document.querySelector<HTMLElement>('.ochart-right-panel')!;
      const panelRect = panel.getBoundingClientRect();
      return [...panel.querySelectorAll<HTMLElement>('.ochart-object-row')].map((row) => {
        const main = row.querySelector<HTMLElement>('.ochart-object-main')!;
        const label = row.querySelector<HTMLElement>('.ochart-object-main .ochart-btn-label')!;
        const actions = row.querySelector<HTMLElement>('.ochart-object-actions')!;
        const actionRect = actions.getBoundingClientRect();
        return {
          text: label.textContent,
          labelScrollW: label.scrollWidth,
          labelClientW: label.clientWidth,
          mainW: Math.round(main.getBoundingClientRect().width),
          actionsRight: actionRect.right,
          panelRight: panelRect.right,
          panelW: Math.round(panelRect.width),
          buttonCount: actions.querySelectorAll('button').length,
        };
      });
    });
    expect(rows.length).toBeGreaterThanOrEqual(1);
    for (const row of rows) {
      expect(row.text).toBe('Trend line');
      expect(row.labelScrollW, 'Trend line label clipped').toBeLessThanOrEqual(row.labelClientW + 1);
      expect(row.mainW).toBeGreaterThanOrEqual(140);
      expect(row.buttonCount).toBeGreaterThanOrEqual(7);
      expect(row.actionsRight).toBeLessThanOrEqual(row.panelRight);
      expect(row.panelW).toBe(268);
    }
  } finally {
    await close();
  }
});

test('custom interval box accepts 10R range bars (#247)', async () => {
  const { app, page, close } = await launchUi({ scale: 1 });
  try {
    await seedWorkspace(page);
    await setSize(app, page, 1280, 720);
    await page.locator('button[title="Change interval"]').click();
    const input = page.getByRole('textbox', { name: 'Custom interval' });
    await input.fill('abc');
    await page.locator('button[title="Apply custom interval"]').click();
    await expect(page.locator('.ochart-menu-card .ochart-form-error')).toContainText('range bars');
    await input.fill('10R');
    await page.locator('button[title="Apply custom interval"]').click();
    await expect(page.locator('.ochart-menu-card')).toHaveCount(0);
    await expect(page.locator('button[title="Change interval"]')).toContainText('10R');
    await expect(page.locator('.ochart-pane-title')).toContainText('10R');
    await expect(page.locator('.ochart-pane-countdown')).toHaveText('—');
    await expect(page.locator('.ochart-status-countdown')).toHaveText('CLOSE —');
  } finally {
    await close();
  }
});

test('imported CSV snapshot stops the live feed, isolates quotes, and resumes live on demand (#248)', async () => {
  const { app, page, close } = await launchUi({ scale: 1, latencyMock: true });
  const csvPath = path.join(os.tmpdir(), `ochart-ui-import-${Date.now()}.csv`);
  try {
    const base = Date.UTC(2027, 0, 1, 0, 0, 0);
    const lines = ['time,open,high,low,close,volume'];
    for (let i = 0; i < 100; i++) {
      const close = 100 + i;
      lines.push([base + i * 60_000, (close - 0.5).toFixed(2), (close + 1).toFixed(2), (close - 1).toFixed(2), close.toFixed(2), '10'].join(','));
    }
    fs.writeFileSync(csvPath, `${lines.join('\n')}\n`, 'utf8');

    await seedWorkspace(page, { symbol: BTC_SYMBOL });
    await setSize(app, page, 1280, 720);
    const emitKline = async (close: string): Promise<string> => page.evaluate(async (price) => {
      const bucket = Math.floor(Date.now() / 60_000) * 60_000;
      try {
        await window.ochartLatencyTest!.emitMockMessage(JSON.stringify({
          e: 'kline', k: { t: bucket, o: price, h: price, l: price, c: price, v: '10', x: false },
        }));
        return 'sent';
      } catch (error) {
        return `rejected:${String(error)}`;
      }
    }, close);
    // The mock bridge serves 500 history klines and only emits live bars when asked.
    await expect.poll(async () => emitKline('50000.00'), { timeout: 10_000 }).toBe('sent');
    await expect.poll(async () => (await page.locator('.ochart-status-ohlc').textContent()) ?? '', { timeout: 10_000 }).toContain('50000.00');
    await expect(page.locator('.ochart-pane-countdown')).toHaveAttribute('data-countdown-active', 'true', { timeout: 10_000 });
    await expect(page.locator('.ochart-feed-chip')).toContainText('LIVE');

    // Stub the OS open dialog in main so the UI import path runs end to end.
    await app.evaluate(({ dialog }, filePath) => {
      (dialog as unknown as { showOpenDialog: unknown }).showOpenDialog = async () => ({ canceled: false, filePaths: [filePath] });
    }, csvPath);
    await page.locator('button[title="More tools"]').click();
    await page.locator('button[title="Import / export CSV, JSON and workspace"]').first().click();
    await page.getByRole('button', { name: 'Import CSV / JSON bars' }).click();
    await expect(page.locator('.ochart-feature-panel')).toContainText('Imported 100 bars, quarantined 0');
    await page.locator('button[title="Close dialog"]').click();

    // Imported snapshot: explicit IMPORTED state, OHLC/watchlist from imported bars only, countdown inactive.
    await expect(page.locator('.ochart-feed-chip')).toHaveText('FEED · IMPORTED (snapshot)');
    await expect(page.locator('.ochart-feed-chip')).toHaveAttribute('data-feed', 'IMPORTED');
    await expect(page.locator('.ochart-pane-imported')).toBeVisible();
    await expect(page.locator('.ochart-pane-imported')).toHaveText('IMPORTED');
    await expect(page.locator('.ochart-status-ohlc')).toHaveText('O 198.5000  H 200.0000  L 198.0000  C 199.0000');
    await expect(page.locator('.ochart-pane-countdown')).toHaveText('—');
    await expect(page.locator('.ochart-pane-countdown')).toHaveAttribute('data-countdown-active', 'false');
    const watchRow = page.locator('.ochart-watch-row').first();
    await expect(watchRow.locator('.ochart-watch-price')).toHaveText('199.0000');
    await expect(watchRow.locator('.ochart-watch-change')).toHaveText('+0.51%');

    // Mock venue keeps emitting klines after the import: they must be ignored.
    const emitResult = await emitKline('777.77');
    expect(emitResult === 'sent' || emitResult.startsWith('rejected:')).toBe(true);
    await page.waitForTimeout(900);
    await expect(page.locator('.ochart-status-ohlc')).toHaveText('O 198.5000  H 200.0000  L 198.0000  C 199.0000');
    await expect(watchRow.locator('.ochart-watch-price')).toHaveText('199.0000');
    await expect(watchRow.locator('.ochart-watch-change')).toHaveText('+0.51%');
    await expect(page.locator('.ochart-feed-chip')).toHaveText('FEED · IMPORTED (snapshot)');
    await expect(page.locator('.ochart-pane-countdown')).toHaveText('—');

    // Clicking the IMPORTED chip resumes live: history reloads, live forming klines apply again.
    await page.locator('.ochart-pane-imported').click();
    await expect(page.locator('.ochart-pane-imported')).toBeHidden({ timeout: 10_000 });
    await expect(page.locator('.ochart-feed-chip')).toContainText('LIVE', { timeout: 10_000 });
    await expect(page.locator('.ochart-pane-countdown')).toHaveText('—');
    const emitted = await emitKline('888.88');
    expect(emitted).toBe('sent');
    await expect.poll(async () => (await page.locator('.ochart-status-ohlc').textContent()) ?? '', { timeout: 5000 }).toContain('888.88');
    await expect(page.locator('.ochart-pane-countdown')).toHaveAttribute('data-countdown-active', 'true', { timeout: 10_000 });
    await expect(page.locator('.ochart-status-ohlc')).toContainText('888.88');
  } finally {
    try {
      fs.rmSync(csvPath, { force: true });
    } catch {
      // Cleanup is best effort.
    }
    await close();
  }
});

test('layout adapts at DPR 1, 1.25 and 1.5 with scaled canvas backing stores', async () => {
  test.setTimeout(180_000);
  const sizes: readonly (readonly [number, number])[] = [[1280, 720], [1366, 768], [1920, 1080], [2560, 1440]];
  const measured: Record<string, unknown>[] = [];
  for (const scale of [1, 1.25, 1.5]) {
    const { app, page, close } = await launchUi({ scale });
    try {
      await seedWorkspace(page);
      const dpr = await page.evaluate(() => window.devicePixelRatio);
      expect(Math.abs(dpr - scale), `DPR at scale ${scale}`).toBeLessThanOrEqual(0.01);
      for (const [width, height] of sizes) {
        const inner = await setSize(app, page, width, height);
        const label = `${width}x${height}@${scale}`;
        // Windows rounds physical pixels at 125%/150%; the CSS viewport stays within 4px.
        expect(Math.abs(inner.w - width), `${label} innerWidth ${inner.w}`).toBeLessThanOrEqual(4);
        expect(Math.abs(inner.h - height), `${label} innerHeight ${inner.h}`).toBeLessThanOrEqual(4);
        const geometry = await measure(page);
        expectNoOverflow(geometry, label);
        expect(Math.abs(geometry.dpr - scale)).toBeLessThanOrEqual(0.01);
        const backing = geometry.canvasBacking;
        expect(backing, `${label}: canvas backing`).not.toBeNull();
        if (backing) {
          const ratio = backing.width / backing.cssWidth;
          expect(Math.abs(ratio - scale), `${label}: canvas backing ratio ${ratio.toFixed(3)}`).toBeLessThanOrEqual(0.03);
          expect(backing.width).toBeGreaterThanOrEqual(Math.floor(backing.cssWidth * scale) - 1);
        }
        // Toggle both panels at the smallest target size for each scale.
        if (width === 1280 && height === 720) {
          await page.locator('button[title="Toggle right panel (Alt+1)"]').click();
          await page.waitForTimeout(150);
          const noRight = await measure(page);
          expect(noRight.rightPanel?.w ?? 0).toBe(0);
          expectNoOverflow(noRight, `${label} right panel hidden`);
          await page.locator('button[title="Toggle right panel (Alt+1)"]').click();
          await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
          await page.waitForTimeout(200);
          const withBottom = await measure(page);
          expect(withBottom.bottomPanel?.h ?? 0).toBeGreaterThan(100);
          expectNoOverflow(withBottom, `${label} bottom panel open`);
          await page.locator('button[title="Toggle bottom panel (Alt+2)"]').click();
          await page.waitForTimeout(150);
        }
        measured.push({ label, dpr: geometry.dpr, inner: [geometry.innerWidth, geometry.innerHeight], rail: geometry.rail, topbar: geometry.topbar, doc: [geometry.docScrollW, geometry.docClientW], backing });
      }
    } finally {
      await close();
    }
  }
  // Keep the real measurements visible in the Playwright log for the evidence record.
  console.log('UI_REDESIGN_DPR_MATRIX', JSON.stringify(measured));
});
