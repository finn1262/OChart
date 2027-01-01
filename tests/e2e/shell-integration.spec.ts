import { expect, test, type Page } from '@playwright/test';
import { formatLatencyStats, launchLatencyApp } from './latency-helpers.js';

const BUCKET_MS = 60_000;
const BURSTS = 60;
const MESSAGES_PER_BURST = 1;
const BURST_PAUSE_MS = 35;

interface ShellProbe {
  historyFetches: number;
  initialFetches: number;
  refetchFetches: number;
  tailCommits: number;
  fullArrayCopies: number;
}

async function probe(page: Page): Promise<ShellProbe> {
  return page.evaluate(() => {
    const state = (window as unknown as { __shellProbe?: ShellProbe }).__shellProbe;
    if (!state) throw new Error('Shell render probe unavailable');
    return { ...state };
  });
}

async function resetProbe(page: Page): Promise<void> {
  await page.evaluate(() => {
    const state = (window as unknown as { __shellProbe: ShellProbe }).__shellProbe;
    state.historyFetches = 0;
    state.initialFetches = 0;
    state.refetchFetches = 0;
    state.tailCommits = 0;
    state.fullArrayCopies = 0;
  });
}

/**
 * Counts REST kline parses (split by startup vs gap refetch), tail-only forming repaints
 * and large array spreads. A full setBars commit copies the whole bar array, while an
 * incremental forming commit only paints the dirty tail without a large array spread.
 */
async function installProbe(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const state = {
      historyFetches: 0,
      initialFetches: 0,
      refetchFetches: 0,
      tailCommits: 0,
      fullArrayCopies: 0,
    };
    (window as unknown as { __shellProbe: typeof state }).__shellProbe = state;

    const originalParse = JSON.parse;
    JSON.parse = function patchedParse(text: string, reviver?: (this: unknown, key: string, value: unknown) => unknown): unknown {
      const value = originalParse.call(JSON, text, reviver);
      if (Array.isArray(value) && value.length > 0 && Array.isArray(value[0])) {
        state.historyFetches++;
        if ((new Error().stack ?? '').includes('refetchGaps')) state.refetchFetches++;
        else state.initialFetches++;
      }
      return value;
    };

    const originalIterator = Array.prototype[Symbol.iterator];
    Array.prototype[Symbol.iterator] = function patchedIterator(this: readonly unknown[]): IterableIterator<unknown> {
      if (this.length >= 100) state.fullArrayCopies++;
      return originalIterator.call(this) as IterableIterator<unknown>;
    };

    let lastRect: { x: number; y: number; w: number; h: number } | null = null;
    const originalRect = CanvasRenderingContext2D.prototype.rect;
    CanvasRenderingContext2D.prototype.rect = function patchedRect(x: number, y: number, w: number, h: number): void {
      lastRect = { x, y, w, h };
      originalRect.call(this, x, y, w, h);
    };
    const originalClip = CanvasRenderingContext2D.prototype.clip;
    CanvasRenderingContext2D.prototype.clip = function patchedClip(...args: unknown[]): void {
      const canvas = this.canvas;
      const cssW = Number.parseFloat(canvas.style.width);
      const cssH = Number.parseFloat(canvas.style.height);
      // In each pane the first canvas is the static history layer.
      const isHistory = canvas.parentElement?.querySelector('canvas') === canvas;
      if (isHistory && lastRect !== null && Number.isFinite(cssW) && Number.isFinite(cssH)) {
        // renderFormingTail clips to the dirty right-hand tail band of the full canvas.
        if (lastRect.y === 0 && lastRect.x > 0 && lastRect.h === cssH && lastRect.x + lastRect.w === cssW) {
          state.tailCommits++;
        }
      }
      lastRect = null;
      (originalClip as (...a: unknown[]) => void).apply(this, args);
    };
  });
  // addInitScript applies on the next document load; reload so the probe wraps the renderer bundle.
  await page.reload();
  await page.waitForFunction(() => typeof window.ochartLatencyTest === 'object');
  await page.locator('canvas').first().waitFor();
}

async function selectTimeframeAndSymbol(page: Page, timeframe: string, symbol: string): Promise<void> {
  await page.locator('button[title="Change interval"]').click();
  await page.locator(`button[title="Set interval ${timeframe}"]`).click();
  await page.keyboard.press('Control+k');
  const search = page.getByLabel('Symbol search');
  await expect(search).toBeVisible();
  await search.fill(symbol);
  await page.getByRole('option', { name: new RegExp(symbol) }).first().click();
  await page.waitForTimeout(700);
}

/** Emits forming kline updates one bucket at a time through the mock bridge. */
async function injectFormingRevisions(page: Page): Promise<number> {
  const baseBucket = Math.floor(Date.now() / BUCKET_MS) * BUCKET_MS;
  return page.evaluate(async ({ baseBucket, bucketMs, bursts, messagesPerBurst, pauseMs }) => {
    const testBridge = window.ochartLatencyTest;
    if (!testBridge) throw new Error('Mock latency bridge unavailable');
    let injected = 0;
    for (let burst = 0; burst < bursts; burst++) {
      for (let i = 0; i < messagesPerBurst; i++) {
        const revision = burst * messagesPerBurst + i + 1;
        const time = baseBucket + revision * bucketMs;
        const close = 100 + Math.sin(revision / 17) * 4;
        const payload = JSON.stringify({
          e: 'kline',
          k: {
            t: time,
            o: close.toFixed(2),
            h: (close + 0.5).toFixed(2),
            l: (close - 0.5).toFixed(2),
            c: close.toFixed(2),
            v: String(10 + revision),
            x: false,
          },
        });
        await testBridge.emitMockMessage(payload);
        injected++;
      }
      await new Promise((resolve) => setTimeout(resolve, pauseMs));
    }
    return injected;
  }, { baseBucket, bucketMs: BUCKET_MS, bursts: BURSTS, messagesPerBurst: MESSAGES_PER_BURST, pauseMs: BURST_PAUSE_MS });
}

test('cached startup preloads history without a duplicate REST fetch', async () => {
  test.setTimeout(120_000);
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await installProbe(page);
    await selectTimeframeAndSymbol(page, '1m', 'BTCUSDT');
    // Force a deterministic cache miss on the dedicated symbol (no file-delete bridge API).
    await page.evaluate(() => window.ochart.writeWorkspaceFile('cache/binance/solusdt/1m.json', '{}'));
    await resetProbe(page);
    await selectTimeframeAndSymbol(page, '1m', 'SOLUSDT');
    const cold = await probe(page);
    console.log(`[shell-integration cold] initial=${cold.initialFetches} refetch=${cold.refetchFetches}`);
    expect(cold.initialFetches).toBe(1);

    await page.waitForFunction(async () => {
      try {
        const raw = await window.ochart.readWorkspaceFile('cache/binance/solusdt/1m.json');
        const record = JSON.parse(raw) as { bars?: unknown[] };
        return Array.isArray(record.bars) && record.bars.length > 0;
      } catch {
        return false;
      }
    }, { timeout: 15_000 });

    await resetProbe(page);
    await page.reload();
    await page.waitForFunction(() => typeof window.ochartLatencyTest === 'object');
    await page.locator('canvas').first().waitFor();
    await page.waitForTimeout(900);

    const cached = await probe(page);
    console.log(`[shell-integration cached] initial=${cached.initialFetches} refetch=${cached.refetchFetches}`);
    expect(errors).toEqual([]);
    expect(cached.initialFetches).toBe(0);
    await expect(page.locator('.ochart-status-ohlc')).not.toContainText('O —  H —');
  } finally {
    await app.close();
  }
});

test('forming-bar live updates commit incrementally without full setBars', async () => {
  test.setTimeout(120_000);
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await installProbe(page);
    await selectTimeframeAndSymbol(page, '1m', 'BTCUSDT');
    await page.evaluate(() => window.ochartLatency.reset());
    await resetProbe(page);

    const injected = await injectFormingRevisions(page);
    await page.waitForTimeout(250);
    const stats = await page.evaluate(() => window.ochart.latencyStats());
    const renders = await probe(page);
    console.log(`[shell-integration forming] ${formatLatencyStats(stats)} injected=${injected} tailCommits=${renders.tailCommits} fullArrayCopies=${renders.fullArrayCopies}`);

    expect(errors).toEqual([]);
    expect(injected).toBe(BURSTS * MESSAGES_PER_BURST);
    expect(stats.messageToScreen.count).toBeGreaterThanOrEqual(40);
    expect(stats.messageToScreen.p95 as number).toBeLessThan(100);
    // tailCommits is diagnostic: when autoscale changes the price range, the renderer
    // intentionally falls back to a full static repaint. The real incremental-commit
    // guarantee is fullArrayCopies <= 2 here (vs 60 setBars spreads pre-#198) plus the
    // spy-based updateFormingBar assertions in tests/chart/incremental-commit.test.ts.
    expect(renders.fullArrayCopies).toBeLessThanOrEqual(2);
  } finally {
    await app.close();
  }
});
