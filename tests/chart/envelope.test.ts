import { describe, expect, it } from 'vitest';
import { buildPixelEnvelope, EnvelopeCache } from '../../src/chart/envelope.js';
import { makeBars } from './fixtures.js';

describe('Per-pixel min/max envelope (100,000 bars)', () => {
  const bars = makeBars(100_000, { seed: 2027 });
  const barSpacing = 0.0096; // ~104 bars per pixel
  const columns = 1000;
  const firstVisibleIndex = 0;

  it('builds typed-array columns matching brute-force extremes', () => {
    const envelope = buildPixelEnvelope({
      bars, firstVisibleIndex, barSpacing, plotLeft: 0, columns,
      startIndex: 0, endIndex: bars.length - 1,
    });
    expect(envelope.low).toBeInstanceOf(Float64Array);
    expect(envelope.high).toBeInstanceOf(Float64Array);
    expect(envelope.volume).toBeInstanceOf(Float64Array);
    expect(envelope.filled).toBeInstanceOf(Uint8Array);
    expect(envelope.columns).toBe(columns);
    const buckets = Array.from({ length: columns }, () => ({
      lo: Infinity, hi: -Infinity, volume: 0, firstOpen: 0, lastClose: 0, count: 0,
    }));
    for (let i = 0; i < bars.length; i++) {
      const bar = bars[i]!;
      const col = Math.floor(i * barSpacing);
      if (col < 0 || col >= columns) continue;
      const bucket = buckets[col]!;
      if (bucket.count === 0) {
        bucket.lo = bar.low;
        bucket.hi = bar.high;
        bucket.firstOpen = bar.open;
      } else {
        bucket.lo = Math.min(bucket.lo, bar.low);
        bucket.hi = Math.max(bucket.hi, bar.high);
      }
      bucket.lastClose = bar.close;
      bucket.volume += bar.volume;
      bucket.count++;
    }
    let filledColumns = 0;
    for (let col = 0; col < columns; col++) {
      const bucket = buckets[col]!;
      if (envelope.filled[col] !== 1) { expect(bucket.count).toBe(0); continue; }
      filledColumns++;
      expect(envelope.low[col]).toBeCloseTo(bucket.lo, 10);
      expect(envelope.high[col]).toBeCloseTo(bucket.hi, 10);
      expect(envelope.volume[col]).toBeCloseTo(bucket.volume, 6);
      expect(envelope.open[col]).toBeCloseTo(bucket.firstOpen, 10);
      expect(envelope.close[col]).toBeCloseTo(bucket.lastClose, 10);
    }
    expect(filledColumns).toBeGreaterThan(950);
  });

  it('pyramid cache preserves full-series extremes and volumes across zoom levels', () => {
    const cache = new EnvelopeCache();
    const globalMin = Math.min(...bars.map((b) => b.low));
    const globalMax = Math.max(...bars.map((b) => b.high));
    const totalVolume = bars.reduce((sum, b) => sum + b.volume, 0);
    for (const spacing of [0.5, 0.011, 0.004]) {
      const env = cache.getVirtual(bars, spacing, 1, 'candles');
      let lo = Infinity;
      let hi = -Infinity;
      let vol = 0;
      for (let col = 0; col < env.columns; col++) {
        if (env.filled[col] !== 1) continue;
        lo = Math.min(lo, env.low[col]!);
        hi = Math.max(hi, env.high[col]!);
        vol += env.volume[col]!;
      }
      expect(lo).toBeCloseTo(globalMin, 8);
      expect(hi).toBeCloseTo(globalMax, 8);
      expect(vol).toBeCloseTo(totalVolume, 3);
    }
  });

  it('memoizes identical mappings and invalidates on change', () => {
    const cache = new EnvelopeCache();
    const params = {
      bars, firstVisibleIndex, barSpacing, plotLeft: 0, columns,
      startIndex: 0, endIndex: bars.length - 1,
    };
    const first = cache.get(params);
    expect(cache.get({ ...params })).toBe(first);
    cache.clear();
    expect(cache.get(params)).not.toBe(first);
  });
});