import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, bool, chooseNativeInterval, field, normalizeBars, num, str, toBar, toVenueTrade,
  type HistoryPage, type JsonValue, type NativeInterval, type SubscriptionEvent, type VenueSpec,
} from './support.js';

const REST = 'https://api.bybit.com';
const WS = 'wss://stream.bybit.com';

const NATIVES: readonly { readonly code: string; readonly timeframe: Timeframe }[] = [
  { code: '1', timeframe: parseTimeframe('1m') },
  { code: '3', timeframe: parseTimeframe('3m') },
  { code: '5', timeframe: parseTimeframe('5m') },
  { code: '15', timeframe: parseTimeframe('15m') },
  { code: '30', timeframe: parseTimeframe('30m') },
  { code: '60', timeframe: parseTimeframe('1h') },
  { code: '120', timeframe: parseTimeframe('2h') },
  { code: '240', timeframe: parseTimeframe('4h') },
  { code: 'D', timeframe: parseTimeframe('1D') },
  { code: 'W', timeframe: parseTimeframe('1W') },
  { code: 'M', timeframe: parseTimeframe('1M') },
];

function bybitNative(code: string): NativeInterval {
  const entry = NATIVES.find((item) => item.code === code);
  if (entry === undefined) throw new Error(`Missing Bybit native interval ${code}`);
  return entry;
}

export const BYBIT_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'BTCUSDT', description: 'BTC / USDT Spot', venue: 'bybit', market: 'spot' },
  { symbol: 'ETHUSDT', description: 'ETH / USDT Spot', venue: 'bybit', market: 'spot' },
  { symbol: 'SOLUSDT', description: 'SOL / USDT Spot', venue: 'bybit', market: 'spot' },
];

function success(json: JsonValue): boolean {
  const code = field(asObject(json) ?? {}, 'retCode');
  return num(code) === 0 || str(code) === '0';
}

/** Parses Bybit `/v5/market/kline` (newest-first positional rows). */
export function parseKlineResponse(json: JsonValue): readonly Bar[] {
  if (!success(json)) return [];
  const rows = asArray(field(asObject(field(asObject(json) ?? {}, 'result') ?? {}) ?? {}, 'list'));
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

/**
 * Parses Bybit `/v5/market/recent-trade` rows. The REST endpoint returns
 * `time`/`price`/`size`/`execId`; older fixtures and WS-shaped rows use
 * `T`/`p`/`v`/`i`, so both forms are accepted.
 */
export function parseRecentTrades(json: JsonValue): readonly Trade[] {
  if (!success(json)) return [];
  const rows = asArray(field(asObject(field(asObject(json) ?? {}, 'result') ?? {}) ?? {}, 'list'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 'time')) ?? num(field(obj, 'T'));
    const price = num(field(obj, 'price')) ?? num(field(obj, 'p'));
    const size = num(field(obj, 'size')) ?? num(field(obj, 'v'));
    if (time === null || price === null || size === null) continue;
    const execId = str(field(obj, 'execId')) ?? str(field(obj, 'i'));
    trades.push(toVenueTrade(time, price, size, execId));
  }
  // Stable time sort without dropping distinct trades that share a millisecond.
  return trades.sort((a, b) => a.time - b.time);
}

/** Parses Bybit `/v5/market/instruments-info`. */
export function parseInstruments(json: JsonValue): readonly SymbolInfo[] {
  if (!success(json)) return [];
  const rows = asArray(field(asObject(field(asObject(json) ?? {}, 'result') ?? {}) ?? {}, 'list'));
  if (rows === null) return [];
  const out: SymbolInfo[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null || str(field(obj, 'status')) !== 'Trading') continue;
    const symbol = str(field(obj, 'symbol'));
    const base = str(field(obj, 'baseCoin'));
    const quote = str(field(obj, 'quoteCoin'));
    if (symbol === null || base === null || quote === null) continue;
    out.push({ symbol, description: `${base} / ${quote} Spot`, venue: 'bybit', market: 'spot' });
  }
  return out;
}

function parseKlineRow(row: JsonValue): Bar | null {
  const cells = asArray(row);
  if (cells !== null && cells.length >= 8) {
    const time = num(cells[0]);
    const open = num(cells[1]);
    const high = num(cells[2]);
    const low = num(cells[3]);
    const close = num(cells[4]);
    const volume = num(cells[5]);
    const confirm = bool(cells[7]);
    if (time === null || open === null || high === null || low === null || close === null || volume === null) return null;
    return toBar(time, open, high, low, close, volume, confirm !== true);
  }
  const obj = asObject(row);
  if (obj === null) return null;
  const time = num(field(obj, 'start'));
  const open = num(field(obj, 'open'));
  const high = num(field(obj, 'high'));
  const low = num(field(obj, 'low'));
  const close = num(field(obj, 'close'));
  const volume = num(field(obj, 'volume'));
  const confirm = bool(field(obj, 'confirm'));
  if (time === null || open === null || high === null || low === null || close === null || volume === null) return null;
  return toBar(time, open, high, low, close, volume, confirm !== true);
}

/** Parses Bybit WS `kline.<interval>.<symbol>` delta/snapshot messages. */
export function parseKlineTopic(json: JsonValue): readonly Bar[] {
  const obj = asObject(json);
  if (obj === null || !str(field(obj, 'topic'))?.startsWith('kline.')) return [];
  const rows = asArray(field(obj, 'data'));
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const bar = parseKlineRow(row);
    if (bar !== null) bars.push(bar);
  }
  return bars;
}

/** Parses Bybit WS `publicTrade.<symbol>` messages. */
export function parseTradeTopic(json: JsonValue): readonly Trade[] {
  const obj = asObject(json);
  if (obj === null || !str(field(obj, 'topic'))?.startsWith('publicTrade.')) return [];
  const rows = asArray(field(obj, 'data'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const item = asObject(row);
    if (item === null) continue;
    const time = num(field(item, 'T'));
    const price = num(field(item, 'p'));
    const size = num(field(item, 'v'));
    if (time === null || price === null || size === null) continue;
    trades.push(toVenueTrade(time, price, size, str(field(item, 'i'))));
  }
  return trades;
}

/** Detects Bybit WS subscription ACK and error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  const ok = bool(field(obj, 'success'));
  if (ok === false || str(field(obj, 'op')) === 'error') {
    const message = str(field(obj, 'ret_msg')) ?? str(field(obj, 'msg')) ?? 'Bybit subscription error';
    return { kind: 'error', detail: `Bybit: ${message}` };
  }
  if (ok === true && (str(field(obj, 'op')) === 'subscribe' || str(field(obj, 'op')) === 'pong')) {
    return { kind: 'ack' };
  }
  return null;
}

export function bybitNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'seconds' || timeframe.unit === 'ticks') return null;
  // Bybit spot klines support native weekly (W) and monthly (M) intervals.
  if (timeframe.unit === 'months') return timeframe.value === 1 ? bybitNative('M') : bybitNative('D');
  if (timeframe.unit === 'days') return bybitNative('D');
  const ms = timeframeMs(timeframe);
  return ms === null ? null : chooseNativeInterval(NATIVES, ms);
}

export const bybitSpec: VenueSpec = {
  id: 'bybit',
  name: 'Bybit',
  restBase: REST,
  wsBase: WS,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 1000 },
  nativeInterval: bybitNativeInterval,
  historyPageLimit: 1000,
  historyRequest: (symbol, native, request: HistoryRequest, page?: HistoryPage) => {
    const limit = Math.min(page?.limit ?? request.limit, 1000);
    const query = new URLSearchParams({ category: 'spot', symbol, interval: native.code, limit: String(limit) });
    const endTime = page?.endTime ?? request.endTime;
    if (endTime !== undefined) query.set('end', String(endTime));
    return { url: `${REST}/v5/market/kline?${query.toString()}` };
  },
  tradesPageLimit: 1000,
  tradesPaginated: false,
  tradesRequest: (symbol, limit) => ({
    url: `${REST}/v5/market/recent-trade?category=spot&symbol=${encodeURIComponent(symbol)}&limit=${Math.min(limit, 1000)}`,
  }),
  symbolsRequest: () => ({ url: `${REST}/v5/market/instruments-info?category=spot&limit=1000` }),
  socketUrl: () => `${WS}/v5/public/spot`,
  subscription: (symbol, channel, native) => ({
    channel,
    messages: [JSON.stringify({
      op: 'subscribe',
      args: [channel === 'bars' && native !== null ? `kline.${native.code}.${symbol}` : `publicTrade.${symbol}`],
    })],
  }),
  parsers: {
    history: parseKlineResponse,
    trades: parseRecentTrades,
    symbols: parseInstruments,
    candleMessage: parseKlineTopic,
    tradeMessage: parseTradeTopic,
  },
  subscriptionEvent: parseSubscriptionEvent,
  keepaliveMs: 20_000,
  keepalive: () => JSON.stringify({ op: 'ping' }),
  defaultSymbols: BYBIT_DEFAULTS,
};