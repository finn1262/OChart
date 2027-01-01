import type { Bar } from '../shared/types.js';
import { DataValidationError, validateBar } from './aggregation.js';

export interface SeriesStoreOptions {
  /** Maximum number of bars retained (closed plus forming). */
  readonly maxBars?: number;
}

/** Compares the market-data fields of two bars, ignoring object identity. */
export function barsEqual(a: Bar, b: Bar): boolean {
  return a.time === b.time
    && a.open === b.open && a.high === b.high && a.low === b.low && a.close === b.close
    && a.volume === b.volume && Boolean(a.forming) === Boolean(b.forming);
}

/**
 * Ordered bar history with a strictly ascending unique time series.
 *
 * The single forming bar lives outside closed history: it is updated idempotently
 * by `upsertForming` and finalized exactly once by `finalize`.
 */
export class SeriesStore {
  private closedBars: Bar[] = [];
  private formingBar: Bar | null = null;
  private readonly limit: number;

  constructor(options: SeriesStoreOptions = {}) {
    const maxBars = options.maxBars ?? 100_000;
    if (!Number.isSafeInteger(maxBars) || maxBars < 2) {
      throw new DataValidationError('maxBars must be an integer >= 2');
    }
    this.limit = maxBars;
  }

  get closed(): readonly Bar[] { return this.closedBars; }
  get forming(): Bar | null { return this.formingBar; }
  get size(): number { return this.closedBars.length + (this.formingBar === null ? 0 : 1); }
  get firstTime(): number | null { return this.closedBars[0]?.time ?? this.formingBar?.time ?? null; }
  get lastTime(): number | null { return this.formingBar?.time ?? this.closedBars[this.closedBars.length - 1]?.time ?? null; }

  /** Returns closed bars followed by the forming bar (if any). */
  all(): readonly Bar[] {
    return this.formingBar === null ? this.closedBars : [...this.closedBars, this.formingBar];
  }

  /** Replaces closed history with validated, strictly ascending unique bars. */
  setClosedBars(bars: readonly Bar[]): void {
    for (let i = 0; i < bars.length; i++) {
      validateBar(bars[i] as Bar, i);
      if (bars[i]?.forming) throw new DataValidationError('Forming bars cannot be stored in closed history');
      if (i > 0 && (bars[i] as Bar).time <= (bars[i - 1] as Bar).time) {
        throw new DataValidationError('Closed bars must have strictly ascending unique times');
      }
    }
    this.closedBars = [...bars];
    this.formingBar = null;
    this.evict();
  }

  /** Idempotently inserts or replaces the provisional bar for its bucket. */
  upsertForming(bar: Bar): Bar {
    validateBar(bar, 0);
    if (!bar.forming) throw new DataValidationError('upsertForming requires a forming bar');
    const lastClosed = this.closedBars[this.closedBars.length - 1];
    if (lastClosed !== undefined && bar.time <= lastClosed.time) {
      throw new DataValidationError('Forming bar cannot be older than or equal to closed history');
    }
    if (this.formingBar !== null && this.formingBar.time !== bar.time) {
      throw new DataValidationError('A different forming bucket is already active; finalize it first');
    }
    const frozen = Object.freeze({ ...bar, forming: true as const });
    this.formingBar = frozen;
    this.evict();
    return frozen;
  }

  /**
   * Moves the active forming bar into closed history exactly once.
   * Returns false for an idempotent repeat of an already-finalized identical bar.
   */
  finalize(bar: Bar): boolean {
    validateBar(bar, 0);
    if (bar.forming) throw new DataValidationError('finalize requires a closed bar');
    const lastClosed = this.closedBars[this.closedBars.length - 1];
    if (lastClosed !== undefined && bar.time <= lastClosed.time) {
      if (bar.time === lastClosed.time && barsEqual({ ...lastClosed, forming: false }, bar)) return false;
      throw new DataValidationError('Cannot rewrite already closed history');
    }
    if (this.formingBar === null || this.formingBar.time !== bar.time) {
      throw new DataValidationError('No matching forming bar to finalize');
    }
    this.formingBar = null;
    this.closedBars.push(Object.freeze({ ...bar, forming: false }));
    this.evict();
    return true;
  }

  /** Drops all bars strictly older than `time`. */
  evictBefore(time: number): void {
    if (!Number.isFinite(time)) throw new DataValidationError('Eviction time must be finite');
    while (this.closedBars.length > 0 && (this.closedBars[0] as Bar).time < time) this.closedBars.shift();
    if (this.formingBar !== null && this.formingBar.time < time) this.formingBar = null;
  }

  clear(): void {
    this.closedBars = [];
    this.formingBar = null;
  }

  private evict(): void {
    const overflow = this.size - this.limit;
    if (overflow <= 0) return;
    this.closedBars.splice(0, overflow);
    if (this.closedBars.length === 0 && this.formingBar !== null) this.formingBar = null;
  }
}