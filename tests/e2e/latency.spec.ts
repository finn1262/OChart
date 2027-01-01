import { expect, test } from '@playwright/test';
import { formatLatencyStats, launchDefaultApp, launchLatencyApp } from './latency-helpers.js';

const BURSTS = 250;
const MESSAGES_PER_BURST = 40;
const MIN_BARS = 10_000;
const MIN_SAMPLES = 200;
const P95_LIMIT_MS = 100;
const TIMEFRAMES = [
  { id: '1s', bucketMs: 1000 },
  { id: '1m', bucketMs: 60_000 },
  { id: '5m', bucketMs: 300_000 },
] as const;

/** Injects synthetic Binance kline WebSocket messages through the env-gated mock bridge. */
async function injectKlines(
  page: import('@playwright/test').Page,
  bucketMs: number,
  bursts: number,
  perBurst: number,
): Promise<{ injected: number; allFinite: boolean }> {
  const base = Math.floor(Date.now() / bucketMs) * bucketMs;
  return page.evaluate(async ({ bucketMs, bursts, perBurst, base }) => {
    const testBridge = window.ochartLatencyTest;
    if (!testBridge) throw new Error('Mock latency bridge unavailable');
    let sequence = 0;
    const receipts: number[] = [];
    for (let burst = 0; burst < bursts; burst++) {
      for (let i = 0; i < perBurst; i++) {
        sequence++;
        const time = base + sequence * bucketMs;
        const close = 100 + Math.sin(sequence / 17) * 4;
        const payload = JSON.stringify({
          e: 'kline',
          k: {
            t: time,
            o: close.toFixed(2),
            h: (close + 0.5).toFixed(2),
            l: (close - 0.5).toFixed(2),
            c: close.toFixed(2),
            v: '10.0',
            x: false,
          },
        });
        receipts.push(await testBridge.emitMockMessage(payload));
      }
      // Let LiveFeed coalesce (16 ms) and the rAF commit settle before the next burst.
      await new Promise((resolve) => setTimeout(resolve, 40));
    }
    return { injected: receipts.length, allFinite: receipts.every((t) => Number.isFinite(t)) };
  }, { bucketMs, bursts, perBurst, base });
}

test('latencyStats is read-only and the mock bridge is disabled by default', async () => {
  const { app, page } = await launchDefaultApp();
  try {
    const snapshot = await page.evaluate(() => ({
      stats: window.ochart.latencyStats(),
      hasMockBridge: typeof window.ochartLatencyTest,
      bridgeFrozen: Object.isFrozen(window.ochart),
    }));
    const before = await page.evaluate(() => {
      const first = window.ochart.latencyStats();
      (first.messageToScreen as { count: number }).count = 999;
      return window.ochart.latencyStats().messageToScreen.count;
    });
    expect(snapshot.hasMockBridge).toBe('undefined');
    expect(snapshot.bridgeFrozen).toBe(true);
    expect(before).toBe(0);
    expect(snapshot.stats.exchangeToScreen.available).toBe(false);
    expect(snapshot.stats.exchangeToScreen.reason).toContain('bucket-open time');
    expect(snapshot.stats.messageToScreen.count).toBe(0);
  } finally {
    await app.close();
  }
});

test('history commits after a symbol switch record zero new latency samples', async () => {
  test.setTimeout(120_000);
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    // Explicitly pick 1m so the test is independent of a saved workspace timeframe.
    await page.locator('button[title="Change interval"]').click();
    await page.locator('button[title="Set interval 1m"]').click();
    await page.waitForTimeout(800);
    await injectKlines(page, 60_000, 10, 40);
    await page.waitForTimeout(200);
    const before = await page.evaluate(() => window.ochart.latencyStats().messageToScreen.count);
    expect(before).toBeGreaterThan(0);

    await page.keyboard.press('Control+k');
    const search = page.getByLabel('Symbol search');
    await expect(search).toBeVisible();
    await search.fill('ETHUSDT');
    await page.getByRole('option', { name: /ETHUSDT/ }).first().click();
    // Wait for REST history + LiveFeed initial history onBar commits without injecting socket messages.
    await page.waitForTimeout(900);

    const after = await page.evaluate(() => window.ochart.latencyStats());
    expect(errors).toEqual([]);
    expect(after.messageToScreen.count).toBe(before);
  } finally {
    await app.close();
  }
});

test('message-received-to-screen p95 < 100 ms at >=10,000 bars for 1s, 1m and 5m', async () => {
  test.setTimeout(300_000);
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await page.waitForTimeout(800);
    for (const timeframe of TIMEFRAMES) {
      await page.locator('button[title="Change interval"]').click();
      await page.locator(`button[title="Set interval ${timeframe.id}"]`).click();
      // Wait for REST history and the @kline_<interval> mock subscription.
      await page.waitForTimeout(800);
      await page.evaluate(() => window.ochartLatency.reset());

      const injection = await injectKlines(page, timeframe.bucketMs, BURSTS, MESSAGES_PER_BURST);
      await page.waitForTimeout(250);
      const stats = await page.evaluate(() => window.ochart.latencyStats());
      console.log(`[latency ${timeframe.id}] ` + formatLatencyStats(stats));

      expect(errors).toEqual([]);
      expect(injection.injected).toBe(BURSTS * MESSAGES_PER_BURST);
      expect(injection.allFinite).toBe(true);
      expect(stats.exchangeToScreen.available).toBe(false);
      expect(stats.lastBarCount ?? 0).toBeGreaterThanOrEqual(MIN_BARS);
      expect(stats.messageToScreen.count).toBeGreaterThanOrEqual(MIN_SAMPLES);
      expect(stats.messageToScreen.p95).not.toBeNull();
      expect(stats.messageToScreen.p95 as number).toBeLessThan(P95_LIMIT_MS);
    }
  } finally {
    await app.close();
  }
});
