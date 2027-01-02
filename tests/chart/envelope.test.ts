import { describe, expect, it } from 'vitest';
import { buildPixelEnvelope, buildVirtualEnvelope, EnvelopeCache, virtualColumnAt } from '../../src/chart/envelope.js';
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

describe('Exact virtual envelope columns (#230)', () => {
  const spacings = [0.9, 0.73, 0.5, 0.37, 0.2, 0.11, 0.05, 0.011, 0.004, 0.002];

  for (const barSpacing of spacings) {
    it(`matches the per-bar reference at barSpacing ${barSpacing}`, () => {
      for (const count of [37, 200, 1200]) {
        const bars = makeBars(count, { seed: 2305 + count });
        const cache = new EnvelopeCache();
        const env = cache.getVirtual(bars, barSpacing, 1, 'candles');
        const exact = buildVirtualEnvelope(bars, barSpacing);
        expect(env.columns).toBe(exact.columns);
        for (const field of ['low', 'high', 'open', 'close', 'volume'] as const) {
          expect(Array.from(env[field].slice(0, env.columns))).toEqual(Array.from(exact[field].slice(0, exact.columns)));
        }
        expect(Array.from(env.filled.slice(0, env.columns))).toEqual(Array.from(exact.filled.slice(0, exact.columns)));
        const lastDataColumn = Math.floor((count - 1) * barSpacing);
        expect(env.filled[lastDataColumn]).toBe(1);
        for (let col = lastDataColumn + 1; col < env.columns; col++) {
          expect(env.filled[col]).toBe(0);
        }
      }
    });
  }

  it('maps plot pixels at the pixel centre and never clamps to the last column', () => {
    const bars = makeBars(1200, { seed: 2306 });
    const barSpacing = 0.011;
    const cache = new EnvelopeCache();
    const env = cache.getVirtual(bars, barSpacing, 1, 'candles');
    const firstVisibleIndex = 500.3;
    const phase = firstVisibleIndex * barSpacing;
    for (let col = -10; col < 1400; col++) {
      const v = virtualColumnAt(env, col, firstVisibleIndex);
      const expected = Math.floor(phase + col + 0.5);
      if (expected >= 0 && expected < env.columns && env.filled[expected] === 1) {
        expect(v).toBe(expected);
      } else {
        expect(v).toBe(-1);
      }
    }
    const pastData = Math.ceil((bars.length - 1) * barSpacing - phase) + 2;
    expect(virtualColumnAt(env, pastData, firstVisibleIndex)).toBe(-1);
    expect(virtualColumnAt(env, pastData + 500, firstVisibleIndex)).toBe(-1);
    expect(virtualColumnAt(env, 4, 0)).toBe(4);
    expect(virtualColumnAt(env, 20_000, 0)).toBe(-1);
  });

  it('updateTail stays exact through forming revisions and appends across spacing levels', () => {
    for (const barSpacing of [0.5, 0.11, 0.011]) {
      const bars = makeBars(400, { seed: 2307, });
      const cache = new EnvelopeCache();
      const initial = cache.getVirtual(bars, barSpacing, 1, 'candles');
      const last = bars[bars.length - 1]!;
      bars[bars.length - 1] = { ...last, close: last.close + 0.75, high: last.high + 0.75, volume: last.volume + 55, forming: true };
      expect(cache.updateTail(bars, barSpacing, 1, 'candles')).toBe(true);
      const revised = cache.getVirtual(bars, barSpacing, 1, 'candles');
      expect(revised).toBe(initial);
      const exactRevised = new EnvelopeCache().getVirtual(bars, barSpacing, 1, 'candles');
      for (const field of ['low', 'high', 'open', 'close', 'volume'] as const) {
        expect(Array.from(revised[field].slice(0, revised.columns))).toEqual(Array.from(exactRevised[field].slice(0, exactRevised.columns)));
      }
      expect(Array.from(revised.filled.slice(0, revised.columns))).toEqual(Array.from(exactRevised.filled.slice(0, exactRevised.columns)));

      const tail = bars[bars.length - 1]!;
      bars.push({
        time: tail.time + 60_000, open: tail.close, high: tail.close + 2, low: tail.close - 1,
        close: tail.close + 1, volume: 321, forming: true,
      });
      expect(cache.updateTail(bars, barSpacing, 1, 'candles')).toBe(true);
      const appended = cache.getVirtual(bars, barSpacing, 1, 'candles');
      const exactAppended = new EnvelopeCache().getVirtual(bars, barSpacing, 1, 'candles');
      expect(appended.columns).toBe(exactAppended.columns);
      for (const field of ['low', 'high', 'open', 'close', 'volume'] as const) {
        expect(Array.from(appended[field].slice(0, appended.columns))).toEqual(Array.from(exactAppended[field].slice(0, exactAppended.columns)));
      }
      expect(Array.from(appended.filled.slice(0, appended.columns))).toEqual(Array.from(exactAppended.filled.slice(0, exactAppended.columns)));
    }
  });

  it('rangeExtrema matches brute-force extrema over arbitrary bar slices', () => {
    const bars = makeBars(1200, { seed: 2308 });
    const cache = new EnvelopeCache();
    cache.getVirtual(bars, 0.05, 3, 'candles');
    for (const [start, end] of [[0, 0], [0, 9], [1, 63], [64, 127], [500, 560], [1194, 1199], [37, 1100]] as const) {
      const extrema = cache.rangeExtrema(bars, 3, 'candles', start, end);
      let lo = Infinity;
      let hi = -Infinity;
      for (let i = start; i <= end; i++) {
        lo = Math.min(lo, bars[i]!.low);
        hi = Math.max(hi, bars[i]!.high);
      }
      expect(extrema.low).toBe(lo);
      expect(extrema.high).toBe(hi);
    }
  });
});