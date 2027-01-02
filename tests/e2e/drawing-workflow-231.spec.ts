import { _electron as electron, expect, test, type ElectronApplication, type Page } from '@playwright/test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

/**
 * Running-app E2E for the #231 drawing workflow. Every test launches Electron with a
 * unique --user-data-dir under the OS temp directory (never the real %APPDATA%/O-Chart).
 */

const DEMO_ETH = {
  symbol: 'DEMO-ETH',
  description: 'Synthetic ETH / USD (DEMO)',
  venue: 'demo',
  market: 'spot',
  tickSize: 0.01,
};

async function launchIsolatedApp(): Promise<{ app: ElectronApplication; page: Page; userData: string }> {
  const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'ochart-e2e-231-'));
  const app = await electron.launch({
    args: ['.', '--disable-gpu', '--user-data-dir=' + userData],
    cwd: process.cwd(),
    env: { ...process.env },
  });
  const page = await app.firstWindow();
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.waitForFunction(() => typeof window.ochart === 'object');
  await page.locator('.ochart-pane-canvas').first().waitFor();
  return { app, page, userData };
}

async function closeIsolatedApp(app: ElectronApplication, userData: string): Promise<void> {
  try { await app.close(); } catch { /* already closed */ }
  try { fs.rmSync(userData, { recursive: true, force: true }); } catch { /* best effort */ }
}

async function waitChartReady(page: Page): Promise<void> {
  await page.waitForFunction(() => {
    const canvases = document.querySelectorAll('.ochart-pane-canvas canvas');
    const canvas = canvases[0] as HTMLCanvasElement | undefined;
    if (!canvas) return false;
    const ctx = canvas.getContext('2d');
    if (!ctx) return false;
    const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    for (let y = 0; y < canvas.height; y += 4) {
      for (let x = 0; x < canvas.width; x += 4) {
        const i = (y * canvas.width + x) * 4;
        const r = data[i]!;
        const g = data[i + 1]!;
        const b = data[i + 2]!;
        if ((g > 170 && r < 110 && b > 80) || (r > 220 && g < 150 && b > 90)) return true;
      }
    }
    return false;
  }, undefined, { timeout: 20000 });
}

async function resetDemoWorkspace(page: Page): Promise<void> {
  await page.evaluate(async (symbol) => {
    const doc = {
      version: 1,
      activeLayoutId: 'layout-default',
      layouts: [{
        id: 'layout-default', name: 'Default', kind: '1', syncCrosshair: true,
        panes: [{
          id: 'pane-1',
          symbol,
          timeframe: { id: '1m', value: 1, unit: 'minutes' },
          chartType: 'candles',
          volume: true,
          priceScale: { mode: 'regular', auto: true, invert: false },
          studies: [],
          drawings: [],
        }],
      }],
      watchlists: [],
      preferences: { theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true },
    };
    await window.ochart.saveWorkspace(doc);
    await window.ochart.writeWorkspaceFile('appearance.json', '{}');
    await window.ochart.writeWorkspaceFile('layout-links.json', '{}');
    await window.ochart.writeWorkspaceFile('scripts/index.json', '{"version":1,"entries":[]}');
  }, DEMO_ETH);
  await page.reload();
  await page.waitForFunction(() => typeof window.ochart === 'object');
  await page.locator('.ochart-pane-canvas').first().waitFor();
  await waitChartReady(page);
}

function byTitle(page: Page, title: string) {
  return page.locator(`button[title="${title}"]`).first();
}

function railTool(page: Page, prefix: string) {
  return page.locator(`[aria-label="Drawing tools"] button[title^="${prefix}"]`).first();
}

async function canvasBox(page: Page): Promise<{ x: number; y: number; width: number; height: number }> {
  const box = await page.locator('.ochart-pane-canvas').first().boundingBox();
  if (!box) throw new Error('Pane canvas has no bounding box');
  return box;
}

async function openObjects(page: Page): Promise<void> {
  await page.locator('button[title="Objects"]').first().click();
}

interface SavedDrawing {
  readonly id: string;
  readonly tool: string;
  readonly anchors: ReadonlyArray<{ readonly time: number; readonly price: number }>;
  readonly style: {
    readonly color: string;
    readonly lineWidth: number;
    readonly lineStyle: string;
    readonly opacity: number;
    readonly fontSize?: number;
    readonly text?: string;
  };
  readonly locked?: boolean;
  readonly hidden?: boolean;
}

async function readWorkspace(page: Page): Promise<{
  readonly drawings: readonly SavedDrawing[];
  readonly timeframeId: string;
  readonly color?: string;
}> {
  return page.evaluate(async () => {
    const doc = await window.ochart.loadWorkspace();
    const pane = doc?.layouts?.[0]?.panes?.[0];
    return {
      drawings: (pane?.drawings ?? []).map((d) => ({
        id: d.id,
        tool: d.tool,
        anchors: d.anchors.map((a: { time: number; price: number }) => ({ time: a.time, price: a.price })),
        style: {
          color: d.style.color,
          lineWidth: d.style.lineWidth,
          lineStyle: d.style.lineStyle,
          opacity: d.style.opacity,
          ...(d.style.fontSize === undefined ? {} : { fontSize: d.style.fontSize }),
          ...(d.style.text === undefined ? {} : { text: d.style.text }),
        },
        ...(d.locked === undefined ? {} : { locked: d.locked }),
        ...(d.hidden === undefined ? {} : { hidden: d.hidden }),
      })),
      timeframeId: pane?.timeframe?.id ?? '',
    };
  });
}

async function readPaneDrawingTools(page: Page): Promise<string[][]> {
  return page.evaluate(async () => {
    const doc = await window.ochart.loadWorkspace();
    return (doc?.layouts?.[0]?.panes ?? []).map((pane) => (pane.drawings ?? []).map((d) => d.tool));
  });
}

async function persistNow(page: Page): Promise<void> {
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur?.());
  await page.keyboard.press('Control+s');
  await expect(page.locator('.ochart-toast')).toContainText('Layout saved');
  await page.waitForTimeout(80);
}

async function overlayAmberPixels(page: Page): Promise<number> {
  return page.evaluate(() => {
    const canvases = document.querySelectorAll('.ochart-pane-canvas canvas');
    const canvas = canvases[1] as HTMLCanvasElement | undefined;
    if (!canvas) return 0;
    const ctx = canvas.getContext('2d');
    if (!ctx) return 0;
    const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    let count = 0;
    for (let i = 0; i < data.length; i += 4) {
      const r = data[i]!;
      const g = data[i + 1]!;
      const b = data[i + 2]!;
      const a = data[i + 3]!;
      if (a > 120 && r > 190 && g > 130 && g < 225 && b < 100) count++;
    }
    return count;
  });
}

async function drag(
  page: Page,
  from: { x: number; y: number },
  to: { x: number; y: number },
  modifiers: readonly ('Control' | 'Meta' | 'Shift')[] = [],
): Promise<void> {
  for (const modifier of modifiers) await page.keyboard.down(modifier);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 5 });
  await page.mouse.up();
  for (const modifier of [...modifiers].reverse()) await page.keyboard.up(modifier);
  await page.waitForTimeout(120);
}

const shotsDir = path.resolve('bench/out');

test.describe('drawing workflow (#231)', () => {
  test.setTimeout(120000);

  test('one-shot tool, selection sync, properties, lock/delete, undo/redo and note text', async () => {
    fs.mkdirSync(shotsDir, { recursive: true });
    const { app, page, userData } = await launchIsolatedApp();
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    try {
      await resetDemoWorkspace(page);
      await openObjects(page);
      const box = await canvasBox(page);

      // One-shot: selecting Trend line, drawing once clears back to Cursor.
      const trendButton = railTool(page, 'Trend line');
      await trendButton.click();
      await expect(trendButton).toHaveAttribute('aria-pressed', 'true');
      await drag(page, { x: box.x + 160, y: box.y + 140 }, { x: box.x + 360, y: box.y + 240 });
      await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
      await expect(trendButton).toHaveAttribute('aria-pressed', 'false');
      await expect(page.locator('.ochart-object-row')).toHaveCount(1);
      // Newly created drawing is selected in the shell through the selection listener.
      await expect(page.locator('.ochart-object-row.is-selected')).toHaveCount(1);

      // A second drag without choosing a tool pans instead of creating another drawing.
      await drag(page, { x: box.x + 620, y: box.y + 430 }, { x: box.x + 580, y: box.y + 430 });
      await expect(page.locator('.ochart-object-row')).toHaveCount(1);

      // Clicking empty canvas clears selection; clicking the line selects it + draws handles + syncs Objects.
      await page.mouse.click(box.x + 700, box.y + 400);
      await expect(page.locator('.ochart-object-row.is-selected')).toHaveCount(0);
      expect(await overlayAmberPixels(page)).toBe(0);
      // The pan drag above shifted the plot content left by 40px.
      await page.mouse.click(box.x + 260 - 40, box.y + 190);
      await expect(page.locator('.ochart-object-row.is-selected')).toHaveCount(1);
      expect(await overlayAmberPixels(page)).toBeGreaterThan(0);

      // Selecting from the Objects tree pushes selection back to the controller (handles appear).
      await page.mouse.click(box.x + 700, box.y + 400);
      expect(await overlayAmberPixels(page)).toBe(0);
      await page.locator('.ochart-object-row .ochart-object-main').first().click();
      await expect(page.locator('.ochart-object-row.is-selected')).toHaveCount(1);
      expect(await overlayAmberPixels(page)).toBeGreaterThan(0);

      // Rail Drawing properties opens the selected object and applies style live + persistently.
      await page.locator('[aria-label="Drawing tools"] button[title="Drawing properties"]').click();
      await expect(page.locator('.ochart-dialog-title')).toContainText('Drawing properties');
      await expect(page.locator('.ochart-dialog-body')).toContainText('Object: trendline');
      await expect(page.getByLabel('Label text')).toHaveCount(0);
      await expect(page.getByLabel('Font size')).toHaveCount(0);
      await page.getByLabel('Colour').fill('#ff00aa');
      await page.getByLabel('Line width').fill('3');
      await page.getByLabel('Line style').selectOption('dashed');
      await page.getByLabel('Opacity').fill('0.5');
      await page.getByTitle('Apply drawing style').click();
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(shotsDir, '231-e2e-styled-line.png') });
      await persistNow(page);
      let saved = await readWorkspace(page);
      expect(saved.drawings).toHaveLength(1);
      expect(saved.drawings[0]!.style).toMatchObject({ color: '#ff00aa', lineWidth: 3, lineStyle: 'dashed', opacity: 0.5 });

      // Lock protects deletion (Delete shows toast, drawing survives).
      await page.locator('.ochart-object-row.is-selected button[title="Lock drawing"]').click();
      await expect(page.locator('.ochart-object-row .ochart-object-flag').first()).toHaveText('L');
      await page.keyboard.press('Delete');
      await expect(page.locator('.ochart-toast')).toContainText('Drawing is locked');
      await expect(page.locator('.ochart-object-row')).toHaveCount(1);

      // Unlock, Delete removes the selected drawing, undo/redo each step once.
      await page.locator('.ochart-object-row button[title="Unlock drawing"]').click();
      await page.locator('.ochart-object-row .ochart-object-main').click();
      await page.keyboard.press('Delete');
      await expect(page.locator('.ochart-object-row')).toHaveCount(0);
      await page.keyboard.press('Control+z');
      await expect(page.locator('.ochart-object-row')).toHaveCount(1);
      await page.keyboard.press('Control+y');
      await expect(page.locator('.ochart-object-row')).toHaveCount(0);
      await page.keyboard.press('Control+z');
      await expect(page.locator('.ochart-object-row')).toHaveCount(1);

      // Note tool exposes label text + font size and persists them.
      await railTool(page, 'Note').click();
      await page.mouse.click(box.x + 500, box.y + 150);
      await expect(page.locator('.ochart-object-row')).toHaveCount(2);
      await expect(page.locator('.ochart-object-row.is-selected')).toHaveCount(1);
      await page.locator('[aria-label="Drawing tools"] button[title="Drawing properties"]').click();
      await expect(page.locator('.ochart-dialog-body')).toContainText('Object: note');
      await expect(page.getByLabel('Locked')).toBeVisible();
      await expect(page.getByLabel('Hidden')).toBeVisible();
      await expect(page.getByLabel('Line style')).toBeVisible();
      await expect(page.getByLabel('Opacity')).toBeVisible();
      await page.getByLabel('Label text').fill('ETH note');
      await page.getByLabel('Font size').fill('15');
      await page.getByTitle('Apply drawing style').click();
      await page.waitForTimeout(200);
      await persistNow(page);
      saved = await readWorkspace(page);
      const note = saved.drawings.find((item) => item.tool === 'note');
      expect(note?.style.text).toBe('ETH note');
      expect(note?.style.fontSize).toBe(15);
      await page.screenshot({ path: path.join(shotsDir, '231-e2e-workflow.png') });
      expect(errors).toEqual([]);
    } finally {
      await closeIsolatedApp(app, userData);
    }
  });

  test('Esc draft/tool cancel, Ctrl snap, move/resize single undo and anchors across zoom/timeframe/reload', async () => {
    fs.mkdirSync(shotsDir, { recursive: true });
    const { app, page, userData } = await launchIsolatedApp();
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    try {
      await resetDemoWorkspace(page);
      await openObjects(page);
      const box = await canvasBox(page);

      // Esc cancels an in-progress draft first: tool stays armed and nothing is created.
      await railTool(page, 'Trend line').click();
      await page.mouse.move(box.x + 170, box.y + 150);
      await page.mouse.down();
      await page.mouse.move(box.x + 320, box.y + 230, { steps: 4 });
      await page.keyboard.press('Escape');
      await page.mouse.up();
      await page.waitForTimeout(150);
      await expect(railTool(page, 'Trend line')).toHaveAttribute('aria-pressed', 'true');
      await expect(page.locator('.ochart-object-row')).toHaveCount(0);
      // Second Esc exits the tool to cursor.
      await page.keyboard.press('Escape');
      await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
      await expect(railTool(page, 'Trend line')).toHaveAttribute('aria-pressed', 'false');

      // Ctrl snap: both endpoints land on OHLC values (2-decimal demo prices).
      await railTool(page, 'Trend line').click();
      await drag(page, { x: box.x + 180, y: box.y + 150 }, { x: box.x + 380, y: box.y + 250 }, ['Control']);
      await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
      await expect(page.locator('.ochart-object-row')).toHaveCount(1);
      await persistNow(page);
      let saved = await readWorkspace(page);
      const snapped = saved.drawings[0]!;
      for (const anchor of snapped.anchors) {
        expect(Number.isFinite(anchor.time)).toBe(true);
        expect(Number.isFinite(anchor.price)).toBe(true);
        expect(Math.abs(anchor.price * 100 - Math.round(anchor.price * 100))).toBeLessThan(1e-6);
      }
      // Without Ctrl, the freehand price is interpolated (not constrained to tick OHLC).
      await railTool(page, 'Trend line').click();
      await drag(page, { x: box.x + 200, y: box.y + 300 }, { x: box.x + 420, y: box.y + 340 });
      await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
      await expect(page.locator('.ochart-object-row')).toHaveCount(2);
      await persistNow(page);
      saved = await readWorkspace(page);
      const free = saved.drawings[1]!;
      const freeOffGrid = free.anchors.some((anchor) => Math.abs(anchor.price * 100 - Math.round(anchor.price * 100)) > 1e-6);
      expect(freeOffGrid).toBe(true);

      // Select the freehand line (last row) and drag its body: anchors translate together, one undo restores.
      await page.locator('.ochart-object-row .ochart-object-main').last().click();
      expect(await overlayAmberPixels(page)).toBeGreaterThan(0);
      const beforeMove = saved.drawings.find((item) => item.id === free.id)!.anchors.map((a) => ({ ...a }));
      const midX = box.x + 310;
      const midY = box.y + 320;
      await drag(page, { x: midX, y: midY }, { x: midX + 45, y: midY + 25 });
      await persistNow(page);
      saved = await readWorkspace(page);
      const moved = saved.drawings.find((item) => item.id === free.id)!;
      expect(moved.anchors[0]!.time).not.toBe(beforeMove[0]!.time);
      expect(moved.anchors[0]!.time - beforeMove[0]!.time).toBeCloseTo(moved.anchors[1]!.time - beforeMove[1]!.time, 3);
      await page.keyboard.press('Control+z');
      await page.waitForTimeout(150);
      await persistNow(page);
      saved = await readWorkspace(page);
      expect(saved.drawings.find((item) => item.id === free.id)!.anchors).toEqual(beforeMove);
      // Redo reapplies the move as a single step.
      await page.keyboard.press('Control+y');
      await page.waitForTimeout(150);
      await persistNow(page);
      saved = await readWorkspace(page);
      const redone = saved.drawings.find((item) => item.id === free.id)!;
      expect(redone.anchors[0]!.time).toBeCloseTo(moved.anchors[0]!.time, 6);

      // Resize: drag the handle at the first endpoint of the selected (redone) line.
      const p0 = { x: box.x + 200 + 45, y: box.y + 300 + 25 };
      const beforeResize = redone.anchors.map((a) => ({ ...a }));
      await drag(page, p0, { x: p0.x + 40, y: p0.y - 30 });
      await persistNow(page);
      saved = await readWorkspace(page);
      const resized = saved.drawings.find((item) => item.id === free.id)!;
      expect(resized.anchors[0]!.time).not.toBe(beforeResize[0]!.time);
      expect(resized.anchors[1]).toEqual(beforeResize[1]);
      await page.keyboard.press('Control+z');
      await page.waitForTimeout(150);
      await persistNow(page);
      saved = await readWorkspace(page);
      expect(saved.drawings.find((item) => item.id === free.id)!.anchors).toEqual(beforeResize);

      // Anchors remain unchanged through zoom and timeframe change (data-space).
      const beforeView = saved.drawings.map((item) => ({ id: item.id, anchors: item.anchors.map((a) => ({ ...a })) }));
      await page.mouse.move(box.x + 500, box.y + 250);
      for (let i = 0; i < 3; i++) {
        await page.mouse.wheel(0, -240);
        await page.waitForTimeout(40);
      }
      await page.mouse.wheel(0, 240);
      await persistNow(page);
      saved = await readWorkspace(page);
      expect(saved.drawings.map((item) => ({ id: item.id, anchors: item.anchors }))).toEqual(beforeView);

      await byTitle(page, 'Change interval').click();
      await byTitle(page, 'Set interval 5m').click();
      await page.waitForTimeout(900);
      await persistNow(page);
      saved = await readWorkspace(page);
      expect(saved.timeframeId).toBe('5m');
      expect(saved.drawings).toHaveLength(2);
      expect(saved.drawings.map((item) => ({ id: item.id, anchors: item.anchors }))).toEqual(beforeView);
      await page.screenshot({ path: path.join(shotsDir, '231-e2e-after-5m.png') });

      // Switch back to 1m so anchors are in the visible price region, then save + reload.
      await byTitle(page, 'Change interval').click();
      await byTitle(page, 'Set interval 1m').click();
      await page.waitForTimeout(900);
      await persistNow(page);
      await page.locator('.ochart-object-row .ochart-object-main').last().click();
      expect(await overlayAmberPixels(page)).toBeGreaterThan(0);
      await page.screenshot({ path: path.join(shotsDir, '231-e2e-after-zoom.png') });

      // Restart (reload renderer with the same isolated user data): anchors still persisted.
      await page.reload();
      await page.waitForFunction(() => typeof window.ochart === 'object');
      await page.locator('.ochart-pane-canvas').first().waitFor();
      await waitChartReady(page);
      await openObjects(page);
      await expect(page.locator('.ochart-object-row')).toHaveCount(2);
      const afterReload = await readWorkspace(page);
      expect(afterReload.drawings.map((item) => ({ id: item.id, anchors: item.anchors }))).toEqual(beforeView);
      await page.locator('.ochart-object-row .ochart-object-main').last().click();
      expect(await overlayAmberPixels(page)).toBeGreaterThan(0);
      await page.screenshot({ path: path.join(shotsDir, '231-e2e-after-reload.png') });
      expect(errors).toEqual([]);
    } finally {
      await closeIsolatedApp(app, userData);
    }
  });

  test('applies the active drawing tool to newly active and rebuilt panes (#266)', async () => {
    const { app, page, userData } = await launchIsolatedApp();
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    try {
      await resetDemoWorkspace(page);
      // Rebuild into a 2-chart layout, select Rectangle, then drag directly in pane 2.
      await byTitle(page, 'Layouts').click();
      await page.locator('button[title^="2 charts"]').first().click();
      await expect(page.locator('.ochart-pane-canvas')).toHaveCount(2);
      const second = await page.locator('.ochart-pane-canvas').nth(1).boundingBox();
      expect(second).not.toBeNull();
      if (second) {
        await railTool(page, 'Rectangle').click();
        await expect(railTool(page, 'Rectangle')).toHaveAttribute('aria-pressed', 'true');
        await drag(page, { x: second.x + 120, y: second.y + 100 }, { x: second.x + 260, y: second.y + 190 });
        await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
        await persistNow(page);
        let tools = await readPaneDrawingTools(page);
        expect(tools[0]).toEqual([]);
        expect(tools[1]).toEqual(['rectangle']);

        // Selecting a tool then switching to pane 1 via its header applies the tool there.
        await railTool(page, 'Trend line').click();
        await page.locator('.ochart-pane-title').first().click();
        const first = await page.locator('.ochart-pane-canvas').nth(0).boundingBox();
        expect(first).not.toBeNull();
        if (first) {
          await drag(page, { x: first.x + 120, y: first.y + 110 }, { x: first.x + 270, y: first.y + 180 });
          await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
          await persistNow(page);
          tools = await readPaneDrawingTools(page);
          expect(tools[0]).toEqual(['trendline']);
          expect(tools[1]).toEqual(['rectangle']);
        }

        // A tool selected before a layout rebuild is applied to the rebuilt active pane.
        await railTool(page, 'Horizontal line').click();
        await byTitle(page, 'Layouts').click();
        await page.locator('button[title="Single chart"]').first().click();
        await expect(page.locator('.ochart-pane-canvas')).toHaveCount(1);
        const single = await page.locator('.ochart-pane-canvas').first().boundingBox();
        expect(single).not.toBeNull();
        if (single) {
          await drag(page, { x: single.x + 180, y: single.y + 150 }, { x: single.x + 340, y: single.y + 150 });
          await expect(railTool(page, 'Cursor')).toHaveAttribute('aria-pressed', 'true');
          await persistNow(page);
          tools = await readPaneDrawingTools(page);
          expect(tools[0]).toEqual(['trendline', 'horizontal-line']);
        }
      }
      expect(errors).toEqual([]);
    } finally {
      await closeIsolatedApp(app, userData);
    }
  });
});
