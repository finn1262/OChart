import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Bar, SymbolInfo, Timeframe } from '../../src/shared/types.js';
import type { AdapterCapabilities, DataAdapter, FeedStatusListener, HistoryRequest, Unsubscribe } from '../../src/shared/contracts.js';
import { LiveFeed } from '../../src/data/LiveFeed.js';
import { parseTimeframe } from '../../src/data/timeframes.js';

const MIN = 60_000;
const BASE = Date.UTC(2023, 0, 1);
const sym: SymbolInfo = { symbol: 'SIMBTC', description: 'Synthetic', venue: 'binance', market: 'spot' };
const tf: Timeframe = parseTimeframe('1m');
const mkBar = (index: number, close = 100 + index, forming = false): Bar => ({
  time: BASE + index * MIN, open: close, high: close + 1, low: close - 1, close, volume: 2,
  ...(forming ? { forming: true } : {}),
});

class GapJumpAdapter implements DataAdapter {
  readonly id = 'gap-test';
  readonly name = 'Gap Test';
  readonly capabilities: AdapterCapabilities = { history: true, trades: false, bars: true, symbolDiscovery: false, maxHistoryBars: 100 };
  private barHandler: ((bar: Bar) => void) | null = null;
  private statusHandler: FeedStatusListener | null = null;
  subscribeCount = 0;
  async fetchHistory(_request: HistoryRequest): Promise<Bar[]> { return []; }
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
  emitStatus(status: 'LIVE' | 'RECONNECTING' | 'STALE' | 'ERROR'): void { this.statusHandler?.(status); }
}

afterEach(() => { vi.useRealTimers(); });

describe('review regressions: LiveFeed gap jump preserves forming bar', () => {
  it('finalizes and retains the active forming bar when a later closed bar arrives', async () => {
    vi.useFakeTimers();
    const adapter = new GapJumpAdapter();
    const feed = new LiveFeed(adapter, { now: () => BASE + 4 * MIN, coalesceMs: 16, staleMs: 60_000 });
    const emitted: Bar[] = [];
    const stop = feed.start(sym, tf, (b) => emitted.push(b), () => undefined);
    await vi.advanceTimersByTimeAsync(0);
    adapter.emitStatus('LIVE');

    adapter.emitBar(mkBar(1, 101, true));
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.bars).toHaveLength(1);
    expect(feed.bars[0]?.forming).toBe(true);

    adapter.emitBar(mkBar(3, 103, false));
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.bars.map((b) => b.time)).toEqual([BASE + MIN, BASE + 3 * MIN]);
    expect(feed.bars.every((b) => !b.forming)).toBe(true);
    expect(emitted.at(-2)).toMatchObject({ time: BASE + MIN, forming: false });
    expect(emitted.at(-1)).toMatchObject({ time: BASE + 3 * MIN });
    expect(emitted.at(-1)?.forming).toBeUndefined();
    stop();
  });

  it('keeps a forming bar when preloaded cached history is backfilled in parallel', async () => {
    vi.useFakeTimers();
    const adapter = new GapJumpAdapter();
    const feed = new LiveFeed(adapter, { now: () => BASE + 4 * MIN, coalesceMs: 16, staleMs: 60_000 });
    const emitted: Bar[] = [];
    const stop = feed.start(sym, tf, (b) => emitted.push(b), () => undefined, { history: [mkBar(0), mkBar(1)] });
    expect(adapter.subscribeCount).toBe(1);

    adapter.emitStatus('LIVE');
    adapter.emitBar(mkBar(3, 103, false));
    await vi.advanceTimersByTimeAsync(16);
    expect(feed.bars.map((b) => b.time)).toEqual([BASE, BASE + MIN, BASE + 3 * MIN]);
    expect(feed.bars.every((b) => !b.forming)).toBe(true);
    stop();
  });
});