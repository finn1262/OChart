import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Bar, SymbolInfo, Timeframe } from '../../src/shared/types.js';
import type {
  AdapterCapabilities, DataAdapter, FeedStatusListener, HistoryRequest, Unsubscribe,
} from '../../src/shared/contracts.js';
import { LiveFeed } from '../../src/data/LiveFeed.js';
import { DemoAdapter } from '../../src/data/adapters/demo.js';
import { parseTimeframe } from '../../src/data/timeframes.js';

const MIN = 60_000;
const BASE = Date.UTC(2023, 0, 1);
const sym: SymbolInfo = { symbol: 'SIMBTC', description: 'Synthetic', venue: 'binance', market: 'spot' };
const tf: Timeframe = parseTimeframe('1m');
const mkBar = (index: number, close = 100 + index, forming = false): Bar => ({
  time: BASE + index * MIN, open: close, high: close + 1, low: close - 1, close, volume: 2,
  ...(forming ? { forming: true } : {}),
});

class ControllableAdapter implements DataAdapter {
  readonly id = 'test';
  readonly name = 'Test Adapter';
  readonly capabilities: AdapterCapabilities = { history: true, trades: false, bars: true, symbolDiscovery: false, maxHistoryBars: 1000 };
  history: Bar[] = [mkBar(0), mkBar(1), mkBar(2), mkBar(3)];
  failHistory = false;
  fetchCalls: HistoryRequest[] = [];
  subscribeCount = 0;
  private barHandler: ((bar: Bar) => void) | null = null;
  private statusHandler: FeedStatusListener | null = null;

  async fetchHistory(request: HistoryRequest): Promise<Bar[]> {
    this.fetchCalls.push(request);
    if (this.failHistory) throw new Error('history failed');
    return [...this.history];
  }
  async fetchTrades(): Promise<never> { throw new Error('unsupported'); }
  subscribeBars(_symbol: string, _timeframe: Timeframe, onBar: (bar: Bar) => void, onStatus: FeedStatusListener): Unsubscribe {
    this.subscribeCount++;
    this.barHandler = onBar;
    this.statusHandler = onStatus;
    return () => { this.barHandler = null; this.statusHandler = null; };
  }
  subscribeTrades(): Unsubscribe { return () => undefined; }
  async discoverSymbols(): Promise<SymbolInfo[]> { return [sym]; }
  emitBar(bar: Bar): void { this.barHandler?.(bar); }
  emitStatus(status: 'LIVE' | 'RECONNECTING' | 'STALE' | 'ERROR', detail?: string): void {
    this.statusHandler?.(status, detail);
  }
}

afterEach(() => { vi.useRealTimers(); });

describe('LiveFeed', () => {
  it('hands REST history off to WebSocket and coalesces newest-bar updates', async () => {
    vi.useFakeTimers();
    const adapter = new ControllableAdapter();
    const feed = new LiveFeed(adapter, { coalesceMs: 16 });
    const bars: Bar[] = [];
    const states: string[] = [];
    const stop = feed.start(sym, tf, (b) => bars.push(b), (s) => states.push(s));
    await vi.advanceTimersByTimeAsync(0);
    expect(bars.map((b) => b.time)).toEqual(adapter.history.map((b) => b.time));
    expect(states).toContain('CONNECTING');

    adapter.emitStatus('LIVE');
    expect(states).toContain('LIVE');
    adapter.emitBar(mkBar(4, 104, true));
    adapter.emitBar(mkBar(4, 105, true));
    adapter.emitBar(mkBar(4, 106, true));
    expect(bars).toHaveLength(4);
    await vi.advanceTimersByTimeAsync(16);
    expect(bars.slice(4)).toHaveLength(1);
    expect(bars[4]).toMatchObject({ time: BASE + 4 * MIN, close: 106, forming: true });
    expect(feed.bars).toHaveLength(5);
    stop();
  });

  it('reconnects with capped 250ms -> 5s backoff and refetches gaps on reconnect', async () => {
    vi.useFakeTimers();
    const now = BASE + 3 * MIN;
    const adapter = new ControllableAdapter();
    const feed = new LiveFeed(adapter, {
      now: () => now,
      coalesceMs: 16,
      baseBackoffMs: 250,
      maxBackoffMs: 5000,
      staleMs: 60_000,
      maxReconnects: 10,
    });
    const states: string[] = [];
    const stop = feed.start(sym, tf, () => undefined, (s) => states.push(s));
    await vi.advanceTimersByTimeAsync(0);
    const delays = [250, 500, 1000, 2000, 4000, 5000, 5000];
    for (let i = 0; i < delays.length; i++) {
      const before = adapter.subscribeCount;
      adapter.emitStatus('RECONNECTING');
      expect(feed.currentState).toBe('RECONNECTING');
      await vi.advanceTimersByTimeAsync((delays[i] as number) - 1);
      expect(adapter.subscribeCount).toBe(before);
      await vi.advanceTimersByTimeAsync(1);
      expect(adapter.subscribeCount).toBe(before + 1);
    }
    adapter.emitStatus('LIVE');
    await vi.advanceTimersByTimeAsync(0);
    expect(feed.currentState).toBe('LIVE');
    expect(adapter.fetchCalls.some((c) => c.endTime === now)).toBe(true);
    const times = feed.bars.map((b) => b.time);
    expect(new Set(times).size).toBe(times.length);
    expect([...times].every((t, i) => i === 0 || t > (times[i - 1] as number))).toBe(true);
    expect(states).toContain('RECONNECTING');
    stop();
  });

  it('transitions through STALE, DELAYED, OFFLINE and ERROR without showing stale data as live', async () => {
    vi.useFakeTimers();
    let now = BASE + 3 * MIN;
    const adapter = new ControllableAdapter();
    const feed = new LiveFeed(adapter, {
      now: () => now, staleMs: 1000, delayedMs: 1000, coalesceMs: 16,
      baseBackoffMs: 250, maxBackoffMs: 5000, maxReconnects: 2,
    });
    const states: string[] = [];
    const stop = feed.start(sym, tf, () => undefined, (s) => states.push(s));
    await vi.advanceTimersByTimeAsync(0);
    adapter.emitStatus('LIVE');
    expect(feed.currentState).toBe('LIVE');
    now += 1500;
    await vi.advanceTimersByTimeAsync(600);
    expect(feed.currentState).toBe('STALE');
    expect(states).toContain('STALE');

    adapter.emitStatus('LIVE');
    adapter.emitBar(mkBar(1, 110, true));
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.currentState).toBe('DELAYED');
    expect(states).toContain('DELAYED');

    adapter.emitStatus('RECONNECTING');
    await vi.advanceTimersByTimeAsync(250);
    adapter.emitStatus('RECONNECTING');
    await vi.advanceTimersByTimeAsync(500);
    adapter.emitStatus('RECONNECTING');
    expect(feed.currentState).toBe('OFFLINE');
    stop();

    const failing = new ControllableAdapter();
    failing.failHistory = true;
    const errorStates: string[] = [];
    const feed2 = new LiveFeed(failing, { now: () => now });
    const stop2 = feed2.start(sym, tf, () => undefined, (s) => errorStates.push(s));
    await vi.advanceTimersByTimeAsync(0);
    expect(errorStates).toContain('ERROR');
    stop2();
  });

  it('keeps the synthetic DEMO feed in DEMO state and never claims LIVE', async () => {
    vi.useFakeTimers();
    const feed = new LiveFeed(new DemoAdapter(), { coalesceMs: 16 });
    const states: string[] = [];
    const stop = feed.start({ symbol: 'DEMO-BTC', description: 'Synthetic', venue: 'demo', market: 'spot' }, tf, () => undefined, (s) => states.push(s));
    await vi.advanceTimersByTimeAsync(0);
    expect(feed.currentState).toBe('DEMO');
    expect(states.every((s) => s === 'DEMO')).toBe(true);
    stop();
  });

  it('seeds preloaded history without a duplicate REST fetch and subscribes synchronously', async () => {
    vi.useFakeTimers();
    const adapter = new ControllableAdapter();
    const feed = new LiveFeed(adapter, { now: () => BASE + 3 * MIN, coalesceMs: 16 });
    const bars: Bar[] = [];
    const states: string[] = [];
    const history = [mkBar(0), mkBar(1), mkBar(2)];
    const stop = feed.start(sym, tf, (b) => bars.push(b), (s) => states.push(s), { history });
    expect(adapter.subscribeCount).toBe(1);
    expect(adapter.fetchCalls).toHaveLength(0);
    expect(bars.map((b) => b.time)).toEqual(history.map((b) => b.time));
    expect(states).toContain('CONNECTING');
    await vi.advanceTimersByTimeAsync(0);
    expect(adapter.fetchCalls).toHaveLength(0);
    expect(feed.bars).toEqual(history);
    stop();
  });

  it('opens the WebSocket in parallel with gap backfill rather than waiting for it', async () => {
    vi.useFakeTimers();
    const adapter = new ControllableAdapter();
    const pending: ((bars: Bar[]) => void)[] = [];
    adapter.fetchHistory = (request) => {
      adapter.fetchCalls.push(request);
      return new Promise<Bar[]>((resolve) => pending.push(resolve));
    };
    const now = BASE + 10 * MIN;
    const feed = new LiveFeed(adapter, { now: () => now, coalesceMs: 16, staleMs: 60_000 });
    const bars: Bar[] = [];
    const stop = feed.start(sym, tf, (b) => bars.push(b), () => undefined, { history: [mkBar(0), mkBar(1), mkBar(2)] });
    expect(adapter.subscribeCount).toBe(1);
    expect(pending).toHaveLength(1);
    expect(bars).toHaveLength(3);

    adapter.emitStatus('LIVE');
    adapter.emitBar(mkBar(10, 110, true));
    await vi.advanceTimersByTimeAsync(16);
    expect(bars.at(-1)).toMatchObject({ time: now, close: 110, forming: true });
    expect(pending[0]).toBeDefined();

    // Backfill completes only after the WebSocket was already open and delivering bars.
    (pending[0] as (bars: Bar[]) => void)(Array.from({ length: 7 }, (_, i) => mkBar(i + 3, 103 + i)));
    await vi.advanceTimersByTimeAsync(0);
    expect(adapter.subscribeCount).toBe(1);
    expect(feed.bars.map((b) => b.time)).toContain(BASE + 3 * MIN);
    expect(feed.bars.at(-1)).toMatchObject({ time: now, forming: true });
    stop();
  });

  it('recovers via REST history when preloaded history fails validation', async () => {
    vi.useFakeTimers();
    const adapter = new ControllableAdapter();
    const feed = new LiveFeed(adapter, { now: () => BASE + 3 * MIN });
    const bars: Bar[] = [];
    const stop = feed.start(sym, tf, (b) => bars.push(b), () => undefined, { history: [{ ...mkBar(0), time: Number.NaN }] });
    await vi.advanceTimersByTimeAsync(0);
    expect(adapter.fetchCalls).toHaveLength(1);
    expect(bars.map((b) => b.time)).toEqual(adapter.history.map((b) => b.time));
    stop();
  });
});