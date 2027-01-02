import type { Bar, FeedState, SymbolInfo, Timeframe, Trade } from '../shared/types.js';
import type { DataAdapter, FeedStatusListener, Unsubscribe } from '../shared/contracts.js';
import { aggregateRangeBars, LiveRangeAggregator } from './aggregation.js';
import { detectGaps, mergeBackfill, type ConflictPolicy } from './gap.js';
import { SeriesStore } from './series.js';
import { bucketEndMs, bucketOpenMs, isRangeTimeframe, timeframeMs, type AnyTimeframe, type RangeTimeframe } from './timeframes.js';
import { venueBucketAnchor } from './adapters/anchors.js';

/** Minimum price tick used to size range bars for a symbol, defaulting to 1. */
export function rangeMinTick(symbol: SymbolInfo): number | undefined {
  return symbol.tickSize !== undefined && Number.isFinite(symbol.tickSize) && symbol.tickSize > 0
    ? symbol.tickSize
    : undefined;
}

/** Builds trade-derived range-bar history (including the forming tail) from recent trades. */
export async function loadRangeHistory(
  adapter: DataAdapter,
  symbol: SymbolInfo | string,
  timeframe: RangeTimeframe,
  limit = 500,
  minTick = typeof symbol === 'string' ? undefined : rangeMinTick(symbol),
): Promise<readonly Bar[]> {
  const tradeLimit = Math.min(Math.max(limit * 10, 1000), 5000);
  const trades = await adapter.fetchTrades(typeof symbol === 'string' ? symbol : symbol.symbol, tradeLimit);
  const result = aggregateRangeBars(trades, timeframe, { minTick });
  const all = [...result.closed, ...(result.forming === null ? [] : [result.forming])];
  return all.slice(-limit);
}

export interface LiveFeedOptions {
  readonly now?: () => number;
  readonly staleMs?: number;
  readonly delayedMs?: number;
  readonly coalesceMs?: number;
  readonly baseBackoffMs?: number;
  readonly maxBackoffMs?: number;
  readonly maxReconnects?: number;
  readonly conflictPolicy?: ConflictPolicy;
  readonly historyLimit?: number;
}

/** Optional preloaded history for `start`, avoiding a duplicate REST history fetch. */
export interface LiveFeedStartOptions {
  readonly history?: readonly Bar[];
}

/** Coalesces live bar updates and keeps REST history, gap backfill and feed state in sync. */
export class LiveFeed {
  private readonly store: SeriesStore;
  private readonly options: Required<LiveFeedOptions>;
  private readonly clock: () => number;
  private adapter: DataAdapter;
  private symbol: SymbolInfo | null = null;
  private timeframe: AnyTimeframe | null = null;
  private rangeAggregator: LiveRangeAggregator | null = null;
  private rangeSeeded = false;
  private rangeSkipReplay = false;
  private lastAcceptedTrade: Trade | null = null;
  private onBar: ((bar: Bar) => void) | null = null;
  private onState: ((state: FeedState, detail?: string) => void) | null = null;
  private state: FeedState = 'OFFLINE';
  private lastDetail: string | undefined;
  private unsubscribeFeed: Unsubscribe | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private flushTimer: ReturnType<typeof setTimeout> | null = null;
  private heartbeatTimer: ReturnType<typeof setInterval> | null = null;
  private readonly pending = new Map<number, Bar>();
  private lastLiveAt = 0;
  private reconnectAttempts = 0;
  private stopped = true;
  private bootToken = 0;

  constructor(adapter: DataAdapter, options: LiveFeedOptions = {}) {
    this.adapter = adapter;
    this.store = new SeriesStore();
    this.clock = options.now ?? Date.now;
    this.options = {
      now: this.clock,
      staleMs: options.staleMs ?? 15_000,
      delayedMs: options.delayedMs ?? 15_000,
      coalesceMs: options.coalesceMs ?? 16,
      baseBackoffMs: options.baseBackoffMs ?? 250,
      maxBackoffMs: options.maxBackoffMs ?? 5_000,
      maxReconnects: options.maxReconnects ?? 8,
      conflictPolicy: options.conflictPolicy ?? 'existing-wins',
      historyLimit: options.historyLimit ?? 500,
    };
  }

  get bars(): readonly Bar[] { return this.store.all(); }
  get currentState(): FeedState { return this.state; }
  get isDemo(): boolean { return this.adapter.id === 'demo'; }

  setAdapter(adapter: DataAdapter): void {
    this.stop();
    this.adapter = adapter;
  }

  /** Fetches REST history and applies it without opening a live stream. */
  async loadHistory(symbol: SymbolInfo, timeframe: AnyTimeframe, limit = this.options.historyLimit): Promise<readonly Bar[]> {
    const history = isRangeTimeframe(timeframe)
      ? await loadRangeHistory(this.adapter, symbol, timeframe, limit, rangeMinTick(symbol))
      : await this.adapter.fetchHistory({ symbol: symbol.symbol, timeframe, limit });
    const closed = history.filter((b) => !b.forming);
    const forming = history.find((b) => b.forming) ?? null;
    this.store.setClosedBars(closed);
    if (forming !== null) this.store.upsertForming(forming);
    return this.store.all();
  }

  /**
   * REST history (or preloaded history) -> WebSocket live handoff with reconnect,
   * gap refetch and coalescing. When `options.history` is supplied the WebSocket is
   * opened immediately, in parallel with any gap backfill, without a duplicate REST
   * history fetch.
   */
  start(
    symbol: SymbolInfo,
    timeframe: AnyTimeframe,
    onBar: (bar: Bar) => void,
    onState: (state: FeedState, detail?: string) => void,
    options: LiveFeedStartOptions | readonly Bar[] = {},
  ): Unsubscribe {
    this.stop();
    const token = ++this.bootToken;
    this.stopped = false;
    this.symbol = symbol;
    this.timeframe = timeframe;
    this.rangeAggregator = isRangeTimeframe(timeframe)
      ? new LiveRangeAggregator(timeframe, { minTick: rangeMinTick(symbol) })
      : null;
    this.rangeSeeded = false;
    this.rangeSkipReplay = false;
    this.lastAcceptedTrade = null;
    this.onBar = onBar;
    this.onState = onState;
    this.reconnectAttempts = 0;
    this.lastLiveAt = this.clock();
    this.store.clear();
    this.setState(this.isDemo ? 'DEMO' : 'CONNECTING');

    this.heartbeatTimer = setInterval(() => this.checkStale(), 500);

    const preload: LiveFeedStartOptions = Array.isArray(options)
      ? { history: options as readonly Bar[] }
      : options as LiveFeedStartOptions;
    if (preload.history !== undefined && preload.history.length > 0) {
      try {
        this.seedHistory(preload.history);
        for (const bar of this.store.all()) onBar(bar);
        if (this.isDemo) this.setState('DEMO');
        const needsBackfill = this.shouldBackfill(timeframe);
        this.connect();
        if (needsBackfill) void this.refetchGaps(symbol, timeframe);
      } catch {
        if (this.stopped || token !== this.bootToken) return () => this.stop();
        this.store.clear();
        void this.fetchInitialHistory(token, symbol, timeframe, onBar);
      }
      return () => this.stop();
    }

    void this.fetchInitialHistory(token, symbol, timeframe, onBar);
    return () => this.stop();
  }

  /** Seeds the series store from preloaded closed history plus an optional forming bar. */
  private seedHistory(history: readonly Bar[]): void {
    const closed = history.filter((b) => !b.forming);
    const forming = history.find((b) => b.forming) ?? null;
    this.store.setClosedBars(closed);
    if (forming !== null) this.store.upsertForming(forming);
  }

  /** True when cached history ends before the current bucket and needs a parallel gap fill. */
  private shouldBackfill(timeframe: AnyTimeframe): boolean {
    if (this.isDemo || isRangeTimeframe(timeframe) || timeframe.unit === 'ticks') return false;
    const last = this.store.closed[this.store.closed.length - 1];
    if (last === undefined) return true;
    const anchor = venueBucketAnchor(this.adapter.id, timeframe);
    return bucketOpenMs(this.clock(), timeframe, anchor) > bucketEndMs(last.time, timeframe, anchor);
  }

  /** Legacy startup path: one REST history fetch followed by WebSocket connect. */
  private async fetchInitialHistory(
    token: number,
    symbol: SymbolInfo,
    timeframe: AnyTimeframe,
    onBar: (bar: Bar) => void,
  ): Promise<void> {
    try {
      const history = await this.loadHistory(symbol, timeframe);
      if (this.stopped || token !== this.bootToken) return;
      for (const bar of history) onBar(bar);
      if (this.isDemo) this.setState('DEMO');
      this.connect();
    } catch (error) {
      if (this.stopped || token !== this.bootToken) return;
      const detail = error instanceof Error ? error.message : String(error);
      this.setState('ERROR', detail.replace(/\s+/g, ' ').trim().slice(0, 300));
    }
  }

  stop(): void {
    this.stopped = true;
    this.bootToken++;
    if (this.unsubscribeFeed !== null) {
      this.unsubscribeFeed();
      this.unsubscribeFeed = null;
    }
    this.clearTimers();
    this.pending.clear();
    this.onBar = null;
    this.onState = null;
    this.symbol = null;
    this.timeframe = null;
    this.rangeAggregator = null;
    this.rangeSeeded = false;
    this.rangeSkipReplay = false;
    this.lastAcceptedTrade = null;
  }

  private clearTimers(): void {
    if (this.reconnectTimer !== null) { clearTimeout(this.reconnectTimer); this.reconnectTimer = null; }
    if (this.flushTimer !== null) { clearTimeout(this.flushTimer); this.flushTimer = null; }
    if (this.heartbeatTimer !== null) { clearInterval(this.heartbeatTimer); this.heartbeatTimer = null; }
  }

  private setState(next: FeedState, detail?: string): void {
    if (this.stopped) return;
    if (this.state === next && this.lastDetail === detail) return;
    this.state = next;
    this.lastDetail = detail;
    this.onState?.(next, detail);
  }

  private connect(): void {
    if (this.stopped || this.symbol === null || this.timeframe === null) return;
    const symbol = this.symbol;
    const timeframe = this.timeframe;
    const wasReconnect = this.reconnectAttempts > 0;
    const token = this.bootToken;
    const status: FeedStatusListener = (statusValue, detail) => {
      if (this.stopped) return;
      if (statusValue === 'LIVE') {
        this.reconnectAttempts = 0;
        this.lastLiveAt = this.clock();
        if (wasReconnect && !isRangeTimeframe(timeframe)) void this.refetchGaps(symbol, timeframe);
        this.setState(this.isDemo ? 'DEMO' : 'LIVE');
        if (detail !== undefined && detail.length > 0) this.checkStale();
      } else if (statusValue === 'RECONNECTING') {
        this.setState('RECONNECTING', detail);
        this.scheduleReconnect();
      } else if (statusValue === 'STALE') {
        this.setState('STALE', detail);
      } else {
        this.setState('ERROR', detail);
        this.scheduleReconnect();
      }
    };
    if (this.rangeAggregator !== null) {
      const aggregator = this.rangeAggregator;
      if (!this.rangeSeeded) {
        const active = this.store.forming;
        if (active !== null) {
          aggregator.seedForming(active, this.store.closed[this.store.closed.length - 1]?.time ?? -1);
        }
        this.rangeSeeded = true;
      }
      this.unsubscribeFeed = this.adapter.subscribeTrades(symbol.symbol, (trade) => {
        if (this.stopped || token !== this.bootToken) return;
        if (this.rangeSkipReplay && this.lastAcceptedTrade !== null
          && trade.time === this.lastAcceptedTrade.time
          && trade.price === this.lastAcceptedTrade.price
          && trade.size === this.lastAcceptedTrade.size) {
          this.rangeSkipReplay = false;
          return;
        }
        this.rangeSkipReplay = false;
        try {
          this.lastLiveAt = this.clock();
          for (const closed of aggregator.pushTrade(trade)) this.queueBar(closed, symbol, timeframe);
          const forming = aggregator.forming;
          if (forming !== null) this.queueBar(forming, symbol, timeframe);
          this.lastAcceptedTrade = trade;
          this.setState(this.isDemo ? 'DEMO' : 'LIVE');
        } catch {
          this.setState('ERROR');
        }
      }, status);
      return;
    }
    this.unsubscribeFeed = this.adapter.subscribeBars(symbol.symbol, timeframe as Timeframe, (bar) => {
      if (this.stopped || token !== this.bootToken) return;
      this.lastLiveAt = this.clock();
      this.queueBar(bar, symbol, timeframe);
      this.setState(this.isDemo ? 'DEMO' : 'LIVE');
    }, status);
  }

  private scheduleReconnect(): void {
    if (this.stopped || this.reconnectTimer !== null) return;
    if (this.isDemo) {
      this.setState('DEMO');
      return;
    }
    this.reconnectAttempts++;
    if (this.reconnectAttempts > this.options.maxReconnects) {
      this.setState('OFFLINE', 'Reconnect attempts exhausted');
      return;
    }
    this.setState('RECONNECTING', this.lastDetail ?? `Reconnect attempt ${this.reconnectAttempts}`);
    if (this.rangeAggregator !== null) this.rangeSkipReplay = true;
    if (this.unsubscribeFeed !== null) {
      this.unsubscribeFeed();
      this.unsubscribeFeed = null;
    }
    const exponent = Math.min(this.reconnectAttempts - 1, 20);
    const delay = Math.min(this.options.maxBackoffMs, this.options.baseBackoffMs * 2 ** exponent);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.connect();
    }, delay);
  }

  /** Buffers incoming bars so at most one commit per open time happens per frame. */
  private queueBar(bar: Bar, symbol: SymbolInfo, timeframe: AnyTimeframe): void {
    this.pending.set(bar.time, bar);
    if (this.flushTimer === null) {
      this.flushTimer = setTimeout(() => {
        this.flushTimer = null;
        this.flushPending(symbol, timeframe);
      }, this.options.coalesceMs);
    }
  }

  private flushPending(symbol: SymbolInfo, timeframe: AnyTimeframe): void {
    if (this.stopped || this.pending.size === 0) return;
    const batch = [...this.pending.values()].sort((a, b) => a.time - b.time);
    this.pending.clear();
    for (const bar of batch) {
      const active = this.store.forming;
      if (bar.forming) {
        if (active !== null && active.time !== bar.time) {
          this.store.finalize({ ...active, forming: false });
        }
        try {
          this.store.upsertForming(bar);
          this.onBar?.(bar);
        } catch {
          // Provider emitted a stale forming bucket; ignore without rewriting closed history.
        }
      } else {
        let applied = false;
        if (active !== null && active.time === bar.time) {
          applied = this.store.finalize(bar);
        } else if (this.store.lastTime === null || bar.time > this.store.lastTime) {
          // A gap jump past the active forming bucket finalizes its last known snapshot
          // instead of silently discarding it via setClosedBars.
          if (active !== null && active.time < bar.time) {
            const previousClosed = { ...active, forming: false };
            if (this.store.finalize(previousClosed)) this.onBar?.(previousClosed);
          }
          this.store.setClosedBars([...this.store.closed, bar]);
          applied = true;
        }
        if (applied) this.onBar?.(bar);
      }
    }
    this.checkDelayed(batch[batch.length - 1] as Bar, symbol, timeframe);
  }

  private checkDelayed(bar: Bar, symbol: SymbolInfo, timeframe: AnyTimeframe): void {
    if (this.isDemo || this.state === 'OFFLINE' || this.state === 'ERROR') return;
    const ms = timeframeMs(timeframe);
    const reference = ms === null ? bar.time : bucketEndMs(bar.time, timeframe);
    const age = this.clock() - reference;
    if (age > this.options.delayedMs) {
      this.setState('DELAYED');
      void this.refetchGaps(symbol, timeframe);
    } else if (this.state === 'DELAYED' || this.state === 'LIVE') {
      this.setState('LIVE');
    }
  }

  private checkStale(): void {
    if (this.stopped || this.isDemo) return;
    if (this.state !== 'LIVE' && this.state !== 'DELAYED') return;
    if (this.clock() - this.lastLiveAt >= this.options.staleMs) {
      this.setState('STALE');
      if (this.symbol !== null && this.timeframe !== null) {
        void this.refetchGaps(this.symbol, this.timeframe);
      }
    }
  }

  /** Refetches recent history after reconnect or staleness and fills detected gaps. */
  async refetchGaps(symbol: SymbolInfo, timeframe: AnyTimeframe): Promise<void> {
    // Range and tick bars are trade-derived with no UTC buckets; reconnect keeps the
    // same in-memory aggregator and never rewrites closed history from REST candles.
    if (isRangeTimeframe(timeframe) || timeframe.unit === 'ticks') return;
    const token = this.bootToken;
    const anchor = venueBucketAnchor(this.adapter.id, timeframe);
    try {
      const recent = await this.adapter.fetchHistory({
        symbol: symbol.symbol,
        timeframe,
        limit: this.options.historyLimit,
        endTime: this.clock(),
      });
      if (this.stopped || token !== this.bootToken) return;
      this.applyBackfill(recent.filter((b) => !b.forming));
      const gaps = detectGaps(this.store.closed, timeframe, this.clock(), anchor);
      for (const gap of gaps.slice(0, 5)) {
        if (this.stopped || token !== this.bootToken) return;
        const filling = await this.adapter.fetchHistory({
          symbol: symbol.symbol,
          timeframe,
          limit: Math.min(gap.missing + 1, this.options.historyLimit),
          endTime: gap.to - 1,
        });
        if (this.stopped || token !== this.bootToken) return;
        this.applyBackfill(filling.filter((b) => !b.forming));
      }
    } catch {
      if (!this.stopped && token === this.bootToken && !this.isDemo) this.setState('RECONNECTING');
    }
  }

  private applyBackfill(incoming: readonly Bar[]): void {
    if (incoming.length === 0) return;
    const before = new Set(this.store.closed.map((b) => b.time));
    const active = this.store.forming;
    const merged = mergeBackfill(this.store.closed, incoming, (this.timeframe as Timeframe | null) ?? { id: '1m', value: 1, unit: 'minutes' }, this.options.conflictPolicy);
    this.store.setClosedBars(merged.bars);
    if (active !== null && active.time > (this.store.lastTime ?? -1)) this.store.upsertForming(active);
    for (const bar of merged.bars) {
      if (!before.has(bar.time)) this.onBar?.(bar);
    }
  }
}