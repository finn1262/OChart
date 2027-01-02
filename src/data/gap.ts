import type { Bar, Timeframe } from '../shared/types.js';
import { DataValidationError, validateBar } from './aggregation.js';
import { bucketEndMs, bucketOpenMs, type BucketAnchor } from './timeframes.js';

/** Conflict resolution applied when a backfill bar conflicts with an existing closed bar. */
export type ConflictPolicy = 'existing-wins' | 'incoming-wins' | 'reject';

/** A contiguous run of missing UTC-aligned bucket opens. */
export interface GapRange {
  readonly from: number;
  readonly to: number;
  readonly missing: number;
}

export interface BackfillMergeResult {
  readonly bars: readonly Bar[];
  readonly added: number;
  readonly conflicts: number;
  readonly rejected: number;
}

function assertAscendingClosed(bars: readonly Bar[], label: string): void {
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i] as Bar;
    validateBar(bar, i);
    if (bar.forming) throw new DataValidationError(`${label} contains a forming bar`);
    if (i > 0 && bar.time <= (bars[i - 1] as Bar).time) {
      throw new DataValidationError(`${label} must have strictly ascending unique times`);
    }
  }
}

/** Finds contiguous runs of missing bucket opens between the first and last closed bars. */
export function detectGaps(bars: readonly Bar[], timeframe: Timeframe, endTime?: number, anchor?: BucketAnchor): readonly GapRange[] {
  assertAscendingClosed(bars, 'Bars');
  if (timeframe.unit === 'ticks') return [];
  if (bars.length === 0) return [];

  const first = bars[0] as Bar;
  const last = bars[bars.length - 1] as Bar;
  const existing = new Set(bars.map((b) => b.time));
  const cutoff = endTime !== undefined && endTime > last.time
    ? bucketOpenMs(endTime, timeframe, anchor)
    : bucketEndMs(last.time, timeframe, anchor);
  const opens: number[] = [];
  let cursor = bucketOpenMs(first.time, timeframe, anchor);
  while (cursor < cutoff && opens.length < 500_000) {
    if (!existing.has(cursor)) opens.push(cursor);
    cursor = bucketEndMs(cursor, timeframe, anchor);
  }

  const ranges: GapRange[] = [];
  for (const open of opens) {
    const prev = ranges[ranges.length - 1];
    if (prev !== undefined && prev.to === open) {
      ranges[ranges.length - 1] = { from: prev.from, to: bucketEndMs(open, timeframe, anchor), missing: prev.missing + 1 };
    } else {
      ranges.push({ from: open, to: bucketEndMs(open, timeframe, anchor), missing: 1 });
    }
  }
  return ranges;
}

/**
 * Merges backfilled closed bars into an existing closed series without duplicates
 * or silent history rewrites. Conflicts follow the explicit `policy`.
 */
export function mergeBackfill(
  existing: readonly Bar[],
  incoming: readonly Bar[],
  _timeframe: Timeframe,
  policy: ConflictPolicy = 'existing-wins',
): BackfillMergeResult {
  assertAscendingClosed(existing, 'Existing bars');
  assertAscendingClosed(incoming, 'Incoming bars');

  const byTime = new Map<number, Bar>();
  for (const bar of existing) byTime.set(bar.time, Object.freeze(bar.forming ? { ...bar, forming: false } : { ...bar }));

  let added = 0;
  let conflicts = 0;
  let rejected = 0;
  for (const bar of incoming) {
    const current = byTime.get(bar.time);
    if (current === undefined) {
      byTime.set(bar.time, Object.freeze(bar.forming ? { ...bar, forming: false } : { ...bar }));
      added++;
      continue;
    }
    if (current.open === bar.open && current.high === bar.high && current.low === bar.low
      && current.close === bar.close && current.volume === bar.volume) continue;
    conflicts++;
    if (policy === 'reject') throw new DataValidationError(`Backfill conflict at ${bar.time}`);
    if (policy === 'incoming-wins') byTime.set(bar.time, Object.freeze(bar.forming ? { ...bar, forming: false } : { ...bar }));
    else rejected++;
  }

  const bars = [...byTime.values()].sort((a, b) => a.time - b.time);
  return { bars, added, conflicts, rejected };
}