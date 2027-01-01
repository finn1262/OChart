import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, field, num, str, toBar, toTrade, toVenueTrade, unmarkedBar,
  type JsonValue, type NativeInterval, type SubscriptionEvent, type VenueSpec,
} from './support.js';

const REST = 'https://api.kraken.com';
const WS = 'wss://ws.kraken.com/v2';

const NATIVES: readonly { readonly code: string; readonly minutes: number; readonly timeframe: Timeframe }[] = [
  { code: '1', minutes: 1, timeframe: parseTimeframe('1m') },
  { code: '5', minutes: 5, timeframe: parseTimeframe('5m') },
  { code: '15', minutes: 15, timeframe: parseTimeframe('15m') },
  { code: '30', minutes: 30, timeframe: parseTimeframe('30m') },
  { code: '60', minutes: 60, timeframe: parseTimeframe('1h') },
  { code: '240', minutes: 240, timeframe: parseTimeframe('4h') },
  { code: '1440', minutes: 1440, timeframe: parseTimeframe('1D') },
];

export const KRAKEN_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'XBTUSD', description: 'XBT / USD Spot', venue: 'kraken', market: 'spot' },
  { symbol: 'ETHUSD', description: 'ETH / USD Spot', venue: 'kraken', market: 'spot' },
  { symbol: 'SOLUSD', description: 'SOL / USD Spot', venue: 'kraken', market: 'spot' },
];

function krakenError(json: JsonValue): boolean {
  const errors = asArray(field(asObject(json) ?? {}, 'error'));
  return errors !== null && errors.length > 0;
}

function firstResultRows(json: JsonValue): JsonValue[] | null {
  const result = asObject(field(asObject(json) ?? {}, 'result'));
  if (result === null) return null;
  for (const [key, value] of Object.entries(result)) {
    if (key === 'last') continue;
    return asArray(value);
  }
  return null;
}

/** Parses Kraken `/0/public/OHLC` positional rows (seconds). */
export function parseOhlc(json: JsonValue): readonly Bar[] {
  if (krakenError(json)) return [];
  const rows = firstResultRows(json);
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const cells = asArray(row);
    if (cells === null || cells.length < 7) continue;
    const time = num(cells[0]);
    const open = num(cells[1]);
    const high = num(cells[2]);
    const low = num(cells[3]);
    const close = num(cells[4]);
    const volume = num(cells[6]);
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(Math.round(time * 1000), open, high, low, close, volume));
  }
  return bars;
}

/** Parses Kraken `/0/public/Trades` positional rows (price, volume, fractional seconds, side, type). */
export function parseTrades(json: JsonValue): readonly Trade[] {
  if (krakenError(json)) return [];
  const rows = firstResultRows(json);
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const cells = asArray(row);
    if (cells === null || cells.length < 3) continue;
    const price = num(cells[0]);
    const size = num(cells[1]);
    const time = num(cells[2]);
    if (time === null || price === null || size === null) continue;
    trades.push(toTrade(Math.round(time * 1000), price, size));
  }
  return trades;
}

/** Parses Kraken `/0/public/AssetPairs`. */
export function parseAssetPairs(json: JsonValue): readonly SymbolInfo[] {
  if (krakenError(json)) return [];
  const result = asObject(field(asObject(json) ?? {}, 'result'));
  if (result === null) return [];
  const out: SymbolInfo[] = [];
  for (const [key, value] of Object.entries(result)) {
    const obj = asObject(value);
    if (obj === null || str(field(obj, 'status')) === 'delisted') continue;
    const alias = str(field(obj, 'altname')) ?? key;
    const base = str(field(obj, 'base')) ?? alias.slice(0, 3);
    const quote = str(field(obj, 'quote')) ?? alias.slice(3);
    out.push({ symbol: alias, description: `${base} / ${quote} Spot`, venue: 'kraken', market: 'spot' });
  }
  return out;
}

function v2Time(value: JsonValue | undefined): number | null {
  if (typeof value === 'string' && /^\d+(\.\d+)?$/.test(value)) {
    const seconds = Number(value);
    return Number.isFinite(seconds) ? Math.round(seconds * 1000) : null;
  }
  if (typeof value === 'number' && Number.isFinite(value)) {
    return value < 1e12 ? Math.round(value * 1000) : Math.round(value);
  }
  if (typeof value === 'string') {
    const parsed = Date.parse(value);
    return Number.isNaN(parsed) ? null : parsed;
  }
  return null;
}

/** Parses Kraken v2 WS `ohlc` channel messages. */
export function parseV2Ohlc(json: JsonValue): readonly Bar[] {
  const obj = asObject(json);
  if (obj === null || str(field(obj, 'channel')) !== 'ohlc') return [];
  const rows = asArray(field(obj, 'data'));
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const item = asObject(row);
    if (item === null) continue;
    const time = v2Time(field(item, 'open_ts')) ?? v2Time(field(item, 'timestamp'));
    const open = num(field(item, 'open'));
    const high = num(field(item, 'high'));
    const low = num(field(item, 'low'));
    const close = num(field(item, 'close'));
    const volume = num(field(item, 'volume'));
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(time, open, high, low, close, volume));
  }
  return bars;
}

/** Parses Kraken v2 WS `trade` channel messages. */
export function parseV2Trade(json: JsonValue): readonly Trade[] {
  const obj = asObject(json);
  if (obj === null || str(field(obj, 'channel')) !== 'trade') return [];
  const rows = asArray(field(obj, 'data'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const item = asObject(row);
    if (item === null) continue;
    const time = v2Time(field(item, 'timestamp'));
    const price = num(field(item, 'price'));
    const size = num(field(item, 'qty'));
    if (time === null || price === null || size === null) continue;
    const idNum = num(field(item, 'trade_id'));
    trades.push(toVenueTrade(time, price, size, str(field(item, 'trade_id')) ?? (idNum === null ? null : String(idNum))));
  }
  return trades;
}

/** Detects Kraken v2 WS subscription ACK and error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  const errors = asArray(field(obj, 'error'));
  if (errors !== null && errors.length > 0) {
    const first = errors[0];
    return { kind: 'error', detail: `Kraken: ${typeof first === 'string' ? first : 'subscription error'}` };
  }
  const method = str(field(obj, 'method'));
  const status = str(field(obj, 'status'));
  if (method === 'subscribe' || method === 'unsubscribe') {
    if (status === 'error') {
      return { kind: 'error', detail: `Kraken: ${str(field(obj, 'error')) ?? 'subscription error'}` };
    }
    if (status === 'subscribed' || status === 'unsubscribed') return { kind: 'ack' };
  }
  if (method === 'pong') return { kind: 'ack' };
  return null;
}

export function krakenNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'seconds' || timeframe.unit === 'ticks') return null;
  if (timeframe.unit === 'weeks' || timeframe.unit === 'months') return NATIVES[6] ?? null;
  const ms = timeframeMs(timeframe);
  if (ms === null) return null;
  const targetMinutes = ms / 60_000;
  let best: NativeInterval | null = null;
  for (const candidate of NATIVES) {
    if (candidate.minutes <= targetMinutes && targetMinutes % candidate.minutes === 0) {
      if (best === null || candidate.minutes > (timeframeMs(best.timeframe) ?? 0) / 60_000) best = candidate;
    }
  }
  return best;
}

export const krakenSpec: VenueSpec = {
  id: 'kraken',
  name: 'Kraken',
  restBase: REST,
  wsBase: WS,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 720 },
  nativeInterval: krakenNativeInterval,
  historyRequest: (symbol, native, request: HistoryRequest) => {
    const query = new URLSearchParams({ pair: symbol, interval: native.code });
    const nativeMs = timeframeMs(native.timeframe);
    if (request.endTime !== undefined && nativeMs !== null) {
      query.set('since', String(Math.floor((request.endTime - request.limit * nativeMs) / 1000)));
    }
    return { url: `${REST}/0/public/OHLC?${query.toString()}` };
  },
  tradesRequest: (symbol, limit) => ({
    url: `${REST}/0/public/Trades?pair=${encodeURIComponent(symbol)}&count=${Math.min(limit, 1000)}`,
  }),
  symbolsRequest: () => ({ url: `${REST}/0/public/AssetPairs` }),
  socketUrl: () => WS,
  subscription: (symbol, channel, native) => ({
    channel,
    messages: [JSON.stringify({
      method: 'subscribe',
      params: channel === 'bars' && native !== null
        ? { channel: 'ohlc', symbol: [symbol], interval: parseInt(native.code, 10) }
        : { channel: 'trade', symbol: [symbol] },
    })],
  }),
  parsers: {
    history: parseOhlc,
    trades: parseTrades,
    symbols: parseAssetPairs,
    candleMessage: (json) => parseV2Ohlc(json).map(unmarkedBar),
    tradeMessage: parseV2Trade,
  },
  subscriptionEvent: parseSubscriptionEvent,
  keepaliveMs: 30_000,
  keepalive: () => JSON.stringify({ method: 'ping' }),
  defaultSymbols: KRAKEN_DEFAULTS,
};