import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, chooseNativeInterval, field, num, str, toBar, toTrade, toVenueTrade, unmarkedBar,
  type HistoryPage, type JsonValue, type NativeInterval, type SubscriptionEvent, type VenueSpec,
} from './support.js';

const REST = 'https://api.coinbase.com';
const WS = 'wss://advanced-trade-ws.coinbase.com';

const NATIVES: readonly { readonly code: string; readonly timeframe: Timeframe }[] = [
  { code: 'ONE_MINUTE', timeframe: parseTimeframe('1m') },
  { code: 'FIVE_MINUTE', timeframe: parseTimeframe('5m') },
  { code: 'FIFTEEN_MINUTE', timeframe: parseTimeframe('15m') },
  { code: 'THIRTY_MINUTE', timeframe: parseTimeframe('30m') },
  { code: 'ONE_HOUR', timeframe: parseTimeframe('1h') },
  { code: 'TWO_HOUR', timeframe: parseTimeframe('2h') },
  { code: 'FOUR_HOUR', timeframe: parseTimeframe('4h') },
  { code: 'ONE_DAY', timeframe: parseTimeframe('1D') },
];

export const COINBASE_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'BTC-USD', description: 'BTC / USD Spot', venue: 'coinbase', market: 'spot' },
  { symbol: 'ETH-USD', description: 'ETH / USD Spot', venue: 'coinbase', market: 'spot' },
  { symbol: 'SOL-USD', description: 'SOL / USD Spot', venue: 'coinbase', market: 'spot' },
];

/** Accepts ISO-8601 timestamps, epoch seconds and epoch milliseconds. */
export function parseTimestamp(value: JsonValue | undefined): number | null {
  const text = str(value);
  if (text === null) return num(value);
  if (/^\d+(\.\d+)?$/.test(text)) {
    const numeric = Number(text);
    return Number.isFinite(numeric) ? (numeric < 1e12 ? Math.round(numeric * 1000) : Math.round(numeric)) : null;
  }
  const parsed = Date.parse(text);
  return Number.isNaN(parsed) ? null : parsed;
}

function parseCandleObject(obj: Record<string, JsonValue>): Bar | null {
  const time = parseTimestamp(field(obj, 'start'));
  const open = num(field(obj, 'open'));
  const high = num(field(obj, 'high'));
  const low = num(field(obj, 'low'));
  const close = num(field(obj, 'close'));
  const volume = num(field(obj, 'volume'));
  if (time === null || open === null || high === null || low === null || close === null || volume === null) return null;
  return toBar(time, open, high, low, close, volume);
}

/** Parses Coinbase Advanced Trade `/candles` responses. */
export function parseCandles(json: JsonValue): readonly Bar[] {
  const rows = asArray(field(asObject(json) ?? {}, 'candles'));
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj !== null) {
      const bar = parseCandleObject(obj);
      if (bar !== null) bars.push(bar);
    }
  }
  return bars;
}

/** Parses Coinbase Advanced Trade `/trades` responses and WS `market_trades` events. */
export function parseMarketTrades(json: JsonValue): readonly Trade[] {
  const root = asObject(json) ?? {};
  let rows = asArray(field(root, 'trades'));
  if (rows === null) {
    const events = asArray(field(root, 'events'));
    rows = [];
    for (const event of events ?? []) {
      const nested = asArray(field(asObject(event) ?? {}, 'trades'));
      if (nested !== null) rows.push(...nested);
    }
  }
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = parseTimestamp(field(obj, 'time'));
    const price = num(field(obj, 'price'));
    const size = num(field(obj, 'size'));
    if (time === null || price === null || size === null) continue;
    trades.push(toVenueTrade(time, price, size, str(field(obj, 'trade_id'))));
  }
  return trades;
}

/** Detects Coinbase WS subscription ACK and error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  const channel = str(field(obj, 'channel'));
  if (channel === 'subscriptions') return { kind: 'ack' };
  if (channel === 'error') {
    const events = asArray(field(obj, 'events')) ?? [];
    let message = 'Coinbase subscription error';
    for (const event of events) {
      const detail = str(field(asObject(event) ?? {}, 'error_message'));
      if (detail !== null) { message = detail; break; }
    }
    return { kind: 'error', detail: `Coinbase: ${message}` };
  }
  return null;
}

/** Parses Coinbase Advanced Trade `/products` discovery. */
export function parseProducts(json: JsonValue): readonly SymbolInfo[] {
  const rows = asArray(field(asObject(json) ?? {}, 'products'));
  if (rows === null) return [];
  const out: SymbolInfo[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const productId = str(field(obj, 'product_id'));
    if (productId === null || str(field(obj, 'status')) === 'delisted') continue;
    const [base, quote] = productId.split('-');
    out.push({
      symbol: productId,
      description: str(field(obj, 'display_name')) ?? `${base ?? productId} / ${quote ?? 'USD'} Spot`,
      venue: 'coinbase',
      market: 'spot',
    });
  }
  return out;
}

/** Parses Coinbase WS `candles` channel events (provisional buckets). */
export function parseCandlesChannel(json: JsonValue): readonly Bar[] {
  if (str(field(asObject(json) ?? {}, 'channel')) !== 'candles') return [];
  const events = asArray(field(asObject(json) ?? {}, 'events')) ?? [];
  const bars: Bar[] = [];
  for (const event of events) {
    const nested = asArray(field(asObject(event) ?? {}, 'candles')) ?? [];
    for (const row of nested) {
      const obj = asObject(row);
      if (obj === null) continue;
      const bar = parseCandleObject(obj);
      if (bar !== null) bars.push({ ...bar, forming: true });
    }
  }
  return bars;
}

/** Parses Coinbase WS `ticker` events into single trades when `last_size` is present. */
export function parseTickerChannel(json: JsonValue): readonly Trade[] {
  if (str(field(asObject(json) ?? {}, 'channel')) !== 'ticker') return [];
  const events = asArray(field(asObject(json) ?? {}, 'events')) ?? [];
  const trades: Trade[] = [];
  for (const event of events) {
    const tickers = asArray(field(asObject(event) ?? {}, 'tickers')) ?? [];
    for (const row of tickers) {
      const obj = asObject(row);
      if (obj === null) continue;
      const time = parseTimestamp(field(obj, 'time'));
      const price = num(field(obj, 'price'));
      const size = num(field(obj, 'last_size')) ?? 0;
      if (time === null || price === null) continue;
      trades.push(toTrade(time, price, size));
    }
  }
  return trades;
}

export function coinbaseNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'seconds' || timeframe.unit === 'ticks') return null;
  // Coinbase has no native weekly/monthly candles; aggregate from UTC-aligned daily candles.
  if (timeframe.unit === 'weeks' || timeframe.unit === 'months' || timeframe.unit === 'days') return NATIVES[7] ?? null;
  const ms = timeframeMs(timeframe);
  return ms === null ? null : chooseNativeInterval(NATIVES, ms);
}

export const coinbaseSpec: VenueSpec = {
  id: 'coinbase',
  name: 'Coinbase',
  restBase: REST,
  wsBase: WS,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 350 },
  nativeInterval: coinbaseNativeInterval,
  historyPageLimit: 350,
  historyRequest: (symbol, native, request: HistoryRequest, page?: HistoryPage) => {
    const limit = Math.min(page?.limit ?? request.limit, 350);
    const query = new URLSearchParams({ granularity: native.code, limit: String(limit) });
    const endTime = page !== undefined ? page.endTime : request.endTime;
    const nativeMs = timeframeMs(native.timeframe);
    if (endTime !== undefined && nativeMs !== null && nativeMs > 0) {
      // Coinbase Advanced Trade expects Unix seconds and aligns windows to candle boundaries.
      const alignedEnd = Math.floor(endTime / nativeMs) * nativeMs;
      const start = alignedEnd - (limit - 1) * nativeMs;
      query.set('start', String(Math.floor(start / 1000)));
      query.set('end', String(Math.floor(alignedEnd / 1000)));
    }
    return { url: `${REST}/api/v3/brokerage/market/products/${encodeURIComponent(symbol)}/candles?${query.toString()}` };
  },
  tradesPageLimit: 100,
  tradesPaginated: false,
  tradesRequest: (symbol, limit) => ({
    url: `${REST}/api/v3/brokerage/market/products/${encodeURIComponent(symbol)}/trades?limit=${Math.min(limit, 100)}`,
  }),
  symbolsRequest: () => ({ url: `${REST}/api/v3/brokerage/market/products?limit=100` }),
  socketUrl: () => WS,
  subscription: (symbol, channel, native) => ({
    channel,
    messages: [JSON.stringify({
      type: 'subscribe',
      product_ids: [symbol],
      channel: channel === 'bars' && native !== null ? 'candles' : 'market_trades',
    })],
  }),
  parsers: {
    history: parseCandles,
    trades: parseMarketTrades,
    symbols: parseProducts,
    candleMessage: (json) => parseCandlesChannel(json).map(unmarkedBar),
    tradeMessage: (json) => {
      const trades = parseMarketTrades(json);
      return trades.length > 0 ? trades : parseTickerChannel(json);
    },
  },
  subscriptionEvent: parseSubscriptionEvent,
  // Coinbase sends server-side `heartbeats` frames; freshness is tracked from message arrival.
  freshnessMs: 60_000,
  defaultSymbols: COINBASE_DEFAULTS,
};