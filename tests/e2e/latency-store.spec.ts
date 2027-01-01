import { expect, test } from '@playwright/test';
import { launchLatencyApp } from './latency-helpers.js';

test('preload latency store: nearest-rank percentiles, 2,000-sample eviction and reset', async () => {
  test.setTimeout(60_000);
  const { app, page } = await launchLatencyApp();
  try {
    // Push 1..2000 ms: nearest-rank p50=1000, p95=1900, p99=1980, max=2000.
    const first = await page.evaluate(() => {
      window.ochartLatency.reset();
      for (let i = 1; i <= 2000; i++) window.ochartLatency.recordMessageToScreen(i, i);
      return window.ochart.latencyStats();
    });
    expect(first.messageToScreen).toEqual({ count: 2000, p50: 1000, p95: 1900, p99: 1980, max: 2000 });
    expect(first.windowSize).toBe(2000);
    expect(first.droppedSamples).toBe(0);
    expect(first.lastBarCount).toBe(2000);

    // Push 2001..2050: last 2000 samples are 51..2050; 50 evictions recorded.
    const evicted = await page.evaluate(() => {
      for (let i = 2001; i <= 2050; i++) window.ochartLatency.recordMessageToScreen(i, i);
      return window.ochart.latencyStats();
    });
    expect(evicted.messageToScreen).toEqual({ count: 2000, p50: 1050, p95: 1950, p99: 2030, max: 2050 });
    expect(evicted.droppedSamples).toBe(50);
    expect(evicted.lastBarCount).toBe(2050);
    expect(evicted.exchangeToScreen.available).toBe(false);

    // Invalid samples are ignored without evicting valid ones.
    const invalid = await page.evaluate(() => {
      window.ochartLatency.recordMessageToScreen(Number.NaN, 9999);
      window.ochartLatency.recordMessageToScreen(-1, 9999);
      window.ochartLatency.recordMessageToScreen(70_000, 9999);
      return window.ochart.latencyStats();
    });
    expect(invalid.messageToScreen.count).toBe(2000);
    expect(invalid.droppedSamples).toBe(50);
    expect(invalid.lastBarCount).toBe(2050);

    const reset = await page.evaluate(() => {
      window.ochartLatency.reset();
      return window.ochart.latencyStats();
    });
    expect(reset.messageToScreen).toEqual({ count: 0, p50: null, p95: null, p99: null, max: null });
    expect(reset.droppedSamples).toBe(0);
    expect(reset.lastBarCount).toBeNull();
  } finally {
    await app.close();
  }
});
