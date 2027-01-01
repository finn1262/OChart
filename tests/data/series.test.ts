import { describe, expect, it } from 'vitest';
import { DataValidationError } from '../../src/data/aggregation.js';
import { SeriesStore } from '../../src/data/series.js';
import type { Bar } from '../../src/shared/types.js';

const bar = (time: number, close = 100, forming = false): Bar => forming
  ? { time, open: close, high: close + 1, low: close - 1, close, volume: 1, forming: true }
  : { time, open: close, high: close + 1, low: close - 1, close, volume: 1 };

describe('SeriesStore', () => {
  it('enforces strictly ascending unique times in closed history', () => {
    const store = new SeriesStore();
    store.setClosedBars([bar(1000), bar(2000)]);
    expect(store.closed).toHaveLength(2);
    expect(() => store.setClosedBars([bar(1000), bar(1000)])).toThrow(DataValidationError);
    expect(() => store.setClosedBars([bar(2000), bar(1000)])).toThrow(DataValidationError);
    expect(() => store.setClosedBars([{ ...bar(1000), forming: true }])).toThrow(/Forming bars/);
  });

  it('updates forming bars idempotently and never stores them in closed history', () => {
    const store = new SeriesStore();
    store.setClosedBars([bar(1000)]);
    const first = store.upsertForming(bar(2000, 101, true));
    expect(store.closed).toHaveLength(1);
    expect(store.forming).toEqual(first);
    expect(store.upsertForming(bar(2000, 101, true))).toEqual(first);
    const revised = store.upsertForming(bar(2000, 102, true));
    expect(revised.close).toBe(102);
    expect(store.closed).toHaveLength(1);
    expect(() => store.upsertForming(bar(3000, 103, true))).toThrow(/already active/);
  });

  it('finalizes a forming bar exactly once', () => {
    const store = new SeriesStore();
    store.setClosedBars([bar(1000)]);
    store.upsertForming(bar(2000, 101, true));
    expect(store.finalize(bar(2000, 102))).toBe(true);
    expect(store.forming).toBeNull();
    expect(store.closed.map((b) => b.close)).toEqual([100, 102]);
    expect(store.finalize(bar(2000, 102))).toBe(false);
    expect(() => store.finalize(bar(2000, 999))).toThrow(/rewrite/);
    expect(() => store.upsertForming(bar(2000, 103, true))).toThrow(/older than or equal/);
  });

  it('evicts oldest closed bars within the bound', () => {
    const store = new SeriesStore({ maxBars: 3 });
    store.setClosedBars([bar(1000), bar(2000), bar(3000)]);
    store.upsertForming(bar(4000, 104, true));
    expect(store.all().map((b) => b.time)).toEqual([2000, 3000, 4000]);
    store.evictBefore(3000);
    expect(store.all().map((b) => b.time)).toEqual([3000, 4000]);
    store.clear();
    expect(store.size).toBe(0);
  });
});