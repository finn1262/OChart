import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, field, num, str, toBar, toTrade, toVenueTrade, unmarkedBar,
  type JsonValue, type NativeInterval, type SubscriptionEvent, type VenueSpec,
} from './support.js';

const REST = 'https://www.deribit.com';
const WS = 'wss://www.deribit.com/ws/api/v2';

const NATIVES: readonly { readonly code: string; readonly minutes: number; readonly timeframe: Timeframe }[] = [
  { code: '1', minutes: 1, timeframe: parseTimeframe('1m') },
  { code: '3', minutes: 3, timeframe: parseTimeframe('3m') },
  { code: '5', minutes: 5, timeframe: parseTimeframe('5m') },
  { code: '10', minutes: 10, timeframe: parseTimeframe('10m') },
  { code: '15', minutes: 15, timeframe: parseTimeframe('15m') },
  { code: '30', minutes: 30, timeframe: parseTimeframe('30m') },
  { code: '60', minutes: 60, timeframe: parseTimeframe('1h') },
  { code: '120', minutes: 120, timeframe: parseTimeframe('2h') },
  { code: '180', minutes: 180, timeframe: parseTimeframe('3h') },
  { code: '1D', minutes: 1440, timeframe: parseTimeframe('1D') },
];

export const DERIBIT_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'BTC-PERPETUAL', description: 'BTC / USD Perpetual', venue: 'deribit', market: 'perp' },
  { symbol: 'ETH-PERPETUAL', description: 'ETH / USD Perpetual', venue: 'deribit', market: 'perp' },
  { symbol: 'SOL-PERPETUAL', description: 'SOL / USD Perpetual', venue: 'deribit', market: 'perp' },
];

/** Parses Deribit `get_tradingview_chart_data` parallel-array candles. */
export function parseChartData(json: JsonValue): readonly Bar[] {
  const result = asObject(field(asObject(json) ?? {}, 'result'));
  if (result === null) return [];
  const ticks = asArray(field(result, 'ticks'));
  const opens = asArray(field(result, 'open'));
  const highs = asArray(field(result, 'high'));
  const lows = asArray(field(result, 'low'));
  const closes = asArray(field(result, 'close'));
  const volumes = asArray(field(result, 'volume'));
  if (ticks === null || opens === null || highs === null || lows === null || closes === null || volumes === null) return [];
  const count = Math.min(ticks.length, opens.length, highs.length, lows.length, closes.length, volumes.length);
  const bars: Bar[] = [];
  for (let i = 0; i < count; i++) {
    const time = num(ticks[i]);
    const open = num(opens[i]);
    const high = num(highs[i]);
    const low = num(lows[i]);
    const close = num(closes[i]);
    const volume = num(volumes[i]);
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(time, open, high, low, close, volume));
  }
  return bars;
}

/** Parses Deribit `get_instruments` (futures and perpetuals only; options excluded). */
export function parseInstruments(json: JsonValue): readonly SymbolInfo[] {
  const rows = asArray(field(asObject(json) ?? {}, 'result'));
  if (rows === null) return [];
  const out: SymbolInfo[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const name = str(field(obj, 'instrument_name'));
    const kind = str(field(obj, 'kind'));
    if (name === null || (kind !== 'future' && kind !== 'option_future')) continue;
    const base = str(field(obj, 'base_currency')) ?? name.split('-')[0] ?? name;
    const quote = str(field(obj, 'quote_currency')) ?? 'USD';
    const perpetual = name.endsWith('-PERPETUAL') || field(obj, 'expiration_timestamp') === null;
    out.push({
      symbol: name,
      description: `${base} / ${quote} ${perpetual ? 'Perpetual' : 'Future'}`,
      venue: 'deribit',
      market: perpetual ? 'perp' : 'future',
    });
  }
  return out;
}

/** Parses Deribit `get_last_trades_by_instrument` rows. */
export function parseTrades(json: JsonValue): readonly Trade[] {
  const result = asObject(field(asObject(json) ?? {}, 'result'));
  const rows = asArray(field(result ?? {}, 'trades'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 'timestamp'));
    const price = num(field(obj, 'price'));
    const size = num(field(obj, 'amount'));
    if (time === null || price === null || size === null) continue;
    trades.push(toTrade(time, price, size));
  }
  return trades;
}

/** Parses Deribit WS `chart.trades.<instrument>.<resolution>` subscription data. */
export function parseChartTrades(json: JsonValue): readonly Bar[] {
  const params = asObject(field(asObject(json) ?? {}, 'params'));
  const channel = str(field(params ?? {}, 'channel')) ?? '';
  if (!channel.startsWith('chart.trades.')) return [];
  const rows = asArray(field(params ?? {}, 'data'));
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 't')) ?? num(field(obj, 'timestamp'));
    const open = num(field(obj, 'o')) ?? num(field(obj, 'open'));
    const high = num(field(obj, 'h')) ?? num(field(obj, 'high'));
    const low = num(field(obj, 'l')) ?? num(field(obj, 'low'));
    const close = num(field(obj, 'c')) ?? num(field(obj, 'close'));
    const volume = num(field(obj, 'v')) ?? num(field(obj, 'volume'));
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(time, open, high, low, close, volume));
  }
  return bars;
}

/** Parses Deribit WS `trades.<instrument>` subscription data. */
export function parseWsTrades(json: JsonValue): readonly Trade[] {
  const params = asObject(field(asObject(json) ?? {}, 'params'));
  const channel = str(field(params ?? {}, 'channel')) ?? '';
  if (!channel.startsWith('trades.')) return [];
  const rows = asArray(field(params ?? {}, 'data'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 'timestamp'));
    const price = num(field(obj, 'price'));
    const size = num(field(obj, 'amount'));
    if (time === null || price === null || size === null) continue;
    const seq = num(field(obj, 'trade_seq'));
    trades.push(toVenueTrade(time, price, size, seq === null ? str(field(obj, 'trade_seq')) : String(seq)));
  }
  return trades;
}

/** Detects Deribit WS subscription ACK and JSON-RPC error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  const error = asObject(field(obj, 'error'));
  if (error !== null) {
    const code = num(field(error, 'code'));
    const message = str(field(error, 'message')) ?? 'Deribit subscription error';
    return { kind: 'error', detail: code === null ? `Deribit: ${message}` : `Deribit ${code}: ${message}` };
  }
  if (field(obj, 'result') !== undefined && field(obj, 'id') !== undefined) return { kind: 'ack' };
  return null;
}

export function deribitNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'seconds' || timeframe.unit === 'ticks') return null;
  if (timeframe.unit === 'weeks' || timeframe.unit === 'months') return NATIVES[9] ?? null;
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

export const deribitSpec: VenueSpec = {
  id: 'deribit',
  name: 'Deribit',
  restBase: REST,
  wsBase: WS,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 1000 },
  nativeInterval: deribitNativeInterval,
  historyRequest: (symbol, native, request: HistoryRequest) => {
    const query = new URLSearchParams({ instrument_name: symbol, resolution: native.code });
    if (request.endTime !== undefined) query.set('end_timestamp', String(request.endTime));
    return { url: `${REST}/api/v2/public/get_tradingview_chart_data?${query.toString()}` };
  },
  tradesRequest: (symbol, limit) => ({
    url: `${REST}/api/v2/public/get_last_trades_by_instrument?instrument_name=${encodeURIComponent(symbol)}&count=${Math.min(limit, 1000)}&sorting=desc`,
  }),
  symbolsRequest: () => ({ url: `${REST}/api/v2/public/get_instruments?currency=BTC&kind=future&expired=false` }),
  socketUrl: () => WS,
  subscription: (symbol, channel, native) => {
    const topic = channel === 'bars' && native !== null
      ? `chart.trades.${symbol}.${native.code}`
      : `trades.${symbol}`;
    return { channel, messages: [JSON.stringify({
      jsonrpc: '2.0', id: 1, method: 'public/subscribe', params: { channels: [topic] },
    })] };
  },
  parsers: {
    history: parseChartData,
    trades: parseTrades,
    symbols: parseInstruments,
    candleMessage: (json) => parseChartTrades(json).map(unmarkedBar),
    tradeMessage: parseWsTrades,
  },
  subscriptionEvent: parseSubscriptionEvent,
  keepaliveMs: 10_000,
  keepalive: () => JSON.stringify({ jsonrpc: '2.0', method: 'public/ping' }),
  defaultSymbols: DERIBIT_DEFAULTS,
};