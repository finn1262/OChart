import type { Bar, Timeframe, Trade } from '../shared/types.js';
import { bucketEndMs, bucketOpenMs, formatTimeframe, timeframeMs } from './timeframes.js';
import type { BucketAnchor, RangeTimeframe } from './timeframes.js';

/** Result of an aggregation, with the provisional current bucket kept separate from closed history. */
export interface AggregationResult {
  readonly closed: readonly Bar[];
  readonly forming: Bar | null;
}

export interface AggregateOptions {
  /** Reference wall clock in epoch ms; buckets ending after `now` are forming. */
  readonly now?: number;
  /** Declared timeframe of input bars for `aggregateBars`; prevents inventing smaller bars. */
  readonly sourceTimeframe?: Timeframe;
  /** Venue calendar anchor for day/week/month buckets (defaults to UTC / Monday weeks). */
  readonly anchor?: BucketAnchor;
}

/** Explicit error for invalid market data or impossible timeframe conversions. */
export class DataValidationError extends Error {
  override readonly name = 'DataValidationError';
}

function assertNumber(value: number, label: string): void {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    throw new DataValidationError(`${label} must be finite`);
  }
}

/** Validates one trade's numeric fields. Array order/duplicates are checked by callers. */
export function validateTrade(trade: Trade, index = 0): void {
  assertNumber(trade.time, `Trade[${index}].time`);
  assertNumber(trade.price, `Trade[${index}].price`);
  assertNumber(trade.size, `Trade[${index}].size`);
  if (!Number.isInteger(trade.time) || trade.time < 0) {
    throw new DataValidationError(`Trade[${index}].time must be a non-negative epoch ms integer`);
  }
  if (trade.price <= 0) throw new DataValidationError(`Trade[${index}].price must be positive`);
  if (trade.size < 0) throw new DataValidationError(`Trade[${index}].size must be non-negative`);
}

/** Validates one bar's OHLCV invariants. */
export function validateBar(bar: Bar, index = 0): void {
  assertNumber(bar.time, `Bar[${index}].time`);
  assertNumber(bar.open, `Bar[${index}].open`);
  assertNumber(bar.high, `Bar[${index}].high`);
  assertNumber(bar.low, `Bar[${index}].low`);
  assertNumber(bar.close, `Bar[${index}].close`);
  assertNumber(bar.volume, `Bar[${index}].volume`);
  if (!Number.isInteger(bar.time) || bar.time < 0) {
    throw new DataValidationError(`Bar[${index}].time must be a non-negative epoch ms integer`);
  }
  if (bar.open <= 0 || bar.high <= 0 || bar.low <= 0 || bar.close <= 0) {
    throw new DataValidationError(`Bar[${index}] prices must be positive`);
  }
  if (bar.high < Math.max(bar.open, bar.close) || bar.low > Math.min(bar.open, bar.close)) {
    throw new DataValidationError(`Bar[${index}] high/low must enclose open and close`);
  }
  if (bar.volume < 0) throw new DataValidationError(`Bar[${index}].volume must be non-negative`);
}

function assertAscending(times: readonly number[], kind: string, strict = true): void {
  for (let i = 1; i < times.length; i++) {
    const prev = times[i - 1] as number;
    const curr = times[i] as number;
    if (strict ? curr <= prev : curr < prev) {
      throw new DataValidationError(`${kind} timestamps must be strictly ascending and unique (${prev} -> ${curr} at ${i})`);
    }
  }
}

interface BucketAccumulator {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}

function appendToBucket(bucket: BucketAccumulator, price: number, size: number): void {
  if (price > bucket.high) bucket.high = price;
  if (price < bucket.low) bucket.low = price;
  bucket.close = price;
  bucket.volume += size;
}

function toBar(bucket: BucketAccumulator, forming: boolean): Bar {
  return Object.freeze({
    time: bucket.time,
    open: bucket.open,
    high: bucket.high,
    low: bucket.low,
    close: bucket.close,
    volume: bucket.volume,
    ...(forming ? { forming: true } : {}),
  });
}

/**
 * Builds tick bars by trade count and UTC-aligned time bars from raw trades.
 *
 * Time-based buckets whose end is after `options.now` (default: current wall clock)
 * are returned as the single `forming` bar; all earlier buckets are closed.
 * Tick-count groups smaller than the configured count are provisional.
 */
export function aggregateTrades(
  trades: readonly Trade[],
  timeframe: Timeframe,
  options: AggregateOptions = {},
): AggregationResult {
  for (let i = 0; i < trades.length; i++) validateTrade(trades[i] as Trade, i);
  assertAscending(trades.map((t) => t.time), 'Trade');

  if (trades.length === 0) return Object.freeze({ closed: [], forming: null });
  const now = options.now ?? Date.now();

  if (timeframe.unit === 'ticks') {
    const closed: Bar[] = [];
    let bucket: BucketAccumulator | null = null;
    let count = 0;
    for (const trade of trades) {
      if (bucket === null) {
        bucket = { time: trade.time, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size };
        count = 1;
      } else {
        appendToBucket(bucket, trade.price, trade.size);
        count++;
      }
      if (count === timeframe.value) {
        closed.push(toBar(bucket, false));
        bucket = null;
        count = 0;
      }
    }
    return { closed, forming: bucket === null ? null : toBar(bucket, true) };
  }

  const closed: Bar[] = [];
  let current: BucketAccumulator | null = null;
  let currentEnd = 0;
  for (const trade of trades) {
    const open = bucketOpenMs(trade.time, timeframe, options.anchor);
    if (current === null || open !== current.time) {
      // Only the tail bucket can be provisional; earlier buckets are always closed.
      if (current !== null) closed.push(toBar(current, false));
      current = { time: open, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size };
      currentEnd = bucketEndMs(open, timeframe, options.anchor);
    } else {
      appendToBucket(current, trade.price, trade.size);
    }
  }
  if (current === null) return Object.freeze({ closed: [], forming: null });
  if (currentEnd > now) return { closed, forming: toBar(current, true) };
  closed.push(toBar(current, false));
  return { closed, forming: null };
}

/**
 * Aggregates complete, strictly smaller bars into larger UTC-aligned buckets.
 *
 * Forming input bars are rejected. If `sourceTimeframe` is declared (or inferred from
 * the minimum spacing between input bars), it must be strictly smaller than the target;
 * larger or equal bars are never subdivided and no ticks are invented.
 */
export function aggregateBars(
  bars: readonly Bar[],
  timeframe: Timeframe,
  options: AggregateOptions = {},
): AggregationResult {
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i] as Bar;
    validateBar(bar, i);
    if (bar.forming) throw new DataValidationError(`Forming bar at index ${i} cannot be aggregated as closed input`);
  }
  assertAscending(bars.map((b) => b.time), 'Bar');

  // Calendar months have no fixed ms; the shortest calendar month bounds valid source bars.
  const targetMs = timeframeMs(timeframe)
    ?? (timeframe.unit === 'months' ? 28 * 86_400_000 : null);
  if (targetMs === null) {
    throw new DataValidationError(`Cannot aggregate closed bars into ${formatTimeframe(timeframe)}`);
  }

  let sourceMs: number;
  if (options.sourceTimeframe !== undefined) {
    const declared = timeframeMs(options.sourceTimeframe);
    if (declared === null) {
      throw new DataValidationError(`Source timeframe ${formatTimeframe(options.sourceTimeframe)} has no fixed UTC duration`);
    }
    sourceMs = declared;
  } else {
    let minDelta = Number.POSITIVE_INFINITY;
    for (let i = 1; i < bars.length; i++) minDelta = Math.min(minDelta, (bars[i] as Bar).time - (bars[i - 1] as Bar).time);
    sourceMs = minDelta;
  }
  if (!Number.isFinite(sourceMs) || sourceMs <= 0 || sourceMs >= targetMs) {
    throw new DataValidationError('Cannot invent smaller bars from larger or equal candles');
  }

  const now = options.now ?? Date.now();
  const closed: Bar[] = [];
  let current: BucketAccumulator | null = null;
  let currentEnd = 0;
  for (const bar of bars) {
    const open = bucketOpenMs(bar.time, timeframe, options.anchor);
    if (bucketOpenMs(bar.time + sourceMs - 1, timeframe, options.anchor) !== open) {
      throw new DataValidationError(`Bar at ${bar.time} crosses ${formatTimeframe(timeframe)} bucket boundaries`);
    }
    if (current === null || open !== current.time) {
      if (current !== null) closed.push(toBar(current, false));
      current = { ...bar, time: open };
      currentEnd = bucketEndMs(open, timeframe, options.anchor);
    } else {
      if (bar.high > current.high) current.high = bar.high;
      if (bar.low < current.low) current.low = bar.low;
      current.close = bar.close;
      current.volume += bar.volume;
    }
  }
  if (current === null) return Object.freeze({ closed: [], forming: null });
  if (currentEnd > now) return { closed, forming: toBar(current, true) };
  closed.push(toBar(current, false));
  return { closed, forming: null };
}
/**
 * Stateful aggregator for streaming native venue candles into a forming target
 * timeframe bucket, emitting the previous target bucket as closed on advance.
 */
export class LiveBarAggregator {
  private current: BucketAccumulator | null = null;
  private readonly sourceMs: number;
  private readonly anchor: BucketAnchor | undefined;

  constructor(private readonly target: Timeframe, private readonly source: Timeframe, anchor?: BucketAnchor) {
    const targetMs = timeframeMs(target) ?? (target.unit === 'months' ? 28 * 86_400_000 : null);
    const sourceMs = timeframeMs(source);
    if (targetMs === null || sourceMs === null || sourceMs >= targetMs) {
      throw new DataValidationError(`Cannot stream ${formatTimeframe(source)} into ${formatTimeframe(target)}`);
    }
    this.sourceMs = sourceMs;
    this.anchor = anchor;
  }

  /** Returns the closed previous bucket and/or the updated forming target bucket. */
  push(bar: Bar): Bar[] {
    validateBar(bar, 0);
    if (bar.forming === true) throw new DataValidationError('Forming bar cannot be aggregated as closed input');
    const open = bucketOpenMs(bar.time, this.target, this.anchor);
    if (bucketOpenMs(bar.time + this.sourceMs - 1, this.target, this.anchor) !== open) {
      throw new DataValidationError(`Native bar at ${bar.time} crosses ${formatTimeframe(this.target)} bucket boundaries`);
    }
    const out: Bar[] = [];
    if (this.current === null || this.current.time !== open) {
      if (this.current !== null) out.push(toBar(this.current, false));
      this.current = { time: open, open: bar.open, high: bar.high, low: bar.low, close: bar.close, volume: bar.volume };
    } else {
      if (bar.high > this.current.high) this.current.high = bar.high;
      if (bar.low < this.current.low) this.current.low = bar.low;
      this.current.close = bar.close;
      this.current.volume += bar.volume;
    }
    out.push(toBar(this.current, true));
    return out;
  }
}
export interface RangeAggregateOptions {
  readonly minTick?: number | undefined;
}

/**
 * Stateful trade-derived range aggregator (1R..1000R).
 *
 * A bar opens at the first trade price (`reference`) and closes as soon as a
 * trade reaches or crosses `timeframe.value * minTick` above or below that
 * reference (relative tolerance 1e-9 absorbs decimal rounding). The triggering
 * trade is included in the closing bar and becomes the open of the next bar.
 * Range bars are never synthesized from candles. Because closed bar timestamps
 * must be strictly ascending and unique, a bar whose first trade shares the
 * millisecond of the previous closed bar's open time has its stored open time
 * nudged forward by one millisecond.
 */
export class LiveRangeAggregator {
  private current: BucketAccumulator | null = null;
  private lastClosedTime = -1;
  private lastTradeTime = -1;
  private readonly threshold: number;

  constructor(private readonly target: RangeTimeframe, options: RangeAggregateOptions = {}) {
    if (target.unit !== 'ranges') {
      throw new DataValidationError(`LiveRangeAggregator requires a range timeframe, got ${target.id}`);
    }
    const minTick = options.minTick ?? 1;
    if (!Number.isFinite(minTick) || minTick <= 0) {
      throw new DataValidationError('minTick must be finite and positive');
    }
    this.threshold = target.value * minTick;
    if (!Number.isFinite(this.threshold) || this.threshold <= 0) {
      throw new DataValidationError('Range threshold must be finite and positive');
    }
  }

  /** Seeds the active forming bar from preloaded trade-derived history. */
  seedForming(bar: Bar, lastClosedTime = -1): void {
    validateBar(bar, 0);
    if (!bar.forming) throw new DataValidationError('seedForming requires a forming bar');
    if (bar.time <= lastClosedTime) throw new DataValidationError('Forming bar must be newer than closed history');
    this.current = { time: bar.time, open: bar.open, high: bar.high, low: bar.low, close: bar.close, volume: bar.volume };
    this.lastClosedTime = lastClosedTime;
    // Allow a same-millisecond predecessor to a nudged forming bar, drop older trades.
    this.lastTradeTime = bar.time - 1;
  }

  /** Provisional current range bar; never included in closed history. */
  get forming(): Bar | null {
    return this.current === null ? null : toBar(this.current, true);
  }

  get lastClosedBarTime(): number { return this.lastClosedTime; }

  /**
   * Consumes one trade and returns zero or one newly closed range bar.
   * The triggering trade is included in the closing bar and opens the next bar.
   * Trades older than the last accepted trade are dropped so closed history cannot be rewritten.
   */
  pushTrade(trade: Trade): Bar[] {
    validateTrade(trade, 0);
    if (trade.time < this.lastTradeTime) return [];
    this.lastTradeTime = trade.time;
    const reference = this.current?.open ?? trade.price;
    const tolerance = 1e-9 * Math.max(Math.abs(trade.price), Math.abs(reference), this.threshold);
    const reached = Math.abs(trade.price - reference) + tolerance >= this.threshold;
    if (this.current === null) {
      const time = trade.time <= this.lastClosedTime ? this.lastClosedTime + 1 : trade.time;
      this.current = { time, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size };
      return [];
    }
    appendToBucket(this.current, trade.price, trade.size);
    if (!Number.isFinite(this.current.volume)) throw new DataValidationError('Range bar volume overflow');
    if (!reached) return [];
    const finished = toBar(this.current, false);
    validateBar(finished, 0);
    this.lastClosedTime = finished.time;
    const nextTime = trade.time <= this.lastClosedTime ? this.lastClosedTime + 1 : trade.time;
    this.current = { time: nextTime, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size };
    return [finished];
  }
}

/**
 * Builds deterministic range bars (1R..1000R) from raw trades.
 * Uses the same state machine as `LiveRangeAggregator` so batch and streaming
 * results agree exactly.
 */
export function aggregateRangeBars(
  trades: readonly Trade[],
  timeframe: RangeTimeframe,
  options: RangeAggregateOptions = {},
): AggregationResult {
  for (let i = 0; i < trades.length; i++) validateTrade(trades[i] as Trade, i);
  // Several trades can share one millisecond on a fast venue; output bar times are nudged to stay unique.
  assertAscending(trades.map((t) => t.time), 'Trade', false);
  const aggregator = new LiveRangeAggregator(timeframe, options);
  const closed: Bar[] = [];
  for (const trade of trades) closed.push(...aggregator.pushTrade(trade));
  return { closed, forming: aggregator.forming };
}

/** Stateful tick-count aggregator for streaming trades into 1T..1000T bars. */
export class LiveTickAggregator {
  private current: BucketAccumulator | null = null;
  private count = 0;
  private lastClosedTime = -1;
  private lastTradeTime = -1;

  constructor(private readonly target: Timeframe) {
    if (target.unit !== 'ticks') {
      throw new DataValidationError(`LiveTickAggregator requires a tick timeframe, got ${formatTimeframe(target)}`);
    }
  }

  /** Provisional current tick bar; never included in closed history. */
  get forming(): Bar | null {
    return this.current === null ? null : toBar(this.current, true);
  }

  get lastClosedBarTime(): number { return this.lastClosedTime; }

  /**
   * Consumes one trade and returns zero or one newly closed tick bar.
   * Trades older than the last accepted trade are dropped so closed history cannot be rewritten.
   */
  pushTrade(trade: Trade): Bar[] {
    validateTrade(trade, 0);
    if (trade.time < this.lastTradeTime) return [];
    this.lastTradeTime = trade.time;
    if (this.current !== null && this.current.time <= this.lastClosedTime) {
      this.current = null;
      this.count = 0;
    }
    if (this.current === null) {
      const time = trade.time <= this.lastClosedTime ? this.lastClosedTime + 1 : trade.time;
      this.current = { time, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size };
      this.count = 1;
    } else {
      appendToBucket(this.current, trade.price, trade.size);
      if (!Number.isFinite(this.current.volume)) throw new DataValidationError('Tick bar volume overflow');
      this.count++;
    }
    if (this.count === this.target.value) {
      const closed = toBar(this.current, false);
      validateBar(closed, 0);
      this.lastClosedTime = closed.time;
      this.current = null;
      this.count = 0;
      return [closed];
    }
    return [];
  }
}