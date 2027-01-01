import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { LIVE_TRIM_CHUNK, applyLiveBar, isFiniteBar, quoteFromBars } from '../../src/ui/live-bars.js';

function bar(time: number, close: number, forming = false): Bar {
  return { time, open: close, high: close, low: close, close, volume: 1, forming };
}

describe('live bar updates', () => {
  it('replaces the forming bar in place without copying the array', () => {
    const bars = [bar(1000, 10), bar(2000, 11, true)];
    const result = applyLiveBar(bars, bar(2000, 12, true));
    expect(result).toEqual({ changed: true, applied: 'replaced', trimmed: 0 });
    expect(bars).toHaveLength(2);
    expect(bars[1]?.close).toBe(12);
    expect(applyLiveBar(bars, bar(2000, 12, true))).toEqual({ changed: false, applied: 'ignored', trimmed: 0 });
  });

  it('appends strictly newer bars and rejects stale or non-finite bars', () => {
    const bars = [bar(1000, 10), bar(2000, 11)];
    expect(applyLiveBar(bars, bar(1500, 99))).toEqual({ changed: false, applied: 'ignored', trimmed: 0 });
    expect(isFiniteBar({ ...bar(3000, 12), close: Number.NaN })).toBe(false);
    expect(applyLiveBar(bars, { ...bar(3000, 12), close: Number.POSITIVE_INFINITY }).applied).toBe('ignored');
    expect(applyLiveBar(bars, bar(3000, 12))).toEqual({ changed: true, applied: 'appended', trimmed: 0 });
    expect(bars.map((item) => item.time)).toEqual([1000, 2000, 3000]);
  });

  it('trims old bars in chunks above the cap', () => {
    const bars = Array.from({ length: 100 }, (_, index) => bar(index * 1000, 10 + index));
    const maxBars = 100;
    const result = applyLiveBar(bars, bar(100000, 110), maxBars);
    expect(result.changed).toBe(true);
    expect(result.trimmed).toBe(0);
    for (let i = 0; i < LIVE_TRIM_CHUNK + 1; i++) {
      applyLiveBar(bars, bar((101 + i) * 1000, 111), maxBars);
    }
    expect(bars.length).toBeGreaterThan(maxBars);
    expect(bars.length).toBeLessThanOrEqual(maxBars + LIVE_TRIM_CHUNK);
    expect(bars[bars.length - 1]?.time).toBe(bar((101 + LIVE_TRIM_CHUNK) * 1000, 111).time);
  });

  it('computes a price quote from the last two bars', () => {
    expect(quoteFromBars([])).toBeNull();
    expect(quoteFromBars([bar(1000, 100)])).toEqual({ lastPrice: 100 });
    expect(quoteFromBars([bar(1000, 100), bar(2000, 110)])).toEqual({ lastPrice: 110, changePercent: 10 });
    expect(quoteFromBars([bar(1000, 0), bar(2000, 10)])).toEqual({ lastPrice: 10 });
  });
});
