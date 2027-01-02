import type { AnyTimeframe, Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type {
  AdapterCapabilities, DataAdapter, FeedStatusListener, HistoryRequest, Unsubscribe,
} from '../../shared/contracts.js';
import { aggregateTrades, validateBar } from '../aggregation.js';
import { loadRangeHistory } from '../LiveFeed.js';
import { bucketEndMs, bucketOpenMs, formatTimeframe, isRangeTimeframe, timeframeMs } from '../timeframes.js';

/** Fixed UTC anchor for deterministic synthetic DEMO history. */
export const DEMO_ANCHOR_MS = Date.UTC(2027, 0, 1, 0, 0, 0);

export const DEMO_SYMBOLS: readonly SymbolInfo[] = [
  { symbol: 'DEMO-BTC', description: 'Synthetic BTC / USD (DEMO)', venue: 'demo', market: 'spot', tickSize: 0.01 },
  { symbol: 'DEMO-ETH', description: 'Synthetic ETH / USD (DEMO)', venue: 'demo', market: 'spot', tickSize: 0.01 },
  { symbol: 'DEMO-SOL', description: 'Synthetic SOL / USD (DEMO)', venue: 'demo', market: 'spot', tickSize: 0.001 },
];

/** Deterministic 32-bit PRNG; never uses Math.random or real market data. */
function seedFor(text: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

function nextRandom(state: { value: number }): number {
  state.value = (state.value + 0x6d2b79f5) >>> 0;
  let t = state.value;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}

/** Generates deterministic synthetic trades with strictly ascending unique timestamps. */
export function generateDemoTrades(symbol: string, count: number, startMs = DEMO_ANCHOR_MS): Trade[] {
  if (!Number.isSafeInteger(count) || count < 0) throw new Error('count must be non-negative');
  const rand = { value: seedFor(`demo-trades:${symbol}`) };
  let price = 100 + (seedFor(symbol) % 50);
  const trades: Trade[] = [];
  for (let i = 0; i < count; i++) {
    const delta = (nextRandom(rand) - 0.495) * 0.4;
    price = Math.max(1, Math.round((price + delta) * 100) / 100);
    const size = Math.round((0.1 + nextRandom(rand) * 1.9) * 1000) / 1000;
    trades.push(Object.freeze({ time: startMs + i * 1000, price, size }));
  }
  return trades;
}

/** Generates deterministic synthetic UTC-aligned bars ending at `endTime`. */
export function generateDemoBars(
  symbol: string,
  timeframe: Timeframe,
  count: number,
  endTime = DEMO_ANCHOR_MS,
): Bar[] {
  if (!Number.isSafeInteger(count) || count < 0) throw new Error('count must be non-negative');
  if (count === 0) return [];
  const rand = { value: seedFor(`demo-bars:${symbol}:${formatTimeframe(timeframe)}`) };
  let price = 100 + (seedFor(symbol) % 50);

  if (timeframe.unit === 'ticks') {
    const trades = generateDemoTrades(symbol, count * timeframe.value + 1, endTime - (count * timeframe.value + 1) * 1000);
    const result = aggregateTrades(trades, timeframe, { now: Number.MAX_SAFE_INTEGER });
    return [...result.closed, ...(result.forming === null ? [] : [result.forming])];
  }

  const ms = timeframeMs(timeframe);
  if (ms === null) throw new Error('Invalid timeframe');
  const lastOpen = bucketOpenMs(endTime - 1, timeframe);
  const bars: Bar[] = [];
  for (let i = count - 1; i >= 0; i--) {
    const time = lastOpen - i * ms;
    const open = price;
    const drift = (nextRandom(rand) - 0.5) * 2;
    const close = Math.max(1, Math.round((open + drift) * 100) / 100);
    const high = Math.max(open, close) + Math.round(nextRandom(rand) * 80) / 100;
    const low = Math.max(1, Math.min(open, close) - Math.round(nextRandom(rand) * 80) / 100);
    const volume = Math.round(nextRandom(rand) * 5000) / 100;
    const bar: Bar = { time, open, high, low, close, volume };
    validateBar(bar, 0);
    bars.push(bar);
    price = close;
  }
  bars[bars.length - 1] = { ...(bars[bars.length - 1] as Bar), forming: true };
  return bars;
}

/** Deterministic synthetic DEMO adapter, usable offline with no venue keys or network. */
export class DemoAdapter implements DataAdapter {
  readonly id = 'demo';
  readonly name = 'DEMO (Synthetic)';
  readonly capabilities: AdapterCapabilities = {
    history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 5000,
  };

  async fetchHistory(request: HistoryRequest): Promise<Bar[]> {
    const limit = Math.min(Math.max(1, request.limit), 5000);
    const endTime = request.endTime ?? Date.now();
    if (isRangeTimeframe(request.timeframe)) {
      return [...(await loadRangeHistory(this, request.symbol, request.timeframe, limit, request.minTick))];
    }
    return generateDemoBars(request.symbol, request.timeframe, limit, endTime);
  }

  async fetchTrades(symbol: string, limit: number): Promise<Trade[]> {
    const count = Math.min(Math.max(0, limit), 5000);
    const start = Date.now() - count * 1000;
    return generateDemoTrades(symbol, count, start);
  }

  subscribeTrades(_symbol: string, onTrade: (trade: Trade) => void, onStatus: FeedStatusListener): Unsubscribe {
    let sequence = 0;
    const start = Date.now();
    onStatus('LIVE');
    const timer = setInterval(() => {
      sequence++;
      const price = 100 + Math.sin(sequence / 17) * 4 + Math.cos(sequence / 31) * 2;
      const size = 0.25 + (sequence % 13) / 10;
      onTrade(Object.freeze({ time: start + sequence * 1000, price: Math.round(price * 100) / 100, size }));
    }, 1000);
    return () => clearInterval(timer);
  }

  subscribeBars(symbol: string, timeframe: AnyTimeframe, onBar: (bar: Bar) => void, onStatus: FeedStatusListener): Unsubscribe {
    if (isRangeTimeframe(timeframe)) return this.subscribeTrades(symbol, () => undefined, onStatus);
    const ms = timeframeMs(timeframe);
    if (ms === null) return this.subscribeTrades(symbol, () => undefined, onStatus);
    let current: Bar | null = null;
    let sequence = 0;
    onStatus('LIVE');
    const timer = setInterval(() => {
      sequence++;
      const time = bucketOpenMs(Date.now(), timeframe);
      const price = 100 + Math.sin(sequence / 17) * 4 + Math.cos(sequence / 31) * 2;
      const rounded = Math.round(price * 100) / 100;
      const size = 0.25 + (sequence % 13) / 10;
      if (current === null || current.time !== time) {
        if (current !== null) onBar({ ...current, forming: false });
        current = { time, open: rounded, high: rounded, low: rounded, close: rounded, volume: size, forming: true };
      } else {
        current = {
          ...current,
          high: Math.max(current.high, rounded),
          low: Math.min(current.low, rounded),
          close: rounded,
          volume: current.volume + size,
          forming: true,
        };
      }
      onBar(current);
      if (bucketEndMs(time, timeframe) <= Date.now()) {
        onBar({ ...current, forming: false });
        current = null;
      }
    }, 250);
    return () => clearInterval(timer);
  }

  async discoverSymbols(): Promise<SymbolInfo[]> {
    return [...DEMO_SYMBOLS];
  }
}