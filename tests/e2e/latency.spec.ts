import { _electron as electron, expect, test } from '@playwright/test';
import { formatLatencyStats, launchLatencyApp } from './latency-helpers.js';

const BURSTS = 250;
const MESSAGES_PER_BURST = 40;
const MIN_BARS = 10_000;
const MIN_SAMPLES = 200;
const P95_LIMIT_MS = 100;

test('latencyStats is read-only and the mock bridge is disabled by default', async () => {
  const app = await electron.launch({ args: ['.', '--disable-gpu'] });
  try {
    const page = await app.firstWindow();
    await page.waitForFunction(() => typeof window.ochart === 'object');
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

test('message-received-to-screen p95 < 100 ms at >=10,000 bars via mock WS bridge', async () => {
  test.setTimeout(240_000);
  const { app, page } = await launchLatencyApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    // Wait for the initial 500 synthetic history bars and Binance bar subscription.
    await page.waitForTimeout(800);
    const baseMinute = Math.floor(Date.now() / 60_000) * 60_000;

    const injection = await page.evaluate(async ({ bursts, perBurst, base }) => {
      const testBridge = window.ochartLatencyTest;
      if (!testBridge) throw new Error('Mock latency bridge unavailable');
      let sequence = 0;
      const receipts: number[] = [];
      for (let burst = 0; burst < bursts; burst++) {
        for (let i = 0; i < perBurst; i++) {
          sequence++;
          const time = base + sequence * 60_000;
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
      return {
        injected: receipts.length,
        allFinite: receipts.every((t) => Number.isFinite(t)),
      };
    }, { bursts: BURSTS, perBurst: MESSAGES_PER_BURST, base: baseMinute });

    await page.waitForTimeout(250);
    const stats = await page.evaluate(() => window.ochart.latencyStats());
    console.log('[latency] ' + formatLatencyStats(stats));

    expect(errors).toEqual([]);
    expect(injection.injected).toBe(BURSTS * MESSAGES_PER_BURST);
    expect(injection.allFinite).toBe(true);
    expect(stats.exchangeToScreen.available).toBe(false);
    expect(stats.lastBarCount ?? 0).toBeGreaterThanOrEqual(MIN_BARS);
    expect(stats.messageToScreen.count).toBeGreaterThanOrEqual(MIN_SAMPLES);
    expect(stats.messageToScreen.p95).not.toBeNull();
    expect(stats.messageToScreen.p95 as number).toBeLessThan(P95_LIMIT_MS);
  } finally {
    await app.close();
  }
});
