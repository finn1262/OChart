import { describe, expect, it } from 'vitest';
import type { Bar, Trade } from '../../src/shared/types.js';
import { aggregateBars, aggregateTrades } from '../../src/data/aggregation.js';
import { detectGaps, mergeBackfill } from '../../src/data/gap.js';
import { SeriesStore } from '../../src/data/series.js';
import { parseTimeframe } from '../../src/data/timeframes.js';

/** Deterministic LCG so property tests never depend on Math.random. */
function pseudoRandom(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 4294967296;
  };
}

const MIN = 60_000;

describe('aggregation and reconnect properties', () => {
  it('preserves OHLCV and ordering invariants across random trade sequences', () => {
    const rand = pseudoRandom(152_153);
    for (let trial = 0; trial < 25; trial++) {
      const trades: Trade[] = [];
      let time = Date.UTC(2023, 0, 1) + Math.floor(rand() * MIN);
      let price = 100;
      for (let i = 0; i < 40; i++) {
        price = Math.max(1, Math.round((price + (rand() - 0.5) * 4) * 100) / 100);
        trades.push({ time, price, size: Math.round(rand() * 500) / 100 });
        time += 1 + Math.floor(rand() * 45_000);
      }
      for (const id of ['2T', '1s', '15s', '1m', '5m']) {
        const tf = parseTimeframe(id);
        const result = aggregateTrades(trades, tf, { now: Number.POSITIVE_INFINITY });
        const all = [...result.closed, ...(result.forming === null ? [] : [result.forming])];
        expect(all.length).toBeGreaterThan(0);
        expect(result.forming === null || result.forming.forming === true).toBe(true);
        expect(result.closed.every((b) => !b.forming)).toBe(true);
        for (let i = 1; i < all.length; i++) {
          expect((all[i] as Bar).time).toBeGreaterThan((all[i - 1] as Bar).time);
        }
        expect(all.reduce((sum, b) => sum + b.volume, 0)).toBeCloseTo(trades.reduce((sum, t) => sum + t.size, 0), 9);
        for (const bar of all) {
          const inBucket = trades.filter((t) => (tf.unit === 'ticks'
            ? t.time >= bar.time
            : Math.floor(t.time / (tf.value * (tf.unit === 'seconds' ? 1000 : MIN))) * (tf.value * (tf.unit === 'seconds' ? 1000 : MIN)) === bar.time));
          const expected = tf.unit === 'ticks'
            ? trades.slice(trades.findIndex((t) => t.time === bar.time), trades.findIndex((t) => t.time === bar.time) + tf.value)
            : inBucket;
          if (expected.length > 0) {
            expect(bar.high).toBe(Math.max(...expected.map((t) => t.price)));
            expect(bar.low).toBe(Math.min(...expected.map((t) => t.price)));
            expect(bar.close).toBe((expected[expected.length - 1] as Trade).price);
            expect(bar.open).toBe((expected[0] as Trade).price);
          }
        }
      }
    }
  });

  it('produces identical higher timeframes from raw trades and from complete smaller bars', () => {
    const rand = pseudoRandom(999);
    const trades: Trade[] = [];
    let time = Date.UTC(2023, 0, 1);
    for (let i = 0; i < 120; i++) {
      trades.push({ time, price: 100 + rand() * 20, size: rand() * 10 });
      time += 1000 + Math.floor(rand() * 4000);
    }
    const fromTrades = aggregateTrades(trades, parseTimeframe('5m'), { now: Number.POSITIVE_INFINITY }).closed;
    const m1 = aggregateTrades(trades, parseTimeframe('1m'), { now: Number.POSITIVE_INFINITY }).closed;
    const fromBars = aggregateBars(m1, parseTimeframe('5m'), {
      sourceTimeframe: parseTimeframe('1m'),
      now: Number.POSITIVE_INFINITY,
    }).closed;
    expect(fromBars).toEqual(fromTrades);
  });

  it('recovers from reconnect gaps with backfill without duplicates or history rewrites', () => {
    const rand = pseudoRandom(42);
    const tf = parseTimeframe('1m');
    const start = Date.UTC(2023, 0, 1);
    const all: Bar[] = Array.from({ length: 60 }, (_, i) => ({
      time: start + i * MIN, open: 100, high: 101 + rand(), low: 99, close: 100.5, volume: rand() * 10,
    }));
    const initial = all.filter((_, i) => i < 20 || i > 45);
    expect(detectGaps(initial, tf)).toEqual([{ from: start + 20 * MIN, to: start + 46 * MIN, missing: 26 }]);
    const backfill = all.slice(20, 46);
    const merged = mergeBackfill(initial, backfill, tf, 'existing-wins');
    const store = new SeriesStore();
    store.setClosedBars(merged.bars);
    expect(store.closed).toEqual(all);
    expect(detectGaps(store.closed, tf)).toEqual([]);
    expect(new Set(store.closed.map((b) => b.time)).size).toBe(60);
  });
});