import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, bool, chooseNativeInterval, field, num, str, toBar, toVenueTrade,
  type HistoryPage, type JsonValue, type NativeInterval, type SubscriptionEvent, type TradePage, type VenueSpec,
} from './support.js';

const REST = 'https://data-api.binance.vision';
const WS = 'wss://data-stream.binance.vision';

const NATIVES: readonly { readonly code: string; readonly timeframe: Timeframe }[] = [
  { code: '1s', timeframe: parseTimeframe('1s') },
  { code: '1m', timeframe: parseTimeframe('1m') },
  { code: '3m', timeframe: parseTimeframe('3m') },
  { code: '5m', timeframe: parseTimeframe('5m') },
  { code: '15m', timeframe: parseTimeframe('15m') },
  { code: '30m', timeframe: parseTimeframe('30m') },
  { code: '1h', timeframe: parseTimeframe('1h') },
  { code: '2h', timeframe: parseTimeframe('2h') },
  { code: '4h', timeframe: parseTimeframe('4h') },
  { code: '1d', timeframe: parseTimeframe('1D') },
  { code: '3d', timeframe: parseTimeframe('3D') },
  { code: '1w', timeframe: parseTimeframe('1W') },
  { code: '1M', timeframe: parseTimeframe('1M') },
];

function binanceNative(code: string): NativeInterval {
  const entry = NATIVES.find((item) => item.code === code);
  if (entry === undefined) throw new Error(`Missing Binance native interval ${code}`);
  return entry;
}

export const BINANCE_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'BTCUSDT', description: 'BTC / USDT Spot', venue: 'binance', market: 'spot' },
  { symbol: 'ETHUSDT', description: 'ETH / USDT Spot', venue: 'binance', market: 'spot' },
  { symbol: 'SOLUSDT', description: 'SOL / USDT Spot', venue: 'binance', market: 'spot' },
];

/** Parses Binance `/api/v3/klines` positional rows. */
export function parseKlines(json: JsonValue): readonly Bar[] {
  const rows = asArray(json);
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const cells = asArray(row);
    if (cells === null || cells.length < 6) continue;
    const time = num(cells[0]);
    const open = num(cells[1]);
    const high = num(cells[2]);
    const low = num(cells[3]);
    const close = num(cells[4]);
    const volume = num(cells[5]);
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(time, open, high, low, close, volume));
  }
  return bars;
}

/** Parses Binance `/api/v3/aggTrades` rows. */
export function parseAggTrades(json: JsonValue): readonly Trade[] {
  const rows = asArray(json);
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 'T'));
    const price = num(field(obj, 'p'));
    const size = num(field(obj, 'q'));
    if (time === null || price === null || size === null) continue;
    const idNum = num(field(obj, 'a'));
    const id = idNum === null ? str(field(obj, 'a')) : String(idNum);
    trades.push(toVenueTrade(time, price, size, id));
  }
  return trades;
}

/** Parses Binance `/api/v3/exchangeInfo` symbol list. */
export function parseExchangeInfo(json: JsonValue): readonly SymbolInfo[] {
  const root = asObject(json);
  const rows = asArray(field(root ?? {}, 'symbols'));
  if (rows === null) return [];
  const out: SymbolInfo[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null || str(field(obj, 'status')) !== 'TRADING') continue;
    const symbol = str(field(obj, 'symbol'));
    const base = str(field(obj, 'baseAsset'));
    const quote = str(field(obj, 'quoteAsset'));
    if (symbol === null || base === null || quote === null) continue;
    out.push({ symbol, description: `${base} / ${quote} Spot`, venue: 'binance', market: 'spot' });
  }
  return out;
}

/** Parses Binance `@kline_<interval>` WebSocket events. */
export function parseKlineEvent(json: JsonValue): readonly Bar[] {
  const obj = asObject(json);
  const k = asObject(field(obj ?? {}, 'k'));
  if (k === null) return [];
  const time = num(field(k, 't'));
  const open = num(field(k, 'o'));
  const high = num(field(k, 'h'));
  const low = num(field(k, 'l'));
  const close = num(field(k, 'c'));
  const volume = num(field(k, 'v'));
  const closed = bool(field(k, 'x'));
  if (time === null || open === null || high === null || low === null || close === null || volume === null) return [];
  return [toBar(time, open, high, low, close, volume, closed !== true)];
}

/** Parses Binance `@trade` and `@aggTrade` WebSocket events. */
export function parseTradeEvent(json: JsonValue): readonly Trade[] {
  const obj = asObject(json);
  if (obj === null) return [];
  const time = num(field(obj, 'T'));
  const price = num(field(obj, 'p'));
  const size = num(field(obj, 'q'));
  const idNum = num(field(obj, 'a')) ?? num(field(obj, 't'));
  if (time === null || price === null || size === null) return [];
  return [toVenueTrade(time, price, size, idNum === null ? null : String(idNum))];
}

/** Detects Binance market-data WS server shutdown / error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  if (str(field(obj, 'e')) === 'serverShutdown') {
    return { kind: 'error', detail: 'Binance serverShutdown' };
  }
  const error = asObject(field(obj, 'error'));
  if (error !== null) {
    const code = num(field(error, 'code'));
    const msg = str(field(error, 'msg')) ?? 'Binance subscription error';
    return { kind: 'error', detail: code === null ? msg : `Binance error ${code}: ${msg}` };
  }
  return null;
}

export function binanceNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'ticks') return null;
  // Binance has native monthly candles (1M); multi-month targets aggregate from daily bars.
  if (timeframe.unit === 'months') return timeframe.value === 1 ? binanceNative('1M') : binanceNative('1d');
  if (timeframe.unit === 'days') return binanceNative('1d');
  const ms = timeframeMs(timeframe);
  return ms === null ? null : chooseNativeInterval(NATIVES, ms);
}

export const binanceSpec: VenueSpec = {
  id: 'binance',
  name: 'Binance',
  restBase: REST,
  wsBase: WS,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 1000 },
  nativeInterval: binanceNativeInterval,
  historyPageLimit: 1000,
  historyRequest: (symbol, native, request: HistoryRequest, page?: HistoryPage) => {
    const limit = Math.min(page?.limit ?? request.limit, 1000);
    const query = new URLSearchParams({ symbol, interval: native.code, limit: String(limit) });
    const endTime = page?.endTime ?? request.endTime;
    if (endTime !== undefined) query.set('endTime', String(endTime));
    return { url: `${REST}/api/v3/klines?${query.toString()}` };
  },
  tradesPageLimit: 1000,
  tradesRequest: (symbol, limit, page?: TradePage) => {
    const query = new URLSearchParams({ symbol, limit: String(Math.min(limit, 1000)) });
    // aggTrades endTime is inclusive; step 1 ms back so the next page never repeats the boundary trade.
    if (page?.beforeTime !== undefined) query.set('endTime', String(page.beforeTime - 1));
    return { url: `${REST}/api/v3/aggTrades?${query.toString()}` };
  },
  symbolsRequest: () => ({ url: `${REST}/api/v3/exchangeInfo` }),
  socketUrl: (symbol, channel, native) => {
    const stream = channel === 'bars' && native !== null
      ? `@kline_${native.code}`
      : '@aggTrade';
    return `${WS}/ws/${symbol.toLowerCase()}${stream}`;
  },
  subscription: () => ({ channel: 'trades', messages: [] }),
  parsers: {
    history: parseKlines,
    trades: parseAggTrades,
    symbols: parseExchangeInfo,
    candleMessage: parseKlineEvent,
    tradeMessage: parseTradeEvent,
  },
  // Binance market-data streams use RFC 6455 ping control frames answered by the WebSocket stack.
  subscriptionEvent: parseSubscriptionEvent,
  defaultSymbols: BINANCE_DEFAULTS,
};