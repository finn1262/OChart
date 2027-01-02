import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type { HistoryRequest } from '../../shared/contracts.js';
import { parseTimeframe, timeframeMs } from '../timeframes.js';
import {
  asArray, asObject, chooseNativeInterval, field, num, str, toBar, toVenueTrade, unmarkedBar,
  type HistoryPage, type JsonValue, type NativeInterval, type SubscriptionEvent, type VenueSpec,
} from './support.js';

const REST = 'https://api.hyperliquid.xyz';
const WS = 'wss://api.hyperliquid.xyz/ws';

const NATIVES: readonly { readonly code: string; readonly timeframe: Timeframe }[] = [
  { code: '1m', timeframe: parseTimeframe('1m') },
  { code: '3m', timeframe: parseTimeframe('3m') },
  { code: '5m', timeframe: parseTimeframe('5m') },
  { code: '15m', timeframe: parseTimeframe('15m') },
  { code: '30m', timeframe: parseTimeframe('30m') },
  { code: '1h', timeframe: parseTimeframe('1h') },
  { code: '2h', timeframe: parseTimeframe('2h') },
  { code: '4h', timeframe: parseTimeframe('4h') },
  { code: '1d', timeframe: parseTimeframe('1D') },
];

export const HYPERLIQUID_DEFAULTS: readonly SymbolInfo[] = [
  { symbol: 'BTC', description: 'BTC / USD Perpetual', venue: 'hyperliquid', market: 'perp' },
  { symbol: 'ETH', description: 'ETH / USD Perpetual', venue: 'hyperliquid', market: 'perp' },
  { symbol: 'SOL', description: 'SOL / USD Perpetual', venue: 'hyperliquid', market: 'perp' },
];

/** Serialises a POST body for the main-process `net:fetch` IPC init. */
export function postBody(body: Record<string, unknown>): { url: string; initJson: string } {
  return {
    url: `${REST}/info`,
    initJson: JSON.stringify({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  };
}

/** Parses Hyperliquid `candleSnapshot` rows. */
export function parseCandleSnapshot(json: JsonValue): readonly Bar[] {
  const rows = asArray(json);
  if (rows === null) return [];
  const bars: Bar[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const time = num(field(obj, 't'));
    const open = num(field(obj, 'o'));
    const high = num(field(obj, 'h'));
    const low = num(field(obj, 'l'));
    const close = num(field(obj, 'c'));
    const volume = num(field(obj, 'v'));
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    bars.push(toBar(time, open, high, low, close, volume));
  }
  return bars;
}

/** Parses Hyperliquid `meta` instrument discovery (perpetuals). */
export function parseInfoSymbols(json: JsonValue): readonly SymbolInfo[] {
  const rows = asArray(field(asObject(json) ?? {}, 'universe'));
  if (rows === null) return [];
  const out: SymbolInfo[] = [];
  for (const row of rows) {
    const obj = asObject(row);
    if (obj === null) continue;
    const name = str(field(obj, 'name'));
    if (name === null) continue;
    out.push({ symbol: name, description: `${name} / USD Perpetual`, venue: 'hyperliquid', market: 'perp' });
  }
  return out;
}

/** Parses Hyperliquid WS `candle` channel notifications. */
export function parseWsCandle(json: JsonValue): readonly Bar[] {
  const obj = asObject(json);
  if (obj === null || str(field(obj, 'channel')) !== 'candle') return [];
  const data = asArray(field(obj, 'data')) ?? [field(obj, 'data')];
  const bars: Bar[] = [];
  for (const row of data) {
    const item = asObject(row);
    if (item === null) continue;
    const time = num(field(item, 't'));
    const open = num(field(item, 'o'));
    const high = num(field(item, 'h'));
    const low = num(field(item, 'l'));
    const close = num(field(item, 'c'));
    const volume = num(field(item, 'v'));
    if (time === null || open === null || high === null || low === null || close === null || volume === null) continue;
    // Hyperliquid candle WS events are provisional snapshots; there is no close flag.
    bars.push(toBar(time, open, high, low, close, volume, true));
  }
  return bars;
}

/** Parses Hyperliquid WS `trades` channel notifications. */
export function parseWsTrades(json: JsonValue): readonly Trade[] {
  const obj = asObject(json);
  if (obj === null || str(field(obj, 'channel')) !== 'trades') return [];
  const rows = asArray(field(obj, 'data'));
  if (rows === null) return [];
  const trades: Trade[] = [];
  for (const row of rows) {
    const item = asObject(row);
    if (item === null) continue;
    const time = num(field(item, 'time'));
    const price = num(field(item, 'px'));
    const size = num(field(item, 'sz'));
    if (time === null || price === null || size === null) continue;
    const tid = num(field(item, 'tid'));
    trades.push(toVenueTrade(time, price, size, tid === null ? str(field(item, 'tid')) : String(tid)));
  }
  return trades;
}

/** Detects Hyperliquid WS subscription ACK and error frames. */
export function parseSubscriptionEvent(json: JsonValue): SubscriptionEvent | null {
  const obj = asObject(json);
  if (obj === null) return null;
  const errorMsg = str(field(obj, 'error'));
  if (errorMsg !== null) return { kind: 'error', detail: `Hyperliquid: ${errorMsg}` };
  if (str(field(obj, 'channel')) === 'error') return { kind: 'error', detail: 'Hyperliquid subscription error' };
  if (str(field(obj, 'channel')) === 'subscriptionResponse' || str(field(obj, 'channel')) === 'pong') return { kind: 'ack' };
  return null;
}

export function hyperliquidNativeInterval(timeframe: Timeframe): NativeInterval | null {
  if (timeframe.unit === 'seconds' || timeframe.unit === 'ticks') return null;
  // Hyperliquid's native 1w/1M snapshots use non-standard anchors (Thursday weeks and
  // rolling month starts), so weekly/monthly candles aggregate from UTC daily candles:
  // Monday 00:00 UTC weeks and calendar months.
  if (timeframe.unit === 'weeks' || timeframe.unit === 'months' || timeframe.unit === 'days') return NATIVES[8] ?? null;
  const ms = timeframeMs(timeframe);
  return ms === null ? null : chooseNativeInterval(NATIVES, ms);
}

export const hyperliquidSpec: VenueSpec = {
  id: 'hyperliquid',
  name: 'Hyperliquid',
  restBase: REST,
  wsBase: WS,
  capabilities: { history: true, trades: true, bars: true, symbolDiscovery: true, maxHistoryBars: 5000 },
  nativeInterval: hyperliquidNativeInterval,
  historyPageLimit: 5000,
  historyRequest: (symbol, native, request: HistoryRequest, page?: HistoryPage) => {
    // candleSnapshot requires BOTH startTime and endTime and returns at most the most
    // recent 5000 candles inside the inclusive window.
    const nativeMs = timeframeMs(native.timeframe) ?? 86_400_000;
    const limit = Math.max(1, Math.min(page?.limit ?? request.limit, 5000));
    const rawEnd = page?.endTime ?? request.endTime ?? Date.now();
    const endTime = Math.floor(rawEnd / nativeMs) * nativeMs;
    const startTime = endTime - (limit - 1) * nativeMs;
    const req: Record<string, unknown> = { coin: symbol, interval: native.code, startTime, endTime };
    return postBody({ type: 'candleSnapshot', req });
  },
  symbolsRequest: () => postBody({ type: 'meta' }),
  socketUrl: () => WS,
  subscription: (symbol, channel, native) => {
    const sub = channel === 'bars' && native !== null
      ? { type: 'candle', coin: symbol, interval: native.code }
      : { type: 'trades', coin: symbol };
    return { channel, messages: [JSON.stringify({ method: 'subscribe', subscription: sub })] };
  },
  parsers: {
    history: parseCandleSnapshot,
    trades: () => [],
    symbols: parseInfoSymbols,
    candleMessage: (json) => parseWsCandle(json).map(unmarkedBar),
    tradeMessage: parseWsTrades,
  },
  subscriptionEvent: parseSubscriptionEvent,
  keepaliveMs: 30_000,
  keepalive: () => JSON.stringify({ method: 'ping' }),
  freshnessMs: 60_000,
  // Hyperliquid has no public REST trade history endpoint; live `trades` WS drives forming bars.
  defaultSymbols: HYPERLIQUID_DEFAULTS,
};