import { describe, expect, it } from 'vitest';
import type { Bar, Trade } from '../../src/shared/types.js';
import { aggregateBars, aggregateTrades, DataValidationError } from '../../src/data/aggregation.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import { SeriesStore } from '../../src/data/series.js';

const T0 = Date.UTC(2023, 0, 1, 0, 0, 0);
const MIN = 60_000;
const mkBar = (time: number, open: number, high: number, low: number, close: number, volume: number): Bar =>
  ({ time, open, high, low, close, volume });
const mkTrade = (time: number, price: number, size = 1): Trade => ({ time, price, size });

describe('review regressions: UTC alignment and closed/forming separation', () => {
  it('aggregateBars aligns the bucket timestamp to the UTC open when input starts mid-bucket', () => {
    const input = [
      mkBar(T0 + MIN, 101, 102, 100, 101.5, 2),
      mkBar(T0 + 2 * MIN, 101.5, 103, 101, 102.5, 3),
    ];
    const result = aggregateBars(input, parseTimeframe('5m'), {
      sourceTimeframe: parseTimeframe('1m'),
      now: T0 + 3 * MIN,
    });
    expect(result.closed).toEqual([]);
    expect(result.forming).toEqual({
      time: T0, open: 101, high: 103, low: 100, close: 102.5, volume: 5, forming: true,
    });
  });

  it('aggregateBars emits one UTC-aligned bar per target bucket for mid-bucket multi-bucket input', () => {
    const input = [
      mkBar(T0 + MIN, 101, 102, 100, 101.5, 2),
      mkBar(T0 + 2 * MIN, 101.5, 103, 101, 102.5, 3),
      mkBar(T0 + 6 * MIN, 102.5, 104, 102, 103.5, 4),
    ];
    const result = aggregateBars(input, parseTimeframe('5m'), {
      sourceTimeframe: parseTimeframe('1m'),
      now: T0 + 7 * MIN,
    });
    expect(result.closed).toEqual([
      { time: T0, open: 101, high: 103, low: 100, close: 102.5, volume: 5 },
    ]);
    expect(result.forming).toEqual({
      time: T0 + 5 * MIN, open: 102.5, high: 104, low: 102, close: 103.5, volume: 4, forming: true,
    });
  });

  it('aggregateTrades never pushes a forming bar into closed when now falls mid-series', () => {
    const trades = [mkTrade(T0 + 1000, 100, 1), mkTrade(T0 + 61_000, 101, 2)];
    const result = aggregateTrades(trades, parseTimeframe('1m'), { now: T0 + 30_000 });
    expect(result.closed.every((b) => !b.forming)).toBe(true);
    expect(result.closed).toEqual([{ time: T0, open: 100, high: 100, low: 100, close: 100, volume: 1 }]);
    expect(result.forming).toEqual({ time: T0 + MIN, open: 101, high: 101, low: 101, close: 101, volume: 2, forming: true });
  });

  it('aggregateBars never pushes a forming bar into closed when now falls mid-series', () => {
    const bars = [mkBar(T0 + MIN, 101, 102, 100, 101.5, 2), mkBar(T0 + 2 * MIN, 101.5, 103, 101, 102.5, 3)];
    const result = aggregateBars(bars, parseTimeframe('1m'), {
      sourceTimeframe: parseTimeframe('1s'),
      now: T0 + MIN + 30_000,
    });
    expect(result.closed.every((b) => !b.forming)).toBe(true);
    expect(result.closed).toHaveLength(1);
    expect(result.forming?.time).toBe(T0 + 2 * MIN);
    const store = new SeriesStore();
    expect(() => store.setClosedBars(result.closed)).not.toThrow(DataValidationError);
  });
});