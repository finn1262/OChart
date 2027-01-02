import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import { loadRangeHistory } from '../LiveFeed.js';
import type {
  AdapterCapabilities, DataAdapter, FeedStatusListener, HistoryRequest, OChartBridge, Unsubscribe,
} from '../../shared/contracts.js';
import {
  aggregateBars, aggregateTrades, DataValidationError, LiveBarAggregator, LiveRangeAggregator, LiveTickAggregator, validateBar,
} from '../aggregation.js';
import {
  bucketEndMs, bucketOpenMs, DAY_MS, formatTimeframe, isRangeTimeframe, timeframeMs,
  type AnyTimeframe, type BucketAnchor, type RangeTimeframe,
} from '../timeframes.js';
import { FormingBarBuilder, KlineReconciler, type FormingTrade } from '../forming.js';
import { venueBucketAnchor } from './anchors.js';

/** Safe JSON value representation for untrusted provider payloads. */
export type JsonValue = null | boolean | number | string | JsonValue[] | { readonly [key: string]: JsonValue };

/** Venue trade optionally carrying the provider's trade id for deduplication. */
export interface VenueTrade extends Trade {
  readonly id?: string;
}

/** Subscription acknowledgement or error frame detected in a venue WS message. */
export interface SubscriptionEvent {
  readonly kind: 'ack' | 'error';
  readonly detail?: string;
}

export function parseJson(text: string): JsonValue {
  try {
    return JSON.parse(text) as JsonValue;
  } catch {
    throw new DataValidationError('Malformed JSON payload');
  }
}

export function asObject(value: JsonValue | undefined): Record<string, JsonValue> | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, JsonValue>
    : null;
}

export function asArray(value: JsonValue | undefined): JsonValue[] | null {
  return Array.isArray(value) ? value : null;
}

export function field(obj: Record<string, JsonValue>, key: string): JsonValue | undefined {
  return obj[key];
}

export function num(value: JsonValue | undefined): number | null {
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value === 'string' && value.trim() !== '') {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

export function str(value: JsonValue | undefined): string | null {
  return typeof value === 'string' ? value : null;
}

export function bool(value: JsonValue | undefined): boolean | null {
  return typeof value === 'boolean' ? value : null;
}

/** Constructs and validates a bar from provider numbers. */
export function toBar(
  time: number, open: number, high: number, low: number, close: number, volume: number,
  forming = false,
): Bar {
  const bar: Bar = { time, open, high, low, close, volume, forming };
  validateBar(bar, 0);
  return bar;
}

/** Removes the provisional flag so kline reconciliation closes a bucket by succession. */
export function unmarkedBar(bar: Bar): Bar {
  return { time: bar.time, open: bar.open, high: bar.high, low: bar.low, close: bar.close, volume: bar.volume };
}

/** Sorts provider bars ascending and removes duplicate open times (first wins). */
export function normalizeBars(bars: readonly Bar[]): Bar[] {
  const sorted = [...bars].sort((a, b) => a.time - b.time);
  const out: Bar[] = [];
  for (const bar of sorted) {
    const prev = out[out.length - 1];
    if (prev === undefined || prev.time !== bar.time) out.push(bar);
  }
  return out;
}

/** Sorts provider trades ascending and removes duplicate timestamps (first wins). */
export function normalizeTrades(trades: readonly Trade[]): Trade[] {
  const sorted = [...trades].sort((a, b) => a.time - b.time);
  const out: Trade[] = [];
  for (const trade of sorted) {
    const prev = out[out.length - 1];
    if (prev === undefined || prev.time !== trade.time) out.push(trade);
  }
  return out;
}

/** Marks the final historical bar as forming when its bucket (including calendar months) has not closed yet. */
export function markHistoryForming(bars: readonly Bar[], timeframe: Timeframe, now = Date.now(), anchor?: BucketAnchor): Bar[] {
  if (bars.length === 0) return [];
  const result = bars.map((b) => (b.forming ? b : { ...b }));
  if (timeframe.unit === 'ticks') return result;
  const last = result[result.length - 1] as Bar;
  const aligned = bucketOpenMs(last.time, timeframe, anchor);
  if (bucketEndMs(aligned, timeframe, anchor) > now) {
    result[result.length - 1] = { ...last, forming: true };
  }
  return result;
}

/** Returns the renderer bridge, failing explicitly when called outside the OChart sandbox. */
export function requireBridge(explicit?: OChartBridge): OChartBridge {
  const bridge = explicit ?? (typeof window === 'undefined' ? undefined : window.ochart);
  if (!bridge) throw new DataValidationError('OChart bridge is unavailable');
  return bridge;
}

type BridgeSocketState = 'CONNECTING' | 'OPEN' | 'CLOSED';

interface QueuedSend {
  readonly payload: string;
  readonly resolve: () => void;
  readonly reject: (error: Error) => void;
}

const MAX_QUEUED_SENDS = 64;

/**
 * Thin wrapper around the bridge WebSocket IPC with status buffering across open().
 *
 * `openSocket` resolves as soon as the socket object exists in the main process,
 * before the underlying WebSocket reaches OPEN. Sends issued during that window
 * are queued and flushed once the socket reports OPEN, so venue subscription
 * frames never fail with "Socket is not open".
 */
export class BridgeSocket {
  private readonly bridge: OChartBridge;
  private id: string | null = null;
  private readonly unsubs: Unsubscribe[] = [];
  private readonly earlyStatuses = new Map<string, string[]>();
  private readonly pending: QueuedSend[] = [];
  private state: BridgeSocketState = 'CONNECTING';
  private flushChain: Promise<void> = Promise.resolve();

  constructor(bridge?: OChartBridge) {
    this.bridge = requireBridge(bridge);
  }

  get socketId(): string | null { return this.id; }

  /** Current lifecycle state observed through bridge socket status events. */
  get socketState(): BridgeSocketState { return this.state; }

  async open(
    url: string,
    onMessage: (data: string) => void,
    onStatus: (status: string) => void,
    protocols?: readonly string[],
  ): Promise<string> {
    this.unsubs.push(this.bridge.onSocketMessage((socketId, data) => {
      if (this.id === socketId) onMessage(data);
    }));
    const handleStatus = (socketId: string, status: string): void => {
      if (this.id === socketId) {
        this.applyStatus(status);
        onStatus(status);
      } else if (this.id === null) {
        const queue = this.earlyStatuses.get(socketId) ?? [];
        if (queue.length < 16) queue.push(status);
        this.earlyStatuses.set(socketId, queue);
      }
    };
    this.unsubs.push(this.bridge.onSocketStatus(handleStatus));
    const id = await this.bridge.openSocket(url, protocols ? [...protocols] : undefined);
    this.id = id;
    const early = this.earlyStatuses.get(id) ?? [];
    this.earlyStatuses.delete(id);
    for (const status of early) {
      this.applyStatus(status);
      onStatus(status);
    }
    return id;
  }

  async send(payload: string): Promise<void> {
    if (this.state === 'CLOSED') throw new DataValidationError('Socket is not open');
    if (this.state === 'OPEN' && this.id !== null) {
      await this.bridge.sendSocket(this.id, payload);
      return;
    }
    if (this.pending.length >= MAX_QUEUED_SENDS) {
      throw new DataValidationError('Socket send queue is full');
    }
    await new Promise<void>((resolve, reject) => {
      this.pending.push({ payload, resolve, reject });
    });
  }

  private applyStatus(status: string): void {
    if (status === 'OPEN') {
      if (this.state === 'OPEN') return;
      this.state = 'OPEN';
      this.flushPending();
    } else if (status === 'CLOSED' || status === 'ERROR') {
      if (this.state === 'CLOSED') return;
      this.state = 'CLOSED';
      this.failPending();
    }
  }

  private flushPending(): void {
    const id = this.id;
    if (id === null || this.state !== 'OPEN') return;
    const batch = this.pending.splice(0);
    if (batch.length === 0) return;
    this.flushChain = this.flushChain.then(async () => {
      for (const item of batch) {
        if (this.state !== 'OPEN' || this.id !== id) {
          item.reject(new DataValidationError('Socket is not open'));
          continue;
        }
        try {
          await this.bridge.sendSocket(id, item.payload);
          item.resolve();
        } catch (error) {
          item.reject(error instanceof Error ? error : new DataValidationError('Socket send failed'));
        }
      }
    });
  }

  private failPending(): void {
    for (const item of this.pending.splice(0)) {
      item.reject(new DataValidationError('Socket is not open'));
    }
  }

  close(): void {
    this.state = 'CLOSED';
    this.failPending();
    for (const unsub of this.unsubs) unsub();
    this.unsubs.length = 0;
    const id = this.id;
    this.id = null;
    if (id !== null) void this.bridge.closeSocket(id).catch(() => undefined);
  }
}

/** Interval code plus its duration in ms used to fetch native history for a venue. */
export interface NativeInterval {
  readonly code: string;
  readonly timeframe: Timeframe;
}

/** Pure parser functions for one venue's REST and WebSocket payloads. */
export interface VenueParsers {
  readonly history: (json: JsonValue, requested: Timeframe, native: NativeInterval) => readonly Bar[];
  readonly trades: (json: JsonValue) => readonly Trade[];
  readonly symbols: (json: JsonValue) => readonly SymbolInfo[];
  readonly candleMessage: (json: JsonValue) => readonly Bar[];
  readonly tradeMessage: (json: JsonValue) => readonly Trade[];
}

export interface VenueSubscription {
  readonly channel: 'trades' | 'bars';
  readonly messages: readonly string[];
}

/** One page request for venue-native history (bounded by the venue per-request cap). */
export interface HistoryPage {
  /** Maximum native bars to request for this page. */
  readonly limit: number;
  /** Inclusive upper bound (epoch ms) on bar open times, used when paging backwards or filling a gap. */
  readonly endTime?: number;
  /** Exclusive older-than cursor (epoch ms) equal to the oldest bar already collected (OKX `after`). */
  readonly beforeMs?: number;
}

/** One page request when paging public trades backwards for tick history. */
export interface TradePage {
  /** Inclusive upper bound (epoch ms): only trades at or before this time (venue-dependent, deduped by id). */
  readonly beforeTime?: number;
  /** Exclusive venue trade-id cursor (OKX `after`). */
  readonly beforeId?: string;
}

/** Declarative description of one keyless venue. */
export interface VenueSpec {
  readonly id: string;
  readonly name: string;
  readonly restBase: string;
  readonly wsBase: string;
  readonly capabilities: AdapterCapabilities;
  /** Picks the coarsest aligned venue-native interval that can be aggregated into the requested timeframe. */
  readonly nativeInterval: (timeframe: Timeframe) => NativeInterval | null;
  /** Builds one history request; `page` bounds the native count and carries the backwards cursor. */
  readonly historyRequest: (symbol: string, native: NativeInterval, request: HistoryRequest, page?: HistoryPage) => { url: string; initJson?: string };
  /** Maximum native bars returned per history request (default 1000). */
  readonly historyPageLimit?: number;
  /** Maximum sequential history requests per fetchHistory call (default 20). */
  readonly historyMaxPages?: number;
  /** False when the venue REST history cannot page backwards beyond its latest window (Kraken OHLC). */
  readonly historyPaginated?: boolean;
  readonly tradesRequest?: (symbol: string, limit: number, page?: TradePage) => { url: string; initJson?: string };
  /** Maximum trades requested per page when building tick history (default 1000). */
  readonly tradesPageLimit?: number;
  /** False when the venue trade endpoint only returns its latest window (Bybit recent-trade, Kraken Trades). */
  readonly tradesPaginated?: boolean;
  readonly symbolsRequest: () => { url: string; initJson?: string };
  readonly socketUrl: (symbol: string, channel: 'trades' | 'bars', native: NativeInterval | null) => string;
  readonly subscription: (symbol: string, channel: 'trades' | 'bars', native: NativeInterval | null) => VenueSubscription;
  readonly parsers: VenueParsers;
  readonly defaultSymbols: readonly SymbolInfo[];
  /** Detects venue subscription ACK / error frames so failures are never reported as LIVE. */
  readonly subscriptionEvent?: (json: JsonValue) => SubscriptionEvent | null;
  /** Client keepalive payload sent periodically where the venue requires one. */
  readonly keepalive?: () => string;
  readonly keepaliveMs?: number;
  /** Enables message-arrival freshness tracking for heartbeat-driven venues. */
  readonly freshnessMs?: number;
}

function throwIfAborted(signal?: AbortSignal): void {
  if (signal?.aborted) throw new DataValidationError('Request aborted');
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

function shortDetail(message: string): string {
  return message.replace(/\s+/g, ' ').trim().slice(0, 300);
}

/** Bounded wait for an authoritative T0 close after a trade rolls into T1. */
const ROLLOVER_CLOSE_FALLBACK_MS = 800;

interface HeldRollover {
  readonly previousTime: number;
  readonly previousForming: Bar;
  readonly bucket: number;
  readonly timer: ReturnType<typeof setTimeout>;
}

/** Dedupes repeated OPEN/LIVE and STALE notifications from parallel feed sockets. */
function guardStatus(onStatus: FeedStatusListener): FeedStatusListener {
  let last: string | null = null;
  return (state, detail) => {
    if (state === last && (state === 'LIVE' || state === 'STALE')) return;
    last = state;
    onStatus(state, detail);
  };
}

/**
 * Tracks venue message-arrival freshness for feeds whose protocol relies on
 * server heartbeats instead of a client ping (Coinbase, Hyperliquid).
 */
export class FeedFreshness {
  private lastMessageAt: number;
  private stale = false;

  constructor(
    private readonly name: string,
    private readonly clock: () => number = Date.now,
    private readonly staleMs = 60_000,
  ) {
    this.lastMessageAt = clock();
  }

  get checkIntervalMs(): number { return 10_000; }
  get staleDetail(): string { return `${this.name} no recent messages`; }

  /** Records a valid venue frame; returns true when recovering from STALE. */
  noteMessage(): boolean {
    this.lastMessageAt = this.clock();
    const recovered = this.stale;
    this.stale = false;
    return recovered;
  }

  isStale(): boolean {
    if (this.stale) return true;
    if (this.clock() - this.lastMessageAt >= this.staleMs) {
      this.stale = true;
      return true;
    }
    return false;
  }
}

/**
 * Reusable DataAdapter backed by the renderer IPC bridge and a venue's pure parsers.
 * REST history is always fetched from bars <= the requested timeframe; larger candles
 * are never subdivided into invented smaller bars.
 *
 * Live bar feeds use up to two sockets (kline + trades) per active chart, well within
 * MAX_SOCKETS_PER_WINDOW=16 for the supported pane layouts. Venues without a public
 * trade channel fall back to kline-only streaming.
 */
export class BridgeVenueAdapter implements DataAdapter {
  readonly id: string;
  readonly name: string;
  readonly capabilities: AdapterCapabilities;
  private readonly spec: VenueSpec;
  private readonly bridge: OChartBridge;

  constructor(spec: VenueSpec, bridge?: OChartBridge) {
    this.spec = spec;
    this.id = spec.id;
    this.name = spec.name;
    this.capabilities = spec.capabilities;
    this.bridge = requireBridge(bridge);
  }

  private lastHistoryComplete = true;

  /**
   * True when the last fetchHistory result is final for its requested limit:
   * either enough closed bars were returned, venue history was exhausted, or
   * (for ticks) the deterministic trade budget was reached. False when a
   * time-based fetch stopped at its page cap with fewer bars than requested.
   */
  get historyComplete(): boolean { return this.lastHistoryComplete; }

  async fetchHistory(request: HistoryRequest, signal?: AbortSignal): Promise<Bar[]> {
    throwIfAborted(signal);
    if (request.limit <= 0) return [];
    const requested = request.timeframe;
    if (isRangeTimeframe(requested)) {
      throwIfAborted(signal);
      const bars = [...(await loadRangeHistory(this, request.symbol, requested, request.limit, request.minTick))];
      this.lastHistoryComplete = true;
      return bars;
    }
    if (requested.unit === 'ticks') {
      return this.fetchTickHistory(requested, request.symbol, request.limit, signal);
    }
    const native = this.spec.nativeInterval(requested);
    if (native === null) {
      this.lastHistoryComplete = true;
      throw new DataValidationError(`${this.name} cannot serve ${formatTimeframe(requested)} history`);
    }
    const anchor = venueBucketAnchor(this.spec.id, requested);
    // Compare unit/value, not id: UI timeframes use '1H' while the data layer canonicalises to '1h'.
    const direct = native.timeframe.id === requested.id
      || (native.timeframe.unit === requested.unit && native.timeframe.value === requested.value);
    const pageLimit = Math.max(1, this.spec.historyPageLimit ?? 1000);
    const maxPages = Math.max(1, this.spec.historyMaxPages ?? 20);
    const paginated = this.spec.historyPaginated !== false;
    const targetMs = timeframeMs(requested);
    const nativeMs = timeframeMs(native.timeframe);
    let perTarget = 1;
    if (!direct && nativeMs !== null) {
      if (targetMs !== null) perTarget = Math.max(1, Math.ceil(targetMs / nativeMs));
      else if (requested.unit === 'months') perTarget = Math.max(1, Math.ceil((requested.value * 31 * DAY_MS) / nativeMs));
    }
    // One extra target bucket of headroom covers the forming bar and any partial oldest bucket.
    const wantedNative = (request.limit + 1) * perTarget;

    const collected: Bar[] = [];
    const seen = new Set<number>();
    let pageEnd: number | undefined = request.endTime;
    let beforeMs: number | undefined;
    let previousOldest = Number.POSITIVE_INFINITY;
    let pages = 0;
    let exhausted = false;
    let result: Bar[] = [];

    const finalize = (): Bar[] => {
      if (collected.length === 0) return [];
      if (direct) return markHistoryForming(collected, requested, Date.now(), anchor);
      const oldestSource = (collected[0] as Bar).time;
      const firstOpen = bucketOpenMs(oldestSource, requested, anchor);
      const dropBefore = oldestSource === firstOpen ? Number.NEGATIVE_INFINITY : bucketEndMs(firstOpen, requested, anchor);
      const aggregated = aggregateBars(collected, requested, {
        sourceTimeframe: native.timeframe,
        now: Number.POSITIVE_INFINITY,
        ...(anchor !== undefined ? { anchor } : {}),
      });
      const complete = aggregated.closed.filter((bar) => bar.time >= dropBefore);
      return markHistoryForming(complete, requested, Date.now(), anchor);
    };

    while (pages < maxPages) {
      throwIfAborted(signal);
      const remaining = Math.max(1, wantedNative - collected.length);
      const page: HistoryPage = {
        limit: Math.min(pageLimit, remaining),
        ...(pageEnd !== undefined ? { endTime: pageEnd } : {}),
        ...(beforeMs !== undefined ? { beforeMs } : {}),
      };
      const req = this.spec.historyRequest(request.symbol, native, request, page);
      const raw = await this.bridge.fetchJson(req.url, req.initJson);
      throwIfAborted(signal);
      pages++;
      const pageBars = normalizeBars(this.spec.parsers.history(parseJson(raw), requested, native));
      if (pageBars.length === 0) {
        exhausted = true;
        break;
      }
      let added = 0;
      let pageOldest = Number.POSITIVE_INFINITY;
      for (const bar of pageBars) {
        if (pageEnd !== undefined && bar.time > pageEnd) continue;
        if (bar.time < pageOldest) pageOldest = bar.time;
        if (!seen.has(bar.time)) {
          seen.add(bar.time);
          collected.push(bar);
          added++;
        }
      }
      if (added > 0) collected.sort((a, b) => a.time - b.time);
      result = finalize();
      if (result.filter((bar) => !bar.forming).length >= request.limit) break;
      if (added === 0 || pageOldest >= previousOldest) {
        exhausted = true;
        break;
      }
      if (!paginated) {
        exhausted = true;
        break;
      }
      previousOldest = pageOldest;
      pageEnd = pageOldest - 1;
      beforeMs = pageOldest;
    }

    const closed = result.filter((bar) => !bar.forming);
    const forming = result.find((bar) => bar.forming) ?? null;
    this.lastHistoryComplete = exhausted || closed.length >= request.limit;
    const selected = [...closed.slice(-request.limit), ...(forming !== null ? [forming] : [])];
    return selected;
  }

  /**
   * Trade-derived tick history (1T..1000T). Pages the venue's public trades
   * endpoint backwards within a bounded budget (at most 10 requests / 10,000
   * trades), then groups trades with the same LiveTickAggregator used for live
   * tick streaming. Large tick sizes (for example 100T on a 10,000-trade
   * budget) therefore return as many closed bars as the budget covers.
   */
  private async fetchTickHistory(requested: Timeframe, symbol: string, limit: number, signal?: AbortSignal): Promise<Bar[]> {
    if (!this.capabilities.trades || this.spec.tradesRequest === undefined) {
      this.lastHistoryComplete = true;
      throw new DataValidationError(`${this.name} does not provide public trade history for ${formatTimeframe(requested)} history`);
    }
    const tickSize = requested.value;
    const pageLimit = Math.max(1, this.spec.tradesPageLimit ?? 1000);
    const maxPages = 10;
    const MAX_TICK_TRADES = 10_000;
    const targetTrades = Math.min((limit + 1) * tickSize, MAX_TICK_TRADES);
    const paginated = this.spec.tradesPaginated !== false;
    const trades: Trade[] = [];
    const seenIds = new Set<string>();
    const seenFingerprints = new Set<string>();
    let cursor: TradePage = {};
    let pages = 0;
    let previousOldest = Number.POSITIVE_INFINITY;
    while (pages < maxPages && trades.length < targetTrades) {
      throwIfAborted(signal);
      const pageSize = Math.min(pageLimit, Math.max(1, targetTrades - trades.length));
      const req = this.spec.tradesRequest(symbol, pageSize, cursor);
      const raw = await this.bridge.fetchJson(req.url, req.initJson);
      throwIfAborted(signal);
      pages++;
      const parsed = this.spec.parsers.trades(parseJson(raw));
      if (parsed.length === 0) break;
      const ordered = parsed
        .map((trade, index) => ({ trade, index }))
        .sort((a, b) => a.trade.time - b.trade.time || a.index - b.index)
        .map((entry) => entry.trade);
      let added = 0;
      let oldest = Number.POSITIVE_INFINITY;
      let oldestId: string | undefined;
      for (const trade of ordered) {
        const id = (trade as VenueTrade).id;
        if (id !== undefined) {
          if (seenIds.has(id)) continue;
          seenIds.add(id);
        } else {
          const fp = `${trade.time}|${trade.price}|${trade.size}`;
          if (seenFingerprints.has(fp)) continue;
          seenFingerprints.add(fp);
        }
        if (trade.time < oldest) {
          oldest = trade.time;
          oldestId = id;
        }
        trades.push(trade);
        added++;
      }
      if (added === 0 || oldest >= previousOldest) break;
      previousOldest = oldest;
      if (!paginated) break;
      if (this.spec.id === 'okx' && oldestId === undefined) break;
      cursor = { beforeTime: oldest, ...(oldestId !== undefined ? { beforeId: oldestId } : {}) };
    }
    const sortedTrades = trades
      .map((trade, index) => ({ trade, index }))
      .sort((a, b) => {
        if (a.trade.time !== b.trade.time) return a.trade.time - b.trade.time;
        const ai = (a.trade as VenueTrade).id;
        const bi = (b.trade as VenueTrade).id;
        if (ai !== undefined && bi !== undefined) {
          const an = Number(ai);
          const bn = Number(bi);
          if (Number.isFinite(an) && Number.isFinite(bn) && an !== bn) return an - bn;
        }
        return a.index - b.index;
      })
      .map((entry) => entry.trade);
    const aggregator = new LiveTickAggregator(requested);
    const closed: Bar[] = [];
    for (const trade of sortedTrades) closed.push(...aggregator.pushTrade(trade));
    const forming = aggregator.forming;
    this.lastHistoryComplete = true;
    return [...closed.slice(-limit), ...(forming !== null ? [forming] : [])];
  }

  async fetchTrades(symbol: string, limit: number, signal?: AbortSignal): Promise<Trade[]> {
    throwIfAborted(signal);
    if (!this.capabilities.trades || this.spec.tradesRequest === undefined) {
      throw new DataValidationError(`${this.name} does not provide public trade history`);
    }
    const req = this.spec.tradesRequest(symbol, limit);
    const raw = await this.bridge.fetchJson(req.url, req.initJson);
    throwIfAborted(signal);
    return normalizeTrades(this.spec.parsers.trades(parseJson(raw))).slice(-limit);
  }

  subscribeTrades(symbol: string, onTrade: (trade: Trade) => void, onStatus: FeedStatusListener): Unsubscribe {
    const status = guardStatus(onStatus);
    const freshness = this.createFreshness();
    return this.openFeed(symbol, 'trades', null, (data) => {
      let parsed: JsonValue;
      try { parsed = parseJson(data); } catch { return; }
      let trades: readonly Trade[];
      try { trades = this.spec.parsers.tradeMessage(parsed); } catch { return; }
      for (const trade of trades) onTrade(trade);
    }, status, freshness);
  }

  /**
   * Trade-derived forming bars plus parallel native kline confirmation.
   * Trade frames drive sub-candle forming updates; the kline channel supplies
   * authoritative closed bars without downgrading an already emitted bucket.
   *
   * On a trade rollover from T0 to T1, the forming T1 bar is buffered until the
   * authoritative closed kline for T0 arrives (or a bounded fallback fires), so
   * downstream consumers finalise T0 with the authoritative kline OHLCV rather
   * than the provisional trade snapshot.
   */
  subscribeBars(symbol: string, timeframe: AnyTimeframe, onBar: (bar: Bar) => void, onStatus: FeedStatusListener): Unsubscribe {
    if (isRangeTimeframe(timeframe)) return this.subscribeRangeBars(symbol, timeframe, onBar, onStatus);
    const native = this.capabilities.bars ? this.spec.nativeInterval(timeframe) : null;
    if (native === null) {
      return this.aggregateFromTrades(symbol, timeframe, onBar, onStatus);
    }
    if (!this.capabilities.trades) {
      // Venues without a trade channel fall back to kline-only streaming.
      return this.subscribeKlinesOnly(symbol, timeframe, native, onBar, onStatus);
    }

    const anchor = venueBucketAnchor(this.spec.id, timeframe);
    const builder = new FormingBarBuilder(timeframe, anchor !== undefined ? { anchor } : {});
    const klines = new KlineReconciler(timeframe, native, anchor);
    const status = guardStatus(onStatus);
    const freshness = this.createFreshness();
    let closed = false;
    let lastEmitted: Bar | null = null;
    let lastClosedTime = -1;
    let provisionalCloseTime = -1;
    let held: HeldRollover | null = null;
    let bufferedForming: Bar | null = null;

    const emit = (bar: Bar, authoritative: boolean): void => {
      if (closed || lastClosedTime >= bar.time) return;
      // A trade-rollover bucket is provisionally finalised by the consumer; the
      // authoritative kline close may replace/override it without duplicating history.
      const replacement = authoritative && bar.time === provisionalCloseTime;
      if (!replacement) {
        if (lastEmitted !== null && bar.time < lastEmitted.time) return;
        if (provisionalCloseTime >= bar.time) return;
      }
      if (replacement) {
        provisionalCloseTime = -1;
        lastClosedTime = bar.time;
        if (sameBar(lastEmitted, bar)) return;
        if (lastEmitted === null || lastEmitted.time <= bar.time) lastEmitted = bar;
        onBar(bar);
        return;
      }
      if (bar.forming && lastEmitted !== null && bar.time > lastEmitted.time
        && lastClosedTime < lastEmitted.time) {
        provisionalCloseTime = lastEmitted.time;
      }
      if (!bar.forming) {
        if (authoritative) {
          lastClosedTime = bar.time;
          provisionalCloseTime = -1;
        } else {
          provisionalCloseTime = bar.time;
        }
      }
      if (sameBar(lastEmitted, bar)) return;
      lastEmitted = bar;
      onBar(bar);
    };

    const releaseHold = (authoritative: boolean): void => {
      if (held === null) return;
      const hold = held;
      held = null;
      clearTimeout(hold.timer);
      const buffered = bufferedForming ?? builder.forming;
      bufferedForming = null;
      // Fallback path: emit the trade-derived provisional close first; an
      // authoritative close still replaces it when it arrives later.
      if (!authoritative) {
        const previous = hold.previousForming;
        emit({
          time: previous.time,
          open: previous.open,
          high: previous.high,
          low: previous.low,
          close: previous.close,
          volume: previous.volume,
        }, false);
      }
      if (buffered !== null && buffered.time >= hold.bucket) emit(buffered, false);
    };

    const klineUnsub = this.openFeed(symbol, 'bars', native, (data) => {
      let parsed: JsonValue;
      try { parsed = parseJson(data); } catch { return; }
      let bars: readonly Bar[];
      try { bars = this.spec.parsers.candleMessage(parsed); } catch { return; }
      let forming: Bar | null = null;
      for (const bar of bars) {
        const result = klines.push(bar);
        for (const closedBar of result.closed) {
          const authoritative = builder.reconcileClosed(closedBar);
          const resolvesHold = held !== null && held.previousTime === closedBar.time;
          for (const emitted of authoritative) emit(emitted, true);
          if (resolvesHold) releaseHold(true);
        }
        if (result.forming !== null) forming = result.forming;
      }
      if (forming !== null && (held === null || forming.time < held.bucket)
        && !builder.hasTradeActivity(forming.time)
        && builder.lastClosedBarTime < forming.time) {
        emit(forming, false);
      }
    }, status, freshness);

    const tradeUnsub = this.openFeed(symbol, 'trades', null, (data) => {
      let parsed: JsonValue;
      try { parsed = parseJson(data); } catch { return; }
      let trades: readonly Trade[];
      try { trades = this.spec.parsers.tradeMessage(parsed); } catch { return; }
      for (const trade of trades) {
        for (const bar of builder.pushTrade(trade as FormingTrade)) {
          if (held === null && bar.forming && lastEmitted !== null
            && lastEmitted.forming === true && bar.time > lastEmitted.time) {
            held = {
              previousTime: lastEmitted.time,
              previousForming: lastEmitted,
              bucket: bar.time,
              timer: setTimeout(() => releaseHold(false), ROLLOVER_CLOSE_FALLBACK_MS),
            };
            bufferedForming = bar;
            continue;
          }
          if (held !== null && bar.forming && bar.time >= held.bucket) {
            bufferedForming = bar;
            continue;
          }
          emit(bar, false);
        }
        if (held !== null && builder.forming !== null && builder.forming.time >= held.bucket) {
          bufferedForming = builder.forming;
        }
      }
    }, status, freshness);

    return () => {
      closed = true;
      if (held !== null) clearTimeout(held.timer);
      held = null;
      klineUnsub();
      tradeUnsub();
    };
  }
  async discoverSymbols(signal?: AbortSignal): Promise<SymbolInfo[]> {
    throwIfAborted(signal);
    const req = this.spec.symbolsRequest();
    try {
      const raw = await this.bridge.fetchJson(req.url, req.initJson);
      throwIfAborted(signal);
      const parsed = this.spec.parsers.symbols(parseJson(raw));
      if (parsed.length > 0) return parsed.slice(0, 10_000);
    } catch (error) {
      if (signal?.aborted) throw error;
      // Discovery is best-effort: fall back to curated synthetic defaults when unavailable.
    }
    return [...this.spec.defaultSymbols];
  }

  /** Trade-derived range bars (1R..1000R); never uses kline channels or UTC buckets. */
  private subscribeRangeBars(
    symbol: string,
    timeframe: RangeTimeframe,
    onBar: (bar: Bar) => void,
    onStatus: FeedStatusListener,
  ): Unsubscribe {
    const builder = new LiveRangeAggregator(timeframe);
    let lastEmitted: Bar | null = null;
    const emit = (bar: Bar): void => {
      if (lastEmitted !== null && (bar.time < lastEmitted.time || sameBar(lastEmitted, bar))) return;
      lastEmitted = bar;
      onBar(bar);
    };
    return this.subscribeTrades(symbol, (trade) => {
      for (const closed of builder.pushTrade(trade)) emit(closed);
      const forming = builder.forming;
      if (forming !== null) emit(forming);
    }, onStatus);
  }

  /** Kline-only fallback for venues that do not expose a public trade channel. */
  private subscribeKlinesOnly(
    symbol: string,
    timeframe: Timeframe,
    native: NativeInterval,
    onBar: (bar: Bar) => void,
    onStatus: FeedStatusListener,
  ): Unsubscribe {
    const anchor = venueBucketAnchor(this.spec.id, timeframe);
    const klines = new KlineReconciler(timeframe, native, anchor);
    const status = guardStatus(onStatus);
    const freshness = this.createFreshness();
    let lastEmitted: Bar | null = null;
    let lastClosedTime = -1;
    const emit = (bar: Bar): void => {
      if (lastClosedTime >= bar.time) return;
      if (!bar.forming) lastClosedTime = bar.time;
      if (sameBar(lastEmitted, bar)) return;
      lastEmitted = bar;
      onBar(bar);
    };
    return this.openFeed(symbol, 'bars', native, (data) => {
      let parsed: JsonValue;
      try { parsed = parseJson(data); } catch { return; }
      let bars: readonly Bar[];
      try { bars = this.spec.parsers.candleMessage(parsed); } catch { return; }
      let forming: Bar | null = null;
      for (const bar of bars) {
        const result = klines.push(bar);
        for (const closedBar of result.closed) emit(closedBar);
        if (result.forming !== null) forming = result.forming;
      }
      if (forming !== null) emit(forming);
    }, status, freshness);
  }

  /** Freshness tracking is only enabled for heartbeat-driven venues. */
  private createFreshness(): FeedFreshness | undefined {
    return this.spec.freshnessMs === undefined
      ? undefined
      : new FeedFreshness(this.name, Date.now, this.spec.freshnessMs);
  }

  private openFeed(
    symbol: string,
    channel: 'trades' | 'bars',
    native: NativeInterval | null,
    onData: (data: string) => void,
    onStatus: FeedStatusListener,
    freshness?: FeedFreshness,
  ): Unsubscribe {
    const socket = new BridgeSocket(this.bridge);
    const url = this.spec.socketUrl(symbol, channel, native);
    let closed = false;
    let keepaliveTimer: ReturnType<typeof setInterval> | null = null;
    let freshnessTimer: ReturnType<typeof setInterval> | null = null;
    const emitStatus = (status: string): void => {
      if (closed) return;
      if (status === 'OPEN') {
        freshness?.noteMessage();
        onStatus('LIVE');
      } else if (status === 'CLOSED') onStatus('RECONNECTING', `${this.name} socket closed`);
      else if (status === 'ERROR') onStatus('ERROR', `${this.name} socket error`);
    };
    const onMessage = (data: string): void => {
      if (closed) return;
      let parsed: JsonValue | null;
      try { parsed = parseJson(data); } catch { parsed = null; }
      if (parsed !== null) {
        const event = this.spec.subscriptionEvent?.(parsed);
        if (event !== null && event !== undefined && event.kind === 'error') {
          onStatus('ERROR', shortDetail(event.detail ?? `${this.name} subscription error`));
          return;
        }
      }
      try {
        onData(data);
      } catch (error) {
        const detail = error instanceof Error ? error.message : String(error);
        onStatus('ERROR', shortDetail(`${this.name} invalid message: ${detail}`));
        return;
      }
      if (freshness !== undefined && freshness.noteMessage()) onStatus('LIVE');
    };
    void socket.open(url, onMessage, emitStatus).then(() => {
      if (closed) return;
      const sub = this.spec.subscription(symbol, channel, native);
      for (const message of sub.messages) {
        void socket.send(message).catch(() => {
          if (!closed && socket.socketState === 'OPEN') onStatus('ERROR', `${this.name} subscription send failed`);
        });
      }
      const payload = this.spec.keepalive?.();
      const interval = this.spec.keepaliveMs;
      if (payload !== null && payload !== undefined && interval !== undefined && interval > 0) {
        keepaliveTimer = setInterval(() => {
          if (closed) return;
          void socket.send(payload).catch(() => {
            if (!closed && socket.socketState === 'OPEN') onStatus('ERROR', `${this.name} keepalive failed`);
          });
        }, interval);
      }
      if (freshness !== undefined) {
        freshnessTimer = setInterval(() => {
          if (!closed && freshness.isStale()) onStatus('STALE', freshness.staleDetail);
        }, freshness.checkIntervalMs);
      }
    }).catch(() => {
      if (!closed) onStatus('ERROR', `${this.name} socket failed to open`);
    });
    return () => {
      closed = true;
      if (keepaliveTimer !== null) {
        clearInterval(keepaliveTimer);
        keepaliveTimer = null;
      }
      if (freshnessTimer !== null) {
        clearInterval(freshnessTimer);
        freshnessTimer = null;
      }
      socket.close();
    };
  }

  /** Incremental local aggregation when a venue streams trades but no candle channel. */
  private aggregateFromTrades(
    symbol: string,
    timeframe: Timeframe,
    onBar: (bar: Bar) => void,
    onStatus: FeedStatusListener,
  ): Unsubscribe {
    if (timeframe.unit !== 'ticks') {
      const anchor = venueBucketAnchor(this.spec.id, timeframe);
      const builder = new FormingBarBuilder(timeframe, anchor !== undefined ? { anchor } : {});
      return this.subscribeTrades(symbol, (trade) => {
        for (const bar of builder.pushTrade(trade as FormingTrade)) onBar(bar);
      }, onStatus);
    }
    // Tick bars share LiveTickAggregator with tick history so batch and streaming
    // results agree, including duplicate-id suppression and unique ascending times.
    const aggregator = new LiveTickAggregator(timeframe);
    const seenIds = new Set<string>();
    const idOrder: string[] = [];
    return this.subscribeTrades(symbol, (trade) => {
      const id = (trade as VenueTrade).id;
      if (id !== undefined) {
        if (seenIds.has(id)) return;
        seenIds.add(id);
        idOrder.push(id);
        if (idOrder.length > 8192) {
          const oldest = idOrder.shift();
          if (oldest !== undefined) seenIds.delete(oldest);
        }
      }
      for (const closed of aggregator.pushTrade(trade)) onBar(closed);
      const forming = aggregator.forming;
      if (forming !== null) onBar(forming);
    }, onStatus);
  }

}

/** Default helper for venues whose REST history endpoint is a plain GET returning bars. */
export function getHistory(symbol: string, native: NativeInterval, request: HistoryRequest, path: string, query: Record<string, string>): { url: string } {
  const params = new URLSearchParams(query);
  if (request.endTime !== undefined) params.set('endTime', String(request.endTime));
  return { url: `${path}?${params.toString()}` };
}

/** Converts raw numeric trade fields into a validated Trade. */
export function toTrade(time: number, price: number, size: number): Trade {
  if (!Number.isFinite(time) || !Number.isFinite(price) || !Number.isFinite(size)) {
    throw new DataValidationError('Trade fields must be finite');
  }
  if (price <= 0 || size < 0) throw new DataValidationError('Trade price must be positive and size non-negative');
  return Object.freeze({ time: Math.trunc(time), price, size });
}

/** Converts raw numeric trade fields into a validated trade with an optional provider trade id. */
export function toVenueTrade(time: number, price: number, size: number, id: string | null): VenueTrade {
  const base = toTrade(time, price, size);
  return id !== null && id !== ''
    ? Object.freeze({ ...base, id })
    : Object.freeze({ ...base });
}

/** Picks the coarsest native interval whose duration divides `targetMs` exactly. */
export function chooseNativeInterval(
  candidates: readonly { readonly code: string; readonly timeframe: Timeframe }[],
  targetMs: number,
): NativeInterval | null {
  let best: NativeInterval | null = null;
  for (const candidate of candidates) {
    const ms = timeframeMs(candidate.timeframe);
    if (ms === null || ms > targetMs || targetMs % ms !== 0) continue;
    if (best === null || ms > (timeframeMs(best.timeframe) ?? 0)) best = candidate;
  }
  return best;
}

/** Re-export aggregation so venue modules can use forming-aware trade aggregation in tests. */
export { aggregateTrades, LiveBarAggregator };