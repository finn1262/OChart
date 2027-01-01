import type { Bar, FeedState, SymbolInfo, Timeframe } from '../shared/types.js';
import type { DataAdapter, FeedStatusListener, Unsubscribe } from '../shared/contracts.js';
import { detectGaps, mergeBackfill, type ConflictPolicy } from './gap.js';
import { SeriesStore } from './series.js';
import { bucketEndMs, bucketOpenMs, timeframeMs } from './timeframes.js';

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
  private timeframe: Timeframe | null = null;
  private onBar: ((bar: Bar) => void) | null = null;
  private onState: ((state: FeedState) => void) | null = null;
  private state: FeedState = 'OFFLINE';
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
  async loadHistory(symbol: SymbolInfo, timeframe: Timeframe, limit = this.options.historyLimit): Promise<readonly Bar[]> {
    const history = await this.adapter.fetchHistory({ symbol: symbol.symbol, timeframe, limit });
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
    timeframe: Timeframe,
    onBar: (bar: Bar) => void,
    onState: (state: FeedState) => void,
    options: LiveFeedStartOptions | readonly Bar[] = {},
  ): Unsubscribe {
    this.stop();
    const token = ++this.bootToken;
    this.stopped = false;
    this.symbol = symbol;
    this.timeframe = timeframe;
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
  private shouldBackfill(timeframe: Timeframe): boolean {
    if (this.isDemo || timeframeMs(timeframe) === null) return false;
    const last = this.store.closed[this.store.closed.length - 1];
    if (last === undefined) return true;
    return bucketOpenMs(this.clock(), timeframe) > bucketEndMs(last.time, timeframe);
  }

  /** Legacy startup path: one REST history fetch followed by WebSocket connect. */
  private async fetchInitialHistory(
    token: number,
    symbol: SymbolInfo,
    timeframe: Timeframe,
    onBar: (bar: Bar) => void,
  ): Promise<void> {
    try {
      const history = await this.loadHistory(symbol, timeframe);
      if (this.stopped || token !== this.bootToken) return;
      for (const bar of history) onBar(bar);
      if (this.isDemo) this.setState('DEMO');
      this.connect();
    } catch {
      if (this.stopped || token !== this.bootToken) return;
      this.setState('ERROR');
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
  }

  private clearTimers(): void {
    if (this.reconnectTimer !== null) { clearTimeout(this.reconnectTimer); this.reconnectTimer = null; }
    if (this.flushTimer !== null) { clearTimeout(this.flushTimer); this.flushTimer = null; }
    if (this.heartbeatTimer !== null) { clearInterval(this.heartbeatTimer); this.heartbeatTimer = null; }
  }

  private setState(next: FeedState): void {
    if (this.stopped || this.state === next) return;
    this.state = next;
    this.onState?.(next);
  }

  private connect(): void {
    if (this.stopped || this.symbol === null || this.timeframe === null) return;
    const symbol = this.symbol;
    const timeframe = this.timeframe;
    const wasReconnect = this.reconnectAttempts > 0;
    const status: FeedStatusListener = (statusValue, detail) => {
      if (this.stopped) return;
      if (statusValue === 'LIVE') {
        this.reconnectAttempts = 0;
        this.lastLiveAt = this.clock();
        if (wasReconnect) void this.refetchGaps(symbol, timeframe);
        this.setState(this.isDemo ? 'DEMO' : 'LIVE');
        if (detail !== undefined && detail.length > 0) this.checkStale();
      } else if (statusValue === 'RECONNECTING') {
        this.scheduleReconnect();
      } else if (statusValue === 'STALE') {
        this.setState('STALE');
      } else {
        this.scheduleReconnect();
      }
    };
    const token = this.bootToken;
    this.unsubscribeFeed = this.adapter.subscribeBars(symbol.symbol, timeframe, (bar) => {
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
      this.setState('OFFLINE');
      return;
    }
    this.setState('RECONNECTING');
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
  private queueBar(bar: Bar, symbol: SymbolInfo, timeframe: Timeframe): void {
    this.pending.set(bar.time, bar);
    if (this.flushTimer === null) {
      this.flushTimer = setTimeout(() => {
        this.flushTimer = null;
        this.flushPending(symbol, timeframe);
      }, this.options.coalesceMs);
    }
  }

  private flushPending(symbol: SymbolInfo, timeframe: Timeframe): void {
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

  private checkDelayed(bar: Bar, symbol: SymbolInfo, timeframe: Timeframe): void {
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
  async refetchGaps(symbol: SymbolInfo, timeframe: Timeframe): Promise<void> {
    const token = this.bootToken;
    try {
      const recent = await this.adapter.fetchHistory({
        symbol: symbol.symbol,
        timeframe,
        limit: this.options.historyLimit,
        endTime: this.clock(),
      });
      if (this.stopped || token !== this.bootToken) return;
      this.applyBackfill(recent.filter((b) => !b.forming));
      const gaps = detectGaps(this.store.closed, timeframe, this.clock());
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
    const merged = mergeBackfill(this.store.closed, incoming, this.timeframe ?? { id: '1m', value: 1, unit: 'minutes' }, this.options.conflictPolicy);
    this.store.setClosedBars(merged.bars);
    if (active !== null && active.time > (this.store.lastTime ?? -1)) this.store.upsertForming(active);
    for (const bar of merged.bars) {
      if (!before.has(bar.time)) this.onBar?.(bar);
    }
  }
}