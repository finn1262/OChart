import { describe, expect, it } from 'vitest';
import { DataValidationError } from '../../src/data/aggregation.js';
import { detectGaps, mergeBackfill } from '../../src/data/gap.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import type { Bar } from '../../src/shared/types.js';

const MIN = 60_000;
const T0 = Date.UTC(2023, 0, 1);
const bar = (i: number, close = 100 + i): Bar => ({
  time: T0 + i * MIN, open: close, high: close + 1, low: close - 1, close, volume: 2,
});

describe('gap detection and backfill merge', () => {
  it('detects contiguous missing UTC buckets', () => {
    const bars = [bar(0), bar(1), bar(4), bar(5)];
    const gaps = detectGaps(bars, parseTimeframe('1m'));
    expect(gaps).toEqual([{ from: T0 + 2 * MIN, to: T0 + 4 * MIN, missing: 2 }]);
    expect(detectGaps([bar(0), bar(1)], parseTimeframe('1m'))).toEqual([]);
    expect(detectGaps(bars, parseTimeframe('1T'))).toEqual([]);
  });

  it('extends gap detection to an endTime cutoff without flagging the open bucket', () => {
    const gaps = detectGaps([bar(0)], parseTimeframe('1m'), T0 + 3 * MIN + 10_000);
    expect(gaps).toEqual([{ from: T0 + MIN, to: T0 + 3 * MIN, missing: 2 }]);
  });

  it('merges backfill without duplicates or history rewrites by default', () => {
    const existing = [bar(0), bar(1), bar(2)];
    const incoming = [bar(1, 999), bar(3), bar(4)];
    const merged = mergeBackfill(existing, incoming, parseTimeframe('1m'));
    expect(merged.added).toBe(2);
    expect(merged.conflicts).toBe(1);
    expect(merged.rejected).toBe(1);
    expect(merged.bars.map((b) => b.time)).toEqual([T0, T0 + MIN, T0 + 2 * MIN, T0 + 3 * MIN, T0 + 4 * MIN]);
    expect(merged.bars[1]?.close).toBe(101);
  });

  it('honours explicit incoming-wins and reject conflict policies', () => {
    const incoming = [bar(1, 999)];
    const replaced = mergeBackfill([bar(0), bar(1)], incoming, parseTimeframe('1m'), 'incoming-wins');
    expect(replaced.bars[1]?.close).toBe(999);
    expect(replaced.conflicts).toBe(1);
    expect(() => mergeBackfill([bar(0), bar(1)], incoming, parseTimeframe('1m'), 'reject')).toThrow(DataValidationError);
  });

  it('rejects forming, unsorted or duplicate bars in either input', () => {
    expect(() => mergeBackfill([{ ...bar(0), forming: true }], [], parseTimeframe('1m'))).toThrow(/forming bar/i);
    expect(() => mergeBackfill([], [bar(1), bar(0)], parseTimeframe('1m'))).toThrow(/strictly ascending/);
    expect(() => mergeBackfill([], [bar(0), bar(0)], parseTimeframe('1m'))).toThrow(/strictly ascending/);
  });
});