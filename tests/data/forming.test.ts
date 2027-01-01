import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { FormingBarBuilder, KlineReconciler, type FormingTrade } from '../../src/data/forming.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import { DataValidationError } from '../../src/data/aggregation.js';

const T0 = 1699999200000;
const T1 = T0 + 60_000;
const T2 = T0 + 120_000;

function trade(time: number, price: number, size: number, id?: string): FormingTrade {
  return id === undefined ? { time, price, size } : { time, price, size, id };
}

function bar(time: number, open: number, high: number, low: number, close: number, volume: number, forming?: boolean): Bar {
  return forming === undefined
    ? { time, open, high, low, close, volume }
    : { time, open, high, low, close, volume, forming };
}

describe('FormingBarBuilder', () => {
  it('accumulates trades into a UTC bucket with finite OHLCV and monotonic emissions', () => {
    const builder = new FormingBarBuilder('1m');
    const a = builder.pushTrade(trade(T0 + 1000, 100.5, 0.25, '1'));
    expect(a).toHaveLength(1);
    expect(a[0]).toEqual(bar(T0, 100.5, 100.5, 100.5, 100.5, 0.25, true));

    const b = builder.pushTrade(trade(T0 + 20_000, 101, 1, '2'));
    expect(b).toEqual([bar(T0, 100.5, 101, 100.5, 101, 1.25, true)]);

    const c = builder.pushTrade(trade(T0 + 40_000, 99, 0.5, '3'));
    expect(c).toEqual([bar(T0, 100.5, 101, 99, 99, 1.75, true)]);
    expect(builder.forming).toEqual(bar(T0, 100.5, 101, 99, 99, 1.75, true));
  });

  it('dedupes duplicate venue trade ids and same-bucket unkeyed duplicates', () => {
    const builder = new FormingBarBuilder(parseTimeframe('1m'));
    const first = builder.pushTrade(trade(T0 + 1000, 100, 1, 'ven-1'));
    expect(first).toHaveLength(1);
    expect(builder.pushTrade(trade(T0 + 1000, 100, 1, 'ven-1'))).toEqual([]);
    expect(builder.forming?.volume).toBe(1);

    // Two distinct venue ids at the same millisecond are both counted.
    const second = builder.pushTrade(trade(T0 + 1000, 100, 1, 'ven-2'));
    expect(second).toHaveLength(1);
    expect(second[0]?.volume).toBe(2);

    const unkeyed = new FormingBarBuilder('1m');
    expect(unkeyed.pushTrade(trade(T0 + 1000, 50, 2))).toHaveLength(1);
    expect(unkeyed.pushTrade(trade(T0 + 1000, 50, 2))).toEqual([]);
    expect(unkeyed.forming?.volume).toBe(2);
  });

  it('handles out-of-order trades by sorting within the bucket before deriving OHLCV', () => {
    const builder = new FormingBarBuilder('1m');
    expect(builder.pushTrade(trade(T0 + 40_000, 101, 1, '3'))).toHaveLength(1);
    expect(builder.pushTrade(trade(T0 + 10_000, 99, 0.5, '1'))).toHaveLength(1);
    const out = builder.pushTrade(trade(T0 + 20_000, 100, 0.25, '2'));
    expect(out).toEqual([bar(T0, 99, 101, 99, 101, 1.75, true)]);
  });

  it('rolls to a new forming bucket on trade rollover and lets the kline finalise the closed bar', () => {
    const builder = new FormingBarBuilder('1m');
    builder.pushTrade(trade(T0 + 1000, 100, 1, '1'));
    builder.pushTrade(trade(T0 + 2000, 101, 0.5, '2'));
    const rollover = builder.pushTrade(trade(T1 + 1000, 102, 2, '3'));
    expect(rollover).toEqual([bar(T1, 102, 102, 102, 102, 2, true)]);
    expect(builder.lastClosedBarTime).toBe(T0);
    expect(builder.reconcileClosed(bar(T0, 100, 101, 99.5, 100.5, 12.5)))
      .toEqual([bar(T0, 100, 101, 99.5, 100.5, 12.5)]);
    expect(builder.reconcileClosed(bar(T0, 999, 999, 999, 999, 999))).toEqual([]);
  });

  it('reconciles authoritative closed klines without overwriting closed history', () => {
    const builder = new FormingBarBuilder('1m');
    builder.pushTrade(trade(T0 + 1000, 100, 0.25, '1'));
    const authoritative = bar(T0, 100, 101, 99.5, 100.5, 12.5);
    expect(builder.reconcileClosed(authoritative)).toEqual([bar(T0, 100, 101, 99.5, 100.5, 12.5)]);
    // Second confirmation for the same bucket is ignored.
    expect(builder.reconcileClosed(bar(T0, 999, 999, 999, 999, 999))).toEqual([]);
    // Stale trades and stale forming bars from a closed bucket are dropped.
    expect(builder.pushTrade(trade(T0 + 2000, 55, 1, '2'))).toEqual([]);
    expect(builder.forming).toBeNull();
    // Non-monotonic closed bars are dropped.
    expect(builder.reconcileClosed(bar(T0 - 60_000, 1, 2, 1, 2, 1))).toEqual([]);
    // Newer buckets still progress monotonically.
    expect(builder.pushTrade(trade(T1 + 1000, 103, 1, '3'))).toEqual([
      bar(T1, 103, 103, 103, 103, 1, true),
    ]);
  });

  it('ignores a late closed kline older than an already emitted bucket', () => {
    const builder = new FormingBarBuilder('1m');
    builder.pushTrade(trade(T1 + 1000, 103, 1, '1'));
    expect(builder.reconcileClosed(bar(T0, 100, 101, 99.5, 100.5, 12.5))).toEqual([]);
    expect(builder.forming).toEqual(bar(T1, 103, 103, 103, 103, 1, true));
  });

  it('rejects invalid trades and non-UTC timeframes', () => {
    const builder = new FormingBarBuilder('1m');
    expect(() => builder.pushTrade({ time: T0, price: Number.NaN, size: 1 })).toThrow(DataValidationError);
    expect(() => builder.pushTrade({ time: T0, price: 100, size: -1 })).toThrow(DataValidationError);
    expect(() => builder.reconcileClosed(bar(T0, Number.POSITIVE_INFINITY, 1, 1, 1, 1))).toThrow(DataValidationError);
    expect(() => new FormingBarBuilder('100T')).toThrow(DataValidationError);
  });

  it('bounds retained trades and trade ids without invalidating the forming bar', () => {
    const builder = new FormingBarBuilder('1m', { maxTradesPerBucket: 4, maxSeenIds: 4 });
    let last: Bar | null = null;
    for (let i = 0; i < 20; i++) {
      const emitted = builder.pushTrade(trade(T0 + 1000 + i, 100 + i * 0.1, 1, `id-${i}`));
      if (emitted.length > 0) last = emitted[emitted.length - 1] as Bar;
    }
    expect(last?.time).toBe(T0);
    expect(last?.forming).toBe(true);
    expect(Number.isFinite(last?.volume ?? Number.NaN)).toBe(true);
    expect(last?.volume).toBe(20);
    expect(last?.open).toBeCloseTo(100, 6);
    expect(last?.close).toBeCloseTo(101.9, 6);
    // Evicted ids are no longer deduped, but duplicate recent ids are.
    const before = builder.forming?.volume;
    expect(builder.pushTrade(trade(T0 + 1000 + 19, 101.9, 1, 'id-19'))).toEqual([]);
    expect(builder.forming?.volume).toBe(before);
  });

  it('aligns month buckets using UTC calendar boundaries', () => {
    const builder = new FormingBarBuilder('1M');
    const open = Date.UTC(2027, 0, 1);
    expect(builder.pushTrade(trade(open + 1000, 100, 1, '1'))?.[0]?.time).toBe(open);
    expect(builder.pushTrade(trade(Date.UTC(2027, 1, 1), 101, 1, '2'))).toEqual([
      bar(Date.UTC(2027, 1, 1), 101, 101, 101, 101, 1, true),
    ]);
  });
});

describe('KlineReconciler', () => {
  const oneMinute = { code: '1m', timeframe: parseTimeframe('1m') };

  it('closes a target bucket when a successor native bucket arrives', () => {
    const reconciler = new KlineReconciler('1m', oneMinute);
    const first = reconciler.push(bar(T0, 100, 101, 99.5, 100.5, 12.5, true));
    expect(first.closed).toEqual([]);
    expect(first.forming).toEqual(bar(T0, 100, 101, 99.5, 100.5, 12.5, true));

    const second = reconciler.push(bar(T1, 100.5, 102, 100, 101.5, 15, true));
    expect(second.closed).toEqual([bar(T0, 100, 101, 99.5, 100.5, 12.5)]);
    expect(second.forming).toEqual(bar(T1, 100.5, 102, 100, 101.5, 15, true));
  });

  it('closes immediately on an explicit forming:false flag and ignores stale snapshots', () => {
    const reconciler = new KlineReconciler('1m', oneMinute);
    const first = reconciler.push(bar(T0, 100, 101, 99.5, 100.5, 12.5, true));
    expect(first.forming?.forming).toBe(true);
    const explicit = reconciler.push(bar(T0, 100, 101, 99.5, 100.5, 12.5, false));
    expect(explicit.closed).toEqual([bar(T0, 100, 101, 99.5, 100.5, 12.5)]);
    expect(explicit.forming).toBeNull();
    const stale = reconciler.push(bar(T0 - 60_000, 1, 2, 1, 2, 1, true));
    expect(stale.closed).toEqual([]);
    expect(stale.forming).toBeNull();
  });

  it('aggregates finer native candles into larger target buckets', () => {
    const reconciler = new KlineReconciler('2m', { code: '1m', timeframe: parseTimeframe('1m') });
    const a = reconciler.push(bar(T0, 100, 100.5, 100, 100.5, 12.5, true));
    expect(a.forming).toEqual(bar(T0, 100, 100.5, 100, 100.5, 12.5, true));
    const b = reconciler.push(bar(T1, 100.5, 101.5, 100.5, 101.5, 15, true));
    expect(b.forming).toEqual(bar(T0, 100, 101.5, 100, 101.5, 27.5, true));
    const c = reconciler.push(bar(T2, 101.5, 102, 101.5, 102, 18.25, true));
    expect(c.closed).toEqual([bar(T0, 100, 101.5, 100, 101.5, 27.5)]);
    expect(c.forming).toEqual(bar(T2, 101.5, 102, 101.5, 102, 18.25, true));
  });

  it('rejects a native interval coarser than the target', () => {
    expect(() => new KlineReconciler('1m', { code: '5m', timeframe: parseTimeframe('5m') }))
      .toThrow(DataValidationError);
  });
});

describe('review regressions: provisional close override, hostile numerics and bounded ACK set', () => {
  it('allows authoritative kline close to replace a provisional trade-rollover close', () => {
    const builder = new FormingBarBuilder('1m');
    expect(builder.pushTrade(trade(T0 + 1000, 100.5, 0.25, '1'))).toEqual([
      bar(T0, 100.5, 100.5, 100.5, 100.5, 0.25, true),
    ]);
    expect(builder.pushTrade(trade(T1 + 1000, 102, 2, '2'))).toEqual([
      bar(T1, 102, 102, 102, 102, 2, true),
    ]);
    expect(builder.lastClosedBarTime).toBe(T0);

    // Authoritative kline close for T0 arrives after forming T1 already advanced.
    expect(builder.reconcileClosed(bar(T0, 100, 101, 99.5, 100.5, 12.5))).toEqual([
      bar(T0, 100, 101, 99.5, 100.5, 12.5),
    ]);
    expect(builder.lastClosedBarTime).toBe(T0);
    // Duplicate authoritative confirmation is suppressed.
    expect(builder.reconcileClosed(bar(T0, 999, 999, 999, 999, 999))).toEqual([]);
    // Stale trades and forming advances for T0 are suppressed.
    expect(builder.pushTrade(trade(T0 + 2000, 50, 5, '3'))).toEqual([]);
    expect(builder.pushTrade(trade(T1 + 2000, 103, 1, '4'))).toEqual([
      bar(T1, 102, 103, 102, 103, 3, true),
    ]);
  });

  it('rejects out-of-range hostile numeric trades and bars', () => {
    const builder = new FormingBarBuilder('1m');
    expect(() => builder.pushTrade({ time: T0, price: 100, size: 1e308 })).toThrow(DataValidationError);
    expect(() => builder.pushTrade({ time: 1e20, price: 100, size: 1 })).toThrow(DataValidationError);
    expect(() => builder.reconcileClosed(bar(T0, 100, 101, 99, 100, 1e308))).toThrow(DataValidationError);
    expect(builder.forming).toBeNull();
  });

  it('bounds explicitlyClosed flags against late and duplicate close notifications', () => {
    const reconciler = new KlineReconciler('1m', { code: '1m', timeframe: parseTimeframe('1m') });
    reconciler.push(bar(T0, 100, 101, 99.5, 100.5, 12.5, false));
    expect(reconciler.explicitCloseCount).toBe(0);
    // Late/duplicate flags for already sealed buckets are ignored or pruned.
    for (let i = 0; i < 500; i++) reconciler.push(bar(T0 - i * 60_000, 1, 2, 1, 2, 1, false));
    expect(reconciler.explicitCloseCount).toBeLessThanOrEqual(256);
  });
});