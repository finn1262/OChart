import { describe, expect, it } from 'vitest';
import type { Bar, Trade } from '../../src/shared/types.js';
import { aggregateBars, aggregateTrades, DataValidationError } from '../../src/data/aggregation.js';
import { parseTimeframe } from '../../src/data/timeframes.js';

const T0 = Date.UTC(2023, 0, 1, 0, 0, 0);
const trade = (offsetMs: number, price: number, size = 1): Trade => ({ time: T0 + offsetMs, price, size });
const bar = (offsetMs: number, o: number, h: number, l: number, c: number, v: number): Bar => ({
  time: T0 + offsetMs, open: o, high: h, low: l, close: c, volume: v,
});

describe('aggregateTrades', () => {
  it('builds tick bars by trade count and separates a partial forming bucket', () => {
    const trades = [
      trade(1000, 100, 1), trade(2000, 102, 2),
      trade(3000, 101, 1), trade(4000, 99, 3),
      trade(5000, 98, 1),
    ];
    const result = aggregateTrades(trades, parseTimeframe('2T'));
    expect(result.closed).toEqual([
      { time: T0 + 1000, open: 100, high: 102, low: 100, close: 102, volume: 3 },
      { time: T0 + 3000, open: 101, high: 101, low: 99, close: 99, volume: 4 },
    ]);
    expect(result.forming).toEqual({ time: T0 + 5000, open: 98, high: 98, low: 98, close: 98, volume: 1, forming: true });
  });

  it('builds seconds, minutes, hours and daily buckets from raw trades', () => {
    const trades = [
      trade(1_000, 100, 1), trade(12_000, 105, 2), trade(29_000, 97, 3),
      trade(61_000, 98, 1), trade(125_000, 110, 0),
    ];
    const sec = aggregateTrades(trades, parseTimeframe('10s'), { now: T0 + 200_000 });
    expect(sec.closed.map((b) => [b.time - T0, b.open, b.high, b.low, b.close, b.volume])).toEqual([
      [0, 100, 100, 100, 100, 1],
      [10_000, 105, 105, 105, 105, 2],
      [20_000, 97, 97, 97, 97, 3],
      [60_000, 98, 98, 98, 98, 1],
      [120_000, 110, 110, 110, 110, 0],
    ]);
    expect(sec.forming).toBeNull();

    const min = aggregateTrades(trades, parseTimeframe('1m'), { now: T0 + 200_000 });
    expect(min.closed).toHaveLength(3);
    expect(min.closed[0]).toMatchObject({ time: T0, open: 100, high: 105, low: 97, close: 97, volume: 6 });
    expect(min.closed[2]).toMatchObject({ time: T0 + 120_000, open: 110, high: 110, low: 110, close: 110, volume: 0 });

    const hour = aggregateTrades(trades, parseTimeframe('1h'), { now: T0 + 3_600_000 });
    expect(hour.closed).toHaveLength(1);
    expect(hour.closed[0]).toMatchObject({ high: 110, low: 97, volume: 7 });
    expect(aggregateTrades(trades, parseTimeframe('1D'), { now: T0 + 86_400_000 }).closed[0]?.volume).toBe(7);
  });

  it('marks the current bucket as forming when now is inside it', () => {
    const trades = [trade(1000, 100, 1), trade(61_000, 101, 2)];
    const result = aggregateTrades(trades, parseTimeframe('1m'), { now: T0 + 90_000 });
    expect(result.closed).toHaveLength(1);
    expect(result.forming).toEqual({ time: T0 + 60_000, open: 101, high: 101, low: 101, close: 101, volume: 2, forming: true });
  });

  it('handles empty input and zero-volume trades', () => {
    expect(aggregateTrades([], parseTimeframe('1m'))).toEqual({ closed: [], forming: null });
    const result = aggregateTrades([trade(0, 42, 0)], parseTimeframe('1m'), { now: T0 + 120_000 });
    expect(result.closed[0]?.volume).toBe(0);
  });

  it('rejects non-finite prices, negative size, unsorted and duplicate times', () => {
    expect(() => aggregateTrades([trade(0, Number.NaN)], parseTimeframe('1m'))).toThrow(DataValidationError);
    expect(() => aggregateTrades([trade(0, Number.POSITIVE_INFINITY)], parseTimeframe('1m'))).toThrow(DataValidationError);
    expect(() => aggregateTrades([{ time: 0, price: 100, size: -1 }], parseTimeframe('1m'))).toThrow(DataValidationError);
    expect(() => aggregateTrades([trade(2000, 100), trade(1000, 101)], parseTimeframe('1m'))).toThrow(/strictly ascending/);
    expect(() => aggregateTrades([trade(1000, 100), trade(1000, 101)], parseTimeframe('1m'))).toThrow(/strictly ascending/);
  });
});

describe('aggregateBars', () => {
  const minuteBars = (count: number): Bar[] => Array.from({ length: count }, (_, i) =>
    bar(i * 60_000, 100 + i, 101 + i, 99 + i, 100.5 + i, 2));

  it('aggregates 1m -> 5m -> 15m -> 1h -> 1D -> 1W -> 1M without inventing ticks', () => {
    const m1 = minuteBars(60);
    const m5 = aggregateBars(m1, parseTimeframe('5m'), { sourceTimeframe: parseTimeframe('1m'), now: Number.POSITIVE_INFINITY });
    expect(m5.closed).toHaveLength(12);
    expect(m5.closed[0]).toMatchObject({ time: T0, open: 100, high: 105, low: 99, close: 104.5, volume: 10 });
    expect(m5.forming).toBeNull();

    const m15 = aggregateBars(m5.closed, parseTimeframe('15m'), { sourceTimeframe: parseTimeframe('5m'), now: Number.POSITIVE_INFINITY });
    expect(m15.closed).toHaveLength(4);
    expect(m15.closed[0]?.volume).toBe(30);

    const h1 = aggregateBars(m15.closed, parseTimeframe('1h'), { sourceTimeframe: parseTimeframe('15m'), now: Number.POSITIVE_INFINITY });
    expect(h1.closed).toHaveLength(1);
    expect(h1.closed[0]?.volume).toBe(120);

    const d1 = aggregateBars(h1.closed, parseTimeframe('1D'), { sourceTimeframe: parseTimeframe('1h'), now: Number.POSITIVE_INFINITY });
    expect(d1.closed).toHaveLength(1);
    const w1 = aggregateBars(d1.closed, parseTimeframe('1W'), { sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY });
    expect(w1.closed).toHaveLength(1);
    expect(w1.closed[0]?.volume).toBe(120);
    const month = aggregateBars(d1.closed, parseTimeframe('1M'), { sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY });
    expect(month.closed).toHaveLength(1);
    expect(month.closed[0]?.volume).toBe(120);
  });

  it('separates forming target bucket from closed target buckets', () => {
    const m1 = minuteBars(6);
    const result = aggregateBars(m1, parseTimeframe('5m'), { sourceTimeframe: parseTimeframe('1m'), now: T0 + 6 * 60_000 });
    expect(result.closed).toHaveLength(1);
    expect(result.forming).toMatchObject({ time: T0 + 5 * 60_000, volume: 2, forming: true });
  });

  it('refuses to subdivide larger candles or accept forming input', () => {
    const hourly = [bar(0, 100, 110, 90, 105, 50), bar(3_600_000, 105, 108, 100, 102, 20)];
    expect(() => aggregateBars(hourly, parseTimeframe('5m'), { sourceTimeframe: parseTimeframe('1h') })).toThrow(/Cannot invent smaller bars/);
    expect(() => aggregateBars(hourly, parseTimeframe('5m'))).toThrow(/Cannot invent smaller bars/);
    expect(() => aggregateBars([{ ...hourly[0] as Bar, forming: true }], parseTimeframe('1D'))).toThrow(/Forming bar/);
    expect(() => aggregateBars([bar(60_000, 100, 101, 99, 100, 1)], parseTimeframe('5m'))).toThrow(/Cannot invent smaller bars/);
  });

  it('rejects invalid bars and non-finite volume', () => {
    expect(() => aggregateBars([{ ...bar(0, 100, 101, 99, 100, 1), volume: Number.NaN }], parseTimeframe('5m'))).toThrow(DataValidationError);
    expect(() => aggregateBars([bar(0, 100, 101, 99, 100, -1)], parseTimeframe('5m'))).toThrow(/non-negative/);
    expect(() => aggregateBars([bar(0, 100, 90, 99, 100, 1)], parseTimeframe('5m'))).toThrow(/high\/low/);
    expect(() => aggregateBars([bar(60_000, 100, 101, 99, 100, 1), bar(0, 100, 101, 99, 100, 1)], parseTimeframe('5m'))).toThrow(/strictly ascending/);
  });
});