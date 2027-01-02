import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Bar, SymbolInfo, Timeframe, Trade } from '../../src/shared/types.js';
import type {
  AdapterCapabilities, DataAdapter, FeedStatusListener, HistoryRequest, Unsubscribe,
} from '../../src/shared/contracts.js';
import { aggregateRangeBars, LiveRangeAggregator } from '../../src/data/aggregation.js';
import { LiveFeed, loadRangeHistory, rangeMinTick } from '../../src/data/LiveFeed.js';
import { createMockBridge } from './helpers.js';
import { DemoAdapter } from '../../src/data/adapters/demo.js';
import { createAdapter } from '../../src/data/adapters/index.js';
import { parseRangeTimeframe, type RangeTimeframe } from '../../src/data/timeframes.js';

const R1 = parseRangeTimeframe('1R') as RangeTimeframe;
const R2 = parseRangeTimeframe('2R') as RangeTimeframe;
const R5 = parseRangeTimeframe('5R') as RangeTimeframe;
const BASE = Date.UTC(2027, 0, 1);
const sym: SymbolInfo = { symbol: 'SIMBTC', description: 'Synthetic', venue: 'binance', market: 'spot', tickSize: 0.5 };
const trade = (time: number, price: number, size = 1): Trade => Object.freeze({ time, price, size });

/** Controllable trade-only adapter for deterministic LiveFeed range tests. */
class TradeAdapter implements DataAdapter {
  readonly id = 'trade-test';
  readonly name = 'Trade Test';
  readonly capabilities: AdapterCapabilities = {
    history: false, trades: true, bars: false, symbolDiscovery: false, maxHistoryBars: 0,
  };
  history: Trade[] = [];
  historyCalls: HistoryRequest[] = [];
  tradeLimits: number[] = [];
  subscribeCount = 0;
  private tradeHandler: ((trade: Trade) => void) | null = null;
  private statusHandler: FeedStatusListener | null = null;

  async fetchHistory(request: HistoryRequest): Promise<Bar[]> {
    this.historyCalls.push(request);
    return [];
  }
  async fetchTrades(_symbol: string, limit: number): Promise<Trade[]> {
    this.tradeLimits.push(limit);
    return [...this.history];
  }
  subscribeTrades(_symbol: string, onTrade: (trade: Trade) => void, onStatus: FeedStatusListener): Unsubscribe {
    this.subscribeCount++;
    this.tradeHandler = onTrade;
    this.statusHandler = onStatus;
    return () => { this.tradeHandler = null; this.statusHandler = null; };
  }
  subscribeBars(): Unsubscribe {
    throw new Error('subscribeBars must not be used for range timeframes');
  }
  async discoverSymbols(): Promise<SymbolInfo[]> { return [sym]; }
  emitTrade(next: Trade): void { this.tradeHandler?.(next); }
  emitStatus(status: 'LIVE' | 'RECONNECTING' | 'STALE' | 'ERROR'): void { this.statusHandler?.(status); }
}

function assertSeriesInvariants(bars: readonly Bar[]): void {
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i] as Bar;
    expect(Number.isFinite(bar.time)).toBe(true);
    expect(bar.high).toBeGreaterThanOrEqual(Math.max(bar.open, bar.close));
    expect(bar.low).toBeLessThanOrEqual(Math.min(bar.open, bar.close));
    if (i > 0) expect(bar.time).toBeGreaterThan((bars[i - 1] as Bar).time);
  }
  expect(bars.filter((b) => b.forming).length).toBeLessThanOrEqual(1);
}

function assertEmissionOrder(bars: readonly Bar[]): void {
  let lastClosed = -1;
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i] as Bar;
    if (i > 0) expect(bar.time).toBeGreaterThanOrEqual((bars[i - 1] as Bar).time);
    if (!bar.forming) {
      expect(bar.time).toBeGreaterThan(lastClosed);
      lastClosed = bar.time;
    }
  }
}

afterEach(() => { vi.useRealTimers(); });

describe('live trade-derived range bars', () => {
  it('closes on crossing by range size, includes the triggering trade and keeps a forming tail', () => {
    const agg = new LiveRangeAggregator(R2, { minTick: 0.5 });
    expect(agg.pushTrade(trade(BASE, 100, 1))).toEqual([]);
    expect(agg.forming).toEqual({ time: BASE, open: 100, high: 100, low: 100, close: 100, volume: 1, forming: true });
    expect(agg.pushTrade(trade(BASE + 100, 100.5, 2))).toEqual([]);
    expect(agg.forming).toMatchObject({ high: 100.5, close: 100.5, volume: 3, forming: true });

    const first = agg.pushTrade(trade(BASE + 200, 101, 3));
    expect(first).toEqual([{ time: BASE, open: 100, high: 101, low: 100, close: 101, volume: 6 }]);
    expect(agg.lastClosedBarTime).toBe(BASE);
    expect(agg.forming).toEqual({ time: BASE + 200, open: 101, high: 101, low: 101, close: 101, volume: 3, forming: true });

    const second = agg.pushTrade(trade(BASE + 200, 100, 1));
    expect(second).toEqual([{ time: BASE + 200, open: 101, high: 101, low: 100, close: 100, volume: 4 }]);
    expect(agg.forming?.time).toBe(BASE + 201);
    expect(agg.pushTrade(trade(BASE + 500, 100.25, 1))).toEqual([]);

    const trades = [
      trade(BASE, 100, 1), trade(BASE + 100, 100.5, 2), trade(BASE + 200, 101, 3),
      trade(BASE + 200, 100, 1), trade(BASE + 500, 100.25, 1),
    ];
    expect(aggregateRangeBars(trades, R2, { minTick: 0.5 })).toEqual({
      closed: [...first, ...second],
      forming: agg.forming,
    });
    assertSeriesInvariants([...first, ...second, agg.forming as Bar]);
  });

  it('matches batch aggregation over equal-millisecond trades, gaps and oscillating prices', () => {
    let seed = 0x1234_5678;
    const rand = (): number => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed / 4294967296;
    };
    const trades: Trade[] = [];
    let time = BASE;
    let price = 100;
    for (let i = 0; i < 300; i++) {
      if (i > 0) time += rand() < 0.35 ? 0 : (rand() < 0.1 ? 90_000 : 7);
      price = Math.max(1, Math.round((price + (rand() - 0.5) * 1.4) * 100) / 100);
      trades.push(trade(time, price, Math.round(rand() * 100) / 100));
    }

    const agg = new LiveRangeAggregator(R5, { minTick: 0.25 });
    const closed: Bar[] = [];
    for (const next of trades) closed.push(...agg.pushTrade(next));
    const streamed = { closed, forming: agg.forming };
    const batched = aggregateRangeBars(trades, R5, { minTick: 0.25 });
    expect(streamed).toEqual(batched);
    expect(closed.length).toBeGreaterThan(3);
    assertSeriesInvariants([...closed, ...(agg.forming === null ? [] : [agg.forming])]);
  });

  it('continues a seeded forming bar and drops out-of-order trades', () => {
    const agg = new LiveRangeAggregator(R2, { minTick: 0.5 });
    agg.seedForming({ time: BASE, open: 100, high: 100.5, low: 99.5, close: 100.25, volume: 4, forming: true }, BASE - 1000);
    expect(agg.pushTrade(trade(BASE - 2, 50, 99))).toEqual([]);
    expect(agg.pushTrade(trade(BASE + 10, 101, 1))).toEqual([
      { time: BASE, open: 100, high: 101, low: 99.5, close: 101, volume: 5 },
    ]);
    expect(agg.pushTrade(trade(BASE + 10, 100, 1))).toEqual([
      { time: BASE + 10, open: 101, high: 101, low: 100, close: 100, volume: 2 },
    ]);
    expect(agg.forming?.time).toBe(BASE + 11);
    expect(() => agg.seedForming({ ...(agg.forming as Bar), forming: false }, BASE)).toThrow(/forming bar/);
  });

  it('feeds range history from trades without touching candle history', async () => {
    const adapter = new TradeAdapter();
    adapter.history = [trade(BASE, 100, 1), trade(BASE + 10, 100.5, 2), trade(BASE + 20, 101, 3)];
    const history = await loadRangeHistory(adapter, sym, R2, 10);
    expect(adapter.historyCalls).toHaveLength(0);
    expect(adapter.tradeLimits).toEqual([1000]);
    expect(history).toEqual([
      { time: BASE, open: 100, high: 101, low: 100, close: 101, volume: 6 },
      { time: BASE + 20, open: 101, high: 101, low: 101, close: 101, volume: 3, forming: true },
    ]);
  });

  it('builds live range bars from trades, handles a time gap and never rewrites closed bars', async () => {
    vi.useFakeTimers();
    const adapter = new TradeAdapter();
    adapter.history = [trade(BASE, 100, 1), trade(BASE + 10, 100.5, 2)];
    const feed = new LiveFeed(adapter, { coalesceMs: 16, now: () => BASE + 1000 });
    const emitted: Bar[] = [];
    const stop = feed.start(sym, R2, (bar) => emitted.push(bar), () => undefined);
    await vi.advanceTimersByTimeAsync(0);
    expect(adapter.subscribeCount).toBe(1);
    expect(adapter.historyCalls).toHaveLength(0);
    expect(feed.bars).toEqual([
      { time: BASE, open: 100, high: 100.5, low: 100, close: 100.5, volume: 3, forming: true },
    ]);

    // Large UTC gap: no synthetic bars are invented between the old and new trade times.
    const gapTime = BASE + 3_600_000;
    adapter.emitTrade(trade(gapTime, 101, 4)); // crosses +1.0 from seeded open 100
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.bars).toEqual([
      { time: BASE, open: 100, high: 101, low: 100, close: 101, volume: 7, forming: false },
      { time: gapTime, open: 101, high: 101, low: 101, close: 101, volume: 4, forming: true },
    ]);

    adapter.emitTrade(trade(gapTime + 5000, 100, 2)); // -1.0 from 101 closes next bar
    await vi.advanceTimersByTimeAsync(16);
    assertSeriesInvariants(feed.bars);
    expect(feed.bars).toEqual([
      { time: BASE, open: 100, high: 101, low: 100, close: 101, volume: 7, forming: false },
      { time: gapTime, open: 101, high: 101, low: 100, close: 100, volume: 6, forming: false },
      { time: gapTime + 5000, open: 100, high: 100, low: 100, close: 100, volume: 2, forming: true },
    ]);
    expect(emitted.length).toBeGreaterThan(0);
    assertEmissionOrder(emitted);
    stop();
  });

  it('preserves forming-bar state and closed history across reconnect', async () => {
    vi.useFakeTimers();
    const adapter = new TradeAdapter();
    adapter.history = [trade(BASE, 100, 1)];
    const feed = new LiveFeed(adapter, {
      coalesceMs: 16, now: () => BASE + 1000, baseBackoffMs: 250, maxBackoffMs: 500,
    });
    const stop = feed.start(sym, R2, () => undefined, () => undefined);
    await vi.advanceTimersByTimeAsync(0);

    adapter.emitTrade(trade(BASE + 10, 100.5, 2));
    await vi.advanceTimersByTimeAsync(16);
    const beforeReconnect = feed.bars.map((b) => ({ ...b }));
    expect(beforeReconnect.at(-1)).toMatchObject({ time: BASE, open: 100, close: 100.5, forming: true });

    adapter.emitStatus('RECONNECTING');
    expect(feed.currentState).toBe('RECONNECTING');
    await vi.advanceTimersByTimeAsync(250);
    expect(adapter.subscribeCount).toBe(2);
    expect(adapter.historyCalls).toHaveLength(0);

    adapter.emitStatus('LIVE');
    // Replayed overlap trade from the socket must not double-count volume or close early.
    adapter.emitTrade(trade(BASE + 10, 100.5, 2));
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.bars).toEqual(beforeReconnect);

    adapter.emitTrade(trade(BASE + 20, 101, 3)); // crosses +1.0 from opening reference 100
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.bars).toEqual([
      { time: BASE, open: 100, high: 101, low: 100, close: 101, volume: 6, forming: false },
      { time: BASE + 20, open: 101, high: 101, low: 101, close: 101, volume: 3, forming: true },
    ]);
    assertSeriesInvariants(feed.bars);
    stop();
  });

  it('keeps the DEMO feed working in DEMO state for range timeframes', async () => {
    vi.useFakeTimers();
    const feed = new LiveFeed(new DemoAdapter(), { coalesceMs: 16 });
    const states: string[] = [];
    const stop = feed.start({ symbol: 'DEMO-BTC', description: 'Synthetic', venue: 'demo', market: 'spot' }, R5, () => undefined, (s) => states.push(s));
    await vi.advanceTimersByTimeAsync(4000);
    expect(states.every((s) => s === 'DEMO')).toBe(true);
    expect(feed.currentState).toBe('DEMO');
    expect(feed.bars.length).toBeGreaterThan(0);
    assertSeriesInvariants(feed.bars);
    stop();
  });

  it('routes BridgeVenueAdapter range history and live subscription through trades only', async () => {
    const mock = createMockBridge({
      'https://data-api.binance.vision/api/v3/aggTrades': JSON.stringify([
        { a: 1, p: '100', q: '1', T: BASE, m: true },
        { a: 2, p: '100.5', q: '2', T: BASE + 10, m: true },
        { a: 3, p: '101', q: '3', T: BASE + 20, m: false },
      ]),
    });
    const adapter = createAdapter('binance', mock.bridge);
    const history = await adapter.fetchHistory({ symbol: 'SIMBTCUSDT', timeframe: R1 as unknown as Timeframe, limit: 10 });
    expect(mock.requests.every((r) => r.url.includes('aggTrades'))).toBe(true);
    expect(history).toEqual([
      { time: BASE, open: 100, high: 101, low: 100, close: 101, volume: 6 },
      { time: BASE + 20, open: 101, high: 101, low: 101, close: 101, volume: 3, forming: true },
    ]);

    const bars: Bar[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', R1, (b) => bars.push(b), () => undefined);
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets).toHaveLength(1);
    expect(mock.sockets[0]?.url).toContain('@aggTrade');
    mock.emitMessage(0, JSON.stringify({ e: 'trade', T: BASE + 100, p: '100', q: '1', m: true }));
    mock.emitMessage(0, JSON.stringify({ e: 'trade', T: BASE + 101, p: '100.5', q: '2', m: true }));
    mock.emitMessage(0, JSON.stringify({ e: 'trade', T: BASE + 102, p: '101', q: '3', m: false }));
    expect(bars.at(-1)).toEqual({ time: BASE + 102, open: 101, high: 101, low: 101, close: 101, volume: 3, forming: true });
    expect(bars.at(-2)).toEqual({ time: BASE + 100, open: 100, high: 101, low: 100, close: 101, volume: 6 });
    assertEmissionOrder(bars);
    unsub();
    expect(mock.sockets[0]?.closed).toBe(true);
  });
});

describe('range minTick propagation (#212 review)', () => {
  it('uses the same symbol tickSize for range history and live aggregation', async () => {
    const adapter = new TradeAdapter();
    const minTick = rangeMinTick(sym);
    expect(minTick).toBe(sym.tickSize);
    adapter.history = [
      trade(BASE, 100),
      trade(BASE + 1000, 100 + R5.value * (minTick ?? 1)),
      trade(BASE + 2000, 100 + 2 * R5.value * (minTick ?? 1)),
    ];
    const history = await loadRangeHistory(adapter, sym, R5, 10, minTick);
    expect(history.length).toBeGreaterThanOrEqual(2);
    expect(history[0]?.high).toBeCloseTo(100 + R5.value * (minTick ?? 1), 6);
    const withDefaultTick = await loadRangeHistory(adapter, sym, R5, 10, 1);
    expect(withDefaultTick.length).toBeLessThan(history.length);
  });
});
