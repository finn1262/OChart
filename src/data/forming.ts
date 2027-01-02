import type { Bar, Timeframe, Trade } from '../shared/types.js';
import { aggregateBars, DataValidationError, validateBar, validateTrade } from './aggregation.js';
import { bucketEndMs, bucketOpenMs, formatTimeframe, parseTimeframe, timeframeMs, type BucketAnchor } from './timeframes.js';

/** Venue trade with an optional provider-assigned identifier used for deduplication. */
export interface FormingTrade extends Trade {
  readonly id?: string;
}

/** Structural description of a venue-native candle interval. */
export interface KlineSourceInterval {
  readonly code: string;
  readonly timeframe: Timeframe;
}

/** Result of reconciling one native kline/candle snapshot. */
export interface KlineReconcileResult {
  readonly closed: Bar[];
  readonly forming: Bar | null;
}

const DEFAULT_MAX_TRADES_PER_BUCKET = 4096;
const DEFAULT_MAX_SEEN_IDS = 8192;
/** Bounds untrusted provider numerics so aggregation cannot overflow to Infinity. */
const MAX_TRUSTED_TIME_MS = 8_640_000_000_000_000;
const MAX_TRUSTED_VALUE = 1e15;

function assertBoundedTrade(trade: FormingTrade): void {
  validateTrade(trade, 0);
  if (!Number.isSafeInteger(trade.time) || trade.time > MAX_TRUSTED_TIME_MS
    || trade.price > MAX_TRUSTED_VALUE || trade.size > MAX_TRUSTED_VALUE) {
    throw new DataValidationError('Trade fields out of supported range');
  }
}

function assertBoundedBar(bar: Bar): void {
  validateBar(bar, 0);
  if (!Number.isSafeInteger(bar.time) || bar.time > MAX_TRUSTED_TIME_MS
    || bar.open > MAX_TRUSTED_VALUE || bar.high > MAX_TRUSTED_VALUE
    || bar.low > MAX_TRUSTED_VALUE || bar.close > MAX_TRUSTED_VALUE
    || bar.volume > MAX_TRUSTED_VALUE) {
    throw new DataValidationError('Bar fields out of supported range');
  }
}
function asClosedBar(bar: Bar): Bar {
  return {
    time: bar.time,
    open: bar.open,
    high: bar.high,
    low: bar.low,
    close: bar.close,
    volume: bar.volume,
  };
}

function sameBar(a: Bar | null, b: Bar | null): boolean {
  if (a === null || b === null) return a === b;
  return a.time === b.time
    && a.open === b.open
    && a.high === b.high
    && a.low === b.low
    && a.close === b.close
    && a.volume === b.volume
    && Boolean(a.forming) === Boolean(b.forming);
}

function compareTrades(a: FormingTrade, b: FormingTrade): number {
  if (a.time !== b.time) return a.time - b.time;
  const ai = a.id ?? '';
  const bi = b.id ?? '';
  if (ai !== bi) return ai < bi ? -1 : 1;
  if (a.price !== b.price) return a.price - b.price;
  return a.size - b.size;
}

function fingerprint(trade: FormingTrade): string {
  return `${trade.time}|${trade.price}|${trade.size}`;
}

interface BucketState {
  readonly open: number;
  /** Accumulator for trades evicted from `trades` when the bounded window fills. */
  anchor: { open: number; high: number; low: number; close: number; volume: number } | null;
  trades: FormingTrade[];
  fingerprints: Set<string>;
}

function createBucket(trade: FormingTrade, open: number, maxTrades: number): BucketState {
  return {
    open,
    anchor: null,
    trades: maxTrades > 0 ? [trade] : [],
    fingerprints: new Set(trade.id === undefined ? [fingerprint(trade)] : []),
  };
}

function insertSorted(list: FormingTrade[], trade: FormingTrade): void {
  let low = 0;
  let high = list.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (compareTrades(list[mid] as FormingTrade, trade) <= 0) low = mid + 1;
    else high = mid;
  }
  list.splice(low, 0, trade);
}

/**
 * Builds a single UTC-bucket forming bar from a live venue trade stream and
 * reconciles it with authoritative closed klines.
 *
 * Trades may arrive out of order or more than once (duplicate WS frames). Trades
 * carrying a venue id are deduplicated by id; otherwise identical timestamp/price/
 * size tuples in the same bucket are deduplicated. Emitted bars are monotonic in
 * open time, never duplicate an unchanged snapshot, and never rewrite a bucket
 * already emitted or confirmed as closed.
 */
export class FormingBarBuilder {
  private readonly target: Timeframe;
  private readonly anchor: BucketAnchor | undefined;
  private readonly maxTrades: number;
  private readonly maxSeenIds: number;
  private readonly seenIds = new Set<string>();
  private readonly seenIdOrder: string[] = [];
  private bucket: BucketState | null = null;
  private lastEmitted: Bar | null = null;
  private lastClosedTime = -1;
  private provisionalCloseTime = -1;

  constructor(
    timeframe: Timeframe | string,
    options: {
      readonly maxTradesPerBucket?: number;
      readonly maxSeenIds?: number;
      readonly anchor?: BucketAnchor;
    } = {},
  ) {
    this.target = typeof timeframe === 'string' ? parseTimeframe(timeframe) : timeframe;
    if (this.target.unit === 'ticks') {
      throw new DataValidationError(`FormingBarBuilder requires a UTC-aligned timeframe, got ${formatTimeframe(this.target)}`);
    }
    this.anchor = options.anchor;
    this.maxTrades = options.maxTradesPerBucket ?? DEFAULT_MAX_TRADES_PER_BUCKET;
    this.maxSeenIds = options.maxSeenIds ?? DEFAULT_MAX_SEEN_IDS;
  }

  get forming(): Bar | null {
    return this.bucket === null ? null : this.snapshot(this.bucket);
  }

  get lastClosedBarTime(): number { return Math.max(this.lastClosedTime, this.provisionalCloseTime); }
  get lastEmittedBar(): Bar | null { return this.lastEmitted; }

  /** True when trade frames have updated the forming bar for `time`. */
  hasTradeActivity(time: number): boolean {
    return this.bucket !== null && this.bucket.open === time;
  }

  /** Consumes one trade and returns zero or more monotonic bar emissions. */
  pushTrade(trade: FormingTrade): Bar[] {
    assertBoundedTrade(trade);
    const id = trade.id;
    if (id !== undefined) {
      if (this.seenIds.has(id)) return [];
      this.rememberId(id);
    }
    let open: number;
    try {
      open = bucketOpenMs(trade.time, this.target, this.anchor);
    } catch (error) {
      throw new DataValidationError(`Invalid trade timestamp: ${String(error)}`);
    }
    if (this.lastClosedTime >= open || this.provisionalCloseTime >= open) return [];
    if (this.lastEmitted !== null && open < this.lastEmitted.time) return [];

    const out: Bar[] = [];
    if (this.bucket === null) {
      this.bucket = createBucket(trade, open, this.maxTrades);
    } else if (this.bucket.open === open) {
      if (id === undefined && this.bucket.fingerprints.has(fingerprint(trade))) return [];
      this.addToBucket(this.bucket, trade);
    } else if (this.bucket.open > open) {
      return [];
    } else {
      // Trade rollover does not seal the previous bucket as closed: consumers
      // finalise the forming snapshot, while the native kline remains authoritative.
      this.provisionalCloseTime = this.bucket.open;
      this.bucket = createBucket(trade, open, this.maxTrades);
    }
    const forming = this.snapshot(this.bucket);
    if (!sameBar(this.lastEmitted, forming)) {
      this.lastEmitted = forming;
      out.push(forming);
    }
    return out;
  }

  /**
   * Applies an authoritative closed kline for one bucket. Never overwrites an
   * authoritative close, but may replace a provisional trade-rollover close for
   * the same bucket (even if later forming bars have already advanced).
   */
  reconcileClosed(bar: Bar): Bar[] {
    assertBoundedBar(bar);
    const closed = asClosedBar(bar);
    if (this.lastClosedTime >= closed.time) return [];
    const replacement = this.provisionalCloseTime === closed.time;
    if (!replacement && this.lastEmitted !== null && closed.time < this.lastEmitted.time) return [];
    if (this.bucket !== null && closed.time === this.bucket.open) this.bucket = null;
    if (replacement) this.provisionalCloseTime = -1;
    this.lastClosedTime = closed.time;
    if (sameBar(this.lastEmitted, closed)) return [];
    if (replacement && this.lastEmitted !== null && this.lastEmitted.time > closed.time) {
      return [closed];
    }
    this.lastEmitted = closed;
    return [closed];
  }

  private rememberId(id: string): void {
    this.seenIds.add(id);
    this.seenIdOrder.push(id);
    while (this.seenIdOrder.length > this.maxSeenIds) {
      const oldest = this.seenIdOrder.shift();
      if (oldest !== undefined) this.seenIds.delete(oldest);
    }
  }

  private addToBucket(bucket: BucketState, trade: FormingTrade): void {
    insertSorted(bucket.trades, trade);
    if (trade.id === undefined) bucket.fingerprints.add(fingerprint(trade));
    if (this.maxTrades > 0 && bucket.trades.length > this.maxTrades) {
      const oldest = bucket.trades.shift();
      if (oldest !== undefined) {
        if (bucket.anchor === null) {
          bucket.anchor = {
            open: oldest.price,
            high: oldest.price,
            low: oldest.price,
            close: oldest.price,
            volume: oldest.size,
          };
        } else {
          bucket.anchor.high = Math.max(bucket.anchor.high, oldest.price);
          bucket.anchor.low = Math.min(bucket.anchor.low, oldest.price);
          bucket.anchor.volume += oldest.size;
          bucket.anchor.close = oldest.price;
        }
      }
    }
    while (bucket.fingerprints.size > this.maxTrades * 2) {
      const first = bucket.fingerprints.values().next().value;
      if (first === undefined) break;
      bucket.fingerprints.delete(first);
    }
  }

  private snapshot(bucket: BucketState): Bar {
    const anchor = bucket.anchor;
    let open: number;
    let high: number;
    let low: number;
    let close: number;
    let volume: number;
    if (anchor !== null) {
      ({ open, high, low, close, volume } = anchor);
    } else {
      const first = bucket.trades[0];
      if (first === undefined) throw new DataValidationError('Forming bucket has no trades');
      open = first.price;
      high = first.price;
      low = first.price;
      close = first.price;
      volume = 0;
    }
    for (const trade of bucket.trades) {
      if (trade.price > high) high = trade.price;
      if (trade.price < low) low = trade.price;
      close = trade.price;
      volume += trade.size;
    }
    const bar: Bar = { time: bucket.open, open, high, low, close, volume, forming: true };
    assertBoundedBar(bar);
    return bar;
  }
}

/**
 * Reconciles native venue kline/candle snapshots into closed target-timeframe
 * bars plus a provisional fallback bar used until the trade stream updates the
 * bucket. A native bucket is confirmed closed either by an explicit close flag
 * (`forming === false`), or when a strictly newer native bucket begins. Snapshots
 * with `forming === undefined` are treated as unmarked and closed by succession.
 */
export class KlineReconciler {
  private readonly target: Timeframe;
  private readonly native: Timeframe;
  private readonly nativeMs: number | null;
  private readonly anchor: BucketAnchor | undefined;
  private readonly byTarget = new Map<number, Map<number, Bar>>();
  private readonly explicitlyClosed = new Set<number>();
  private lastNativeOpen = -1;
  private sealedThrough = -1;

  constructor(target: Timeframe | string, native: KlineSourceInterval, anchor?: BucketAnchor) {
    this.target = typeof target === 'string' ? parseTimeframe(target) : target;
    this.native = native.timeframe;
    this.anchor = anchor;
    const nativeMs = timeframeMs(this.native);
    const targetMs = timeframeMs(this.target);
    // A native calendar-month interval is only valid for an identical monthly target.
    const monthsTarget = this.target.unit === 'months';
    const valid = nativeMs === null
      ? this.native.id === this.target.id
      : targetMs !== null
        ? nativeMs <= targetMs
        : monthsTarget && nativeMs < 28 * 86_400_000;
    if (!valid) {
      throw new DataValidationError(
        `Cannot reconcile ${formatTimeframe(this.native)} candles into ${formatTimeframe(this.target)} target`,
      );
    }
    this.nativeMs = nativeMs;
  }

  get explicitCloseCount(): number { return this.explicitlyClosed.size; }

  push(bar: Bar): KlineReconcileResult {
    assertBoundedBar(bar);
    if (bar.forming === false && bar.time > this.sealedThrough) {
      this.explicitlyClosed.add(bar.time);
    }
    const targetOpen = bucketOpenMs(bar.time, this.target, this.anchor);
    if (bar.time <= this.lastNativeOpen) {
      // A repeated snapshot for an unsealed native bucket (for example a candle
      // closing flag, or an updated Kraken/Deribit snapshot) replaces the stored
      // snapshot so the authoritative close uses the latest OHLCV. Sealed buckets
      // are removed from byTarget and are never rewritten.
      const existingBucket = this.byTarget.get(targetOpen);
      const previous = existingBucket?.get(bar.time);
      if (existingBucket !== undefined && bar.time > this.sealedThrough
        && !(previous !== undefined && previous.forming === false && bar.forming !== false)) {
        existingBucket.set(bar.time, bar);
      }
      return { closed: this.reconcileClosedBuckets(), forming: this.currentForming() };
    }
    this.lastNativeOpen = bar.time;
    let natives = this.byTarget.get(targetOpen);
    if (natives === undefined) {
      natives = new Map();
      this.byTarget.set(targetOpen, natives);
    }
    const previous = natives.get(bar.time);
    if (previous !== undefined && previous.forming === false && bar.forming !== false) {
      return { closed: [], forming: this.currentForming() };
    }
    natives.set(bar.time, bar);
    return { closed: this.reconcileClosedBuckets(), forming: this.currentForming() };
  }

  private reconcileClosedBuckets(): Bar[] {
    const closed: Bar[] = [];
    for (const open of [...this.byTarget.keys()].sort((a, b) => a - b)) {
      const bucket = this.byTarget.get(open);
      if (bucket === undefined) continue;
      const end = bucketEndMs(open, this.target, this.anchor);
      if (this.lastNativeOpen >= end || this.allNativeClosed(open, end, bucket)) {
        const aggregated = this.aggregateBucket(open, bucket);
        if (aggregated !== null) closed.push(aggregated);
        for (const nativeOpen of bucket.keys()) this.explicitlyClosed.delete(nativeOpen);
        this.byTarget.delete(open);
        this.sealedThrough = Math.max(this.sealedThrough, open);
      }
    }
    for (const nativeOpen of this.explicitlyClosed) {
      if (nativeOpen <= this.sealedThrough) this.explicitlyClosed.delete(nativeOpen);
    }
    while (this.explicitlyClosed.size > 256) {
      const oldest = this.explicitlyClosed.values().next().value;
      if (oldest === undefined) break;
      this.explicitlyClosed.delete(oldest);
    }
    while (this.byTarget.size > 64) {
      let oldest = Number.POSITIVE_INFINITY;
      for (const open of this.byTarget.keys()) if (open < oldest) oldest = open;
      this.byTarget.delete(oldest);
    }
    return closed;
  }

  private allNativeClosed(open: number, end: number, bucket: ReadonlyMap<number, Bar>): boolean {
    let current = open;
    let expected = 0;
    while (current < end && expected < 10_000) {
      if (!bucket.has(current) || !this.explicitlyClosed.has(current)) return false;
      current = bucketEndMs(current, this.native, this.anchor);
      expected++;
    }
    return expected > 0 && current === end;
  }

  private aggregateBucket(open: number, bucket: ReadonlyMap<number, Bar>): Bar | null {
    const bars = [...bucket.entries()]
      .sort((a, b) => a[0] - b[0])
      .map(([, bar]) => asClosedBar(bar));
    const first = bars[0];
    if (first === undefined) return null;
    if (this.native.id === this.target.id || this.nativeMs === timeframeMs(this.target)) {
      return asClosedBar(bars[bars.length - 1] as Bar);
    }
    if (this.nativeMs === null) return null;
    if (bucketOpenMs(first.time + this.nativeMs - 1, this.target, this.anchor) !== open) return null;
    try {
      const result = aggregateBars(bars, this.target, {
        sourceTimeframe: this.native,
        now: Number.POSITIVE_INFINITY,
        ...(this.anchor !== undefined ? { anchor: this.anchor } : {}),
      });
      const aggregated = result.closed[0] ?? result.forming;
      if (aggregated === null) return null;
      const closed = asClosedBar(aggregated);
      assertBoundedBar(closed);
      return closed;
    } catch (error) {
      if (error instanceof DataValidationError) return null;
      throw error;
    }
  }

  private currentForming(): Bar | null {
    let lastOpen = -1;
    for (const open of this.byTarget.keys()) if (open > lastOpen) lastOpen = open;
    if (lastOpen < 0) return null;
    const bucket = this.byTarget.get(lastOpen);
    if (bucket === undefined) return null;
    const aggregated = this.aggregateBucket(lastOpen, bucket);
    return aggregated === null ? null : { ...aggregated, forming: true };
  }
}