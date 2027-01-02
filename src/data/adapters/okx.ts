import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, chooseNativeInterval, field, normalizeBars, num, str, toBar, toVenueTrade,
  type HistoryPage, type JsonValue, type NativeInterval, type SubscriptionEvent, type TradePage, type VenueSpec,
} from './support.js';

const REST = 'https://www.okx.com';
const WS_PUBLIC = 'wss://ws.okx.com/ws/v5/public';
const WS_BUSINESS = 'wss://ws.okx.com/ws/v5/business';

const NATIVES: readonly { readonly code: string; readonly timeframe: Timeframe }[] = [
  { code: '1s', timeframe: parseTimeframe('1s') },
  { code: '1m', timeframe: parseTimeframe('1m') },
  { code: '3m', timeframe: parseTimeframe('3m') },
  { code: '5m', timeframe: parseTimeframe('5m') },
  { code: '15m', timeframe: parseTimeframe('15m') },
  { code: '30m', timeframe: parseTimeframe('30m') },
  { code: '1H', timeframe: parseTimeframe('1h') },
  { code: '2H', timeframe: parseTimeframe('2h') },
  { code: '4H', timeframe: parseTimeframe('4h') },
  { code: '1D', timeframe: parseTimeframe('1D') },
  { code: '1W', timeframe: parseTimeframe('1W') },
  { code: '1M', timeframe: parseTimeframe('1M') },
];

function okxNative(code: string): NativeInterval {
  const entry = NATIVES.find((item) => item.code === code);
  if (entry === undefined) throw new Error(`Missing OKX native interval ${code}`);
  return entry;
}

export const OKX_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'BTC-USDT', description: 'BTC / USDT Spot', venue: 'okx', market: 'spot' },
  { symbol: 'ETH-USDT', description: 'ETH / USDT Spot', venue: 'okx', market: 'spot' },
  { symbol: 'SOL-USDT', description: 'SOL / USDT Spot', venue: 'okx', market: 'spot' },
];

function okxCode(json: JsonValue): string | null {
  return str(field(asObject(json) ?? {}, 'code'));
}

/** Parses OKX candles and history-candles positional rows (newest first). */
export function parseCandles(json: JsonValue): readonly Bar[] {
  if (okxCode(json) !== '0') return [];
  const rows = asArray(field(asObject(json) ?? {}, 'data'));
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
  return normalizeBars(bars);
}

/** Parses OKX `/api/v5/market/trades`. */
export function parseTrades(json: JsonValue): readonly Trade[] {
  if (okxCode(json) !== '0') return [];
  const rows = asArray(field(asObject(json) ?? {}, 'data'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 'ts'));
    const price = num(field(obj, 'px'));
    const size = num(field(obj, 'sz'));
    if (time === null || price === null || size === null) continue;
    trades.push(toVenueTrade(time, price, size, str(field(obj, 'tradeId'))));
  }
  // Stable time sort without dropping distinct trades that share a millisecond.
  return trades.sort((a, b) => a.time - b.time);
}

/** Parses OKX `/api/v5/public/instruments`. */
export function parseInstruments(json: JsonValue): readonly SymbolInfo[] {
  if (okxCode(json) !== '0') return [];
  const rows = asArray(field(asObject(json) ?? {}, 'data'));
  if (rows === null) return [];
  const out: SymbolInfo[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null || str(field(obj, 'state')) !== 'live') continue;
    const symbol = str(field(obj, 'instId'));
    const instType = str(field(obj, 'instType'));
    const base = str(field(obj, 'baseCcy'));
    const quote = str(field(obj, 'quoteCcy'));
    if (symbol === null || instType === null || base === null || quote === null) continue;
    const market = instType === 'SPOT' ? 'spot' : instType === 'SWAP' ? 'perp' : 'future';
    out.push({ symbol, description: `${base} / ${quote} ${instType}`, venue: 'okx', market });
  }
  return out;
}

/** Parses OKX WS `candle<interval>` channel data. */
export function parseCandleChannel(json: JsonValue): readonly Bar[] {
  const arg = asObject(field(asObject(json) ?? {}, 'arg'));
  if (arg === null || !str(field(arg, 'channel'))?.startsWith('candle')) return [];
  const rows = asArray(field(asObject(json) ?? {}, 'data'));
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
    const confirm = str(cells[8]);
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(time, open, high, low, close, volume, confirm !== '1'));
  }
  return bars;
}

/** Parses OKX WS `trades` channel data. */
export function parseTradeChannel(json: JsonValue): readonly Trade[] {
  const arg = asObject(field(asObject(json) ?? {}, 'arg'));
  if (arg === null || str(field(arg, 'channel')) !== 'trades') return [];
  const rows = asArray(field(asObject(json) ?? {}, 'data'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 'ts'));
    const price = num(field(obj, 'px'));
    const size = num(field(obj, 'sz'));
    if (time === null || price === null || size === null) continue;
    trades.push(toVenueTrade(time, price, size, str(field(obj, 'tradeId'))));
  }
  return trades;
}

/** Detects OKX WS subscription ACK and error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  const event = str(field(obj, 'event'));
  if (event === 'error') {
    const code = str(field(obj, 'code')) ?? 'unknown';
    const message = str(field(obj, 'msg')) ?? 'OKX subscription error';
    return { kind: 'error', detail: `OKX ${code}: ${message}` };
  }
  if (event === 'subscribe' || event === 'unsubscribe') return { kind: 'ack' };
  return null;
}

export function okxNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'ticks') return null;
  // OKX daily/weekly/monthly candles open at 00:00 UTC+8 (16:00 UTC the previous day).
  // Native 1W/1M match the exchange API; multi-month and multi-day targets aggregate from 1D.
  if (timeframe.unit === 'months') return timeframe.value === 1 ? okxNative('1M') : okxNative('1D');
  if (timeframe.unit === 'days') return okxNative('1D');
  const ms = timeframeMs(timeframe);
  return ms === null ? null : chooseNativeInterval(NATIVES, ms);
}

export const okxSpec: VenueSpec = {
  id: 'okx',
  name: 'OKX',
  restBase: REST,
  wsBase: WS_PUBLIC,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 300 },
  nativeInterval: okxNativeInterval,
  historyPageLimit: 300,
  historyRequest: (symbol, native, request: HistoryRequest, page?: HistoryPage) => {
    const limit = Math.min(page?.limit ?? request.limit, 300);
    let path: 'candles' | 'history-candles';
    let after: number | undefined;
    if (page !== undefined) {
      if (page.beforeMs !== undefined) {
        path = 'history-candles';
        after = page.beforeMs;
      } else if (page.endTime !== undefined) {
        path = 'history-candles';
        after = page.endTime + 1;
      } else {
        path = 'candles';
      }
    } else if (request.endTime !== undefined) {
      path = 'history-candles';
      after = request.endTime + 1;
    } else {
      path = 'candles';
    }
    const query = new URLSearchParams({ instId: symbol, bar: native.code, limit: String(limit) });
    if (after !== undefined) query.set('after', String(after));
    return { url: `${REST}/api/v5/market/${path}?${query.toString()}` };
  },
  tradesPageLimit: 500,
  tradesRequest: (symbol, limit, page?: TradePage) => {
    if (page?.beforeId !== undefined) {
      return {
        url: `${REST}/api/v5/market/history-trades?instId=${encodeURIComponent(symbol)}&limit=${Math.min(limit, 100)}&after=${encodeURIComponent(page.beforeId)}`,
      };
    }
    return {
      url: `${REST}/api/v5/market/trades?instId=${encodeURIComponent(symbol)}&limit=${Math.min(limit, 500)}`,
    };
  },
  symbolsRequest: () => ({ url: `${REST}/api/v5/public/instruments?instType=SPOT` }),
  socketUrl: (_symbol, channel) => channel === 'bars' ? WS_BUSINESS : WS_PUBLIC,
  subscription: (symbol, channel, native) => {
    const entry = channel === 'bars' && native !== null
      ? { channel: `candle${native.code}`, instId: symbol }
      : { channel: 'trades', instId: symbol };
    return { channel, messages: [JSON.stringify({ op: 'subscribe', args: [entry] })] };
  },
  parsers: {
    history: parseCandles,
    trades: parseTrades,
    symbols: parseInstruments,
    candleMessage: parseCandleChannel,
    tradeMessage: parseTradeChannel,
  },
  subscriptionEvent: parseSubscriptionEvent,
  keepaliveMs: 25_000,
  keepalive: () => 'ping',
  defaultSymbols: OKX_DEFAULTS,
};