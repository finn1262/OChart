import type { Bar } from '../shared/types.js';

/** Pure live-bar update and quote helpers that avoid copying large bar arrays. */

export const MAX_BARS = 200000;
export const LIVE_TRIM_CHUNK = 1024;

export interface LiveBarResult {
  readonly changed: boolean;
  readonly applied: 'replaced' | 'appended' | 'ignored';
  readonly trimmed: number;
}

export interface PriceQuote {
  readonly lastPrice: number;
  readonly changePercent?: number;
}

export function isFiniteBar(bar: Bar): boolean {
  return Number.isFinite(bar.time) && Number.isFinite(bar.open) &&
    Number.isFinite(bar.high) && Number.isFinite(bar.low) &&
    Number.isFinite(bar.close) && Number.isFinite(bar.volume);
}

function sameBar(a: Bar, b: Bar): boolean {
  return a.time === b.time && a.open === b.open && a.high === b.high &&
    a.low === b.low && a.close === b.close && a.volume === b.volume &&
    Boolean(a.forming) === Boolean(b.forming);
}

/**
 * Mutates the shell-owned bar buffer in place: replaces the forming bar or appends
 * a strictly newer bar. Trims old bars in chunks so steady ticks stay O(1).
 */
export function applyLiveBar(bars: Bar[], bar: Bar, maxBars = MAX_BARS): LiveBarResult {
  if (!isFiniteBar(bar)) return { changed: false, applied: 'ignored', trimmed: 0 };
  const last = bars[bars.length - 1];
  if (last) {
    if (bar.time < last.time) return { changed: false, applied: 'ignored', trimmed: 0 };
    if (bar.time === last.time) {
      if (sameBar(last, bar)) return { changed: false, applied: 'ignored', trimmed: 0 };
      bars[bars.length - 1] = bar;
      return { changed: true, applied: 'replaced', trimmed: 0 };
    }
  }
  // A newer bucket closes the previous forming bar; never keep forming in closed history.
  if (last && last.forming === true) {
    bars[bars.length - 1] = {
      time: last.time, open: last.open, high: last.high,
      low: last.low, close: last.close, volume: last.volume,
    };
  }
  bars.push(bar);
  let trimmed = 0;
  if (bars.length > maxBars + LIVE_TRIM_CHUNK) {
    trimmed = bars.length - maxBars;
    bars.splice(0, trimmed);
  }
  return { changed: true, applied: 'appended', trimmed };
}

/** Minimal chart surface needed for incremental live commits. */
export interface IncrementalChartTarget {
  updateFormingBar(bar: Bar): void;
  setBars(bars: readonly Bar[]): void;
}

export interface IncrementalCommitOptions {
  readonly maxBars?: number;
  /** Force a full setBars commit on refit, layout or history replacement. */
  readonly structural?: boolean;
  /** Shell buffer used for the full setBars fallback. */
  readonly bars?: readonly Bar[];
}

export interface FrameCoalescer {
  readonly pending: boolean;
  schedule(): void;
  flush(): void;
  cancel(): void;
}

/**
 * Applies one incoming live bar to the shell buffer and commits incrementally to the
 * chart controller. Forming replacements and single closed-bucket appends use
 * updateFormingBar (O(1) tail invalidation); trims, empty history and explicit
 * structural changes fall back to setBars.
 */
export function applyLiveBarIncremental(
  target: IncrementalChartTarget,
  bars: Bar[],
  bar: Bar,
  options: IncrementalCommitOptions = {},
): LiveBarResult {
  const update = applyLiveBar(bars, bar, options.maxBars ?? MAX_BARS);
  if (!update.changed) return update;
  if (options.structural === true || update.trimmed > 0 || bars.length === 0) {
    target.setBars(bars);
  } else {
    target.updateFormingBar(bar);
  }
  return update;
}

/**
 * Commits an already-applied live bar to the chart controller (used by frame coalescers
 * where the shell buffer was mutated on message arrival). Falls back to setBars for
 * structural refit/layout changes when the shell buffer is provided.
 *
 * Caller contract: safe only when at most one new bucket has reached the shell buffer
 * since the controller's last commit. A burst spanning multiple new buckets must commit
 * every intermediate closed bar via setBars (see createIncrementalLiveCommitter), or the
 * chart's tail will skip closed history. Trims and gaps use the same setBars fallback.
 */
export function commitLiveBarIncremental(
  target: IncrementalChartTarget,
  bar: Bar,
  options: IncrementalCommitOptions = {},
): 'incremental' | 'full' | 'ignored' {
  if (!isFiniteBar(bar)) return 'ignored';
  if (options.structural === true) {
    if (!options.bars) return 'ignored';
    target.setBars(options.bars);
    return 'full';
  }
  target.updateFormingBar(bar);
  return 'incremental';
}

/**
 * Coalesces a burst of live updates into one commit per animation frame.
 * Frame scheduling is injected by the caller (typically window.requestAnimationFrame);
 * this helper adds no fixed timer wait.
 *
 * The commit callback must handle multi-bucket bursts, trims and gaps with the same
 * setBars fallback as applyLiveBarIncremental; createIncrementalLiveCommitter does this.
 */
export function createFrameCoalescer(
  commit: () => void,
  requestFrame: (callback: () => void) => number,
  cancelFrame: (handle: number) => void,
): FrameCoalescer {
  let handle: number | null = null;
  const invoke = (): void => {
    handle = null;
    commit();
  };
  return {
    get pending(): boolean { return handle !== null; },
    schedule(): void { if (handle === null) handle = requestFrame(invoke); },
    flush(): void {
      if (handle !== null) {
        cancelFrame(handle);
        handle = null;
        commit();
      }
    },
    cancel(): void {
      if (handle !== null) {
        cancelFrame(handle);
        handle = null;
      }
    },
  };
}

export interface IncrementalLiveCommitter {
  readonly bars: Bar[];
  readonly pending: boolean;
  apply(bar: Bar): LiveBarResult;
  flush(): void;
  cancel(): void;
}

/**
 * Frame-coalesced live committer that owns the shell bar buffer and applies the same
 * incremental/full fallback rules as applyLiveBarIncremental across a burst:
 * one forming-bar tick -> updateFormingBar; multiple new buckets, trims, gaps or
 * explicit structural changes -> one setBars commit with all intermediate closed bars.
 */
export function createIncrementalLiveCommitter(
  target: IncrementalChartTarget,
  requestFrame: (callback: () => void) => number,
  cancelFrame: (handle: number) => void,
  maxBars = MAX_BARS,
  initialBars: readonly Bar[] = [],
): IncrementalLiveCommitter {
  const bars: Bar[] = [...initialBars];
  let structural = false;
  let appendedBuckets = 0;
  let latest: Bar | null = null;
  const flush = (): void => {
    if (structural) target.setBars(bars);
    else if (latest) target.updateFormingBar(latest);
    structural = false;
    appendedBuckets = 0;
    latest = null;
  };
  const coalescer = createFrameCoalescer(flush, requestFrame, cancelFrame);
  return {
    bars,
    get pending(): boolean { return coalescer.pending; },
    apply(bar: Bar): LiveBarResult {
      const result = applyLiveBar(bars, bar, maxBars);
      if (!result.changed) return result;
      if (result.applied === 'appended') appendedBuckets++;
      if (result.trimmed > 0 || bars.length === 0 || appendedBuckets > 1) structural = true;
      latest = bar;
      coalescer.schedule();
      return result;
    },
    flush(): void { coalescer.flush(); },
    cancel(): void {
      structural = false;
      appendedBuckets = 0;
      latest = null;
      coalescer.cancel();
    },
  };
}

export function quoteFromBars(bars: readonly Bar[]): PriceQuote | null {
  const last = bars[bars.length - 1];
  if (!last || !Number.isFinite(last.close)) return null;
  const previous = bars[bars.length - 2];
  if (previous && Number.isFinite(previous.close) && previous.close > 0) {
    return {
      lastPrice: last.close,
      changePercent: ((last.close - previous.close) / previous.close) * 100,
    };
  }
  return { lastPrice: last.close };
}
