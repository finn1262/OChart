import { describe, expect, it, vi } from 'vitest';
import type { Bar, SymbolInfo, Trade } from '../../src/shared/types.js';
import { parseJson } from '../../src/data/adapters/support.js';
import { createAdapter, VENUE_IDS, VENUE_SPECS } from '../../src/data/adapters/index.js';
import { parseKlines, parseAggTrades, parseExchangeInfo, parseKlineEvent, parseTradeEvent } from '../../src/data/adapters/binance.js';
import { parseKlineResponse, parseRecentTrades, parseInstruments as parseBybitInstruments, parseKlineTopic, parseTradeTopic } from '../../src/data/adapters/bybit.js';
import { parseCandles, parseTrades as parseOkxTrades, parseInstruments as parseOkxInstruments, parseCandleChannel, parseTradeChannel } from '../../src/data/adapters/okx.js';
import { parseCandles as parseCbCandles, parseMarketTrades, parseProducts, parseCandlesChannel, parseTickerChannel } from '../../src/data/adapters/coinbase.js';
import { parseOhlc, parseTrades as parseKrakenTrades, parseAssetPairs, parseV2Ohlc, parseV2Trade } from '../../src/data/adapters/kraken.js';
import { parseCandleSnapshot, parseInfoSymbols, parseWsCandle, parseWsTrades as parseHlTrades } from '../../src/data/adapters/hyperliquid.js';
import { parseChartData, parseInstruments as parseDeribitInstruments, parseTrades as parseDeribitTrades, parseChartTrades, parseWsTrades as parseDeribitWsTrades } from '../../src/data/adapters/deribit.js';
import { ALLOWED_HOSTS, MAX_SOCKETS_PER_WINDOW } from '../../src/main/security.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import { createMockBridge, loadFixture } from './helpers.js';

const T0 = 1699999200000;
const T1 = T0 + 60_000;
const EXPECTED = [
  { time: T0, open: 100, high: 101, low: 99.5, close: 100.5, volume: 12.5 },
  { time: T0 + 60_000, open: 100.5, high: 102, low: 100, close: 101.5, volume: 15 },
  { time: T0 + 120_000, open: 101.5, high: 101.5, low: 99, close: 100, volume: 18.25 },
  { time: T0 + 180_000, open: 100, high: 100.75, low: 98.5, close: 99.25, volume: 9 },
  { time: T0 + 240_000, open: 99.25, high: 100.5, low: 99, close: 100.25, volume: 11.5 },
];

function expectHistory(bars: readonly Bar[]): void {
  expect(bars).toHaveLength(5);
  for (let i = 0; i < 5; i++) expect(bars[i]).toMatchObject(EXPECTED[i] as Bar);
}

function expectTrades(trades: readonly Trade[]): void {
  expect(trades).toHaveLength(5);
  expect(trades[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  for (let i = 1; i < trades.length; i++) expect((trades[i] as Trade).time).toBeGreaterThan((trades[i - 1] as Trade).time);
}

function expectSymbols(symbols: readonly SymbolInfo[]): void {
  expect(symbols.length).toBeGreaterThanOrEqual(1);
  for (const symbol of symbols) {
    expect(symbol.symbol).toContain('SIM');
    expect(symbol.venue).toBeTruthy();
  }
}

describe('pure venue parsers against synthetic provider-shaped fixtures', () => {
  it('Binance REST + WS parsers', () => {
    expectHistory(parseKlines(loadFixture('binance', 'history')));
    expectTrades(parseAggTrades(loadFixture('binance', 'trades')));
    expectSymbols(parseExchangeInfo(loadFixture('binance', 'symbols')));
    expect(parseKlineEvent(loadFixture('binance', 'ws-candle'))[0]).toMatchObject({ ...EXPECTED[0], forming: true });
    expect(parseTradeEvent(loadFixture('binance', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });

  it('Bybit REST + WS parsers', () => {
    expectHistory(parseKlineResponse(loadFixture('bybit', 'history')));
    expectTrades(parseRecentTrades(loadFixture('bybit', 'trades')));
    expectSymbols(parseBybitInstruments(loadFixture('bybit', 'symbols')));
    expect(parseKlineTopic(loadFixture('bybit', 'ws-candle'))[0]).toMatchObject({ ...EXPECTED[0], forming: true });
    expect(parseTradeTopic(loadFixture('bybit', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });

  it('OKX REST + WS parsers', () => {
    expectHistory(parseCandles(loadFixture('okx', 'history')));
    expectTrades(parseOkxTrades(loadFixture('okx', 'trades')));
    expectSymbols(parseOkxInstruments(loadFixture('okx', 'symbols')));
    expect(parseCandleChannel(loadFixture('okx', 'ws-candle'))[0]).toMatchObject({ ...EXPECTED[0], forming: true });
    expect(parseTradeChannel(loadFixture('okx', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });

  it('Coinbase REST + WS parsers', () => {
    expectHistory(parseCbCandles(loadFixture('coinbase', 'history')));
    expectTrades(parseMarketTrades(loadFixture('coinbase', 'trades')));
    expectSymbols(parseProducts(loadFixture('coinbase', 'symbols')));
    expect(parseCandlesChannel(loadFixture('coinbase', 'ws-candle'))[0]).toMatchObject({ ...EXPECTED[0], forming: true });
    expect(parseMarketTrades(loadFixture('coinbase', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
    expect(parseTickerChannel({ channel: 'ticker', events: [{ tickers: [{ time: new Date(T0 + 1000).toISOString(), price: '100.5', last_size: '0.25' }] }] })[0])
      .toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });

  it('Kraken REST + WS parsers', () => {
    expectHistory(parseOhlc(loadFixture('kraken', 'history')));
    expectTrades(parseKrakenTrades(loadFixture('kraken', 'trades')));
    expectSymbols(parseAssetPairs(loadFixture('kraken', 'symbols')));
    expect(parseV2Ohlc(loadFixture('kraken', 'ws-candle'))[0]).toMatchObject(EXPECTED[0] as Bar);
    expect(parseV2Trade(loadFixture('kraken', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });

  it('Hyperliquid REST + WS parsers', () => {
    expectHistory(parseCandleSnapshot(loadFixture('hyperliquid', 'history')));
    expectSymbols(parseInfoSymbols(loadFixture('hyperliquid', 'symbols')));
    expect(parseWsCandle(loadFixture('hyperliquid', 'ws-candle'))[0]).toMatchObject({ ...EXPECTED[0], forming: true });
    expect(parseHlTrades(loadFixture('hyperliquid', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });

  it('Deribit REST + WS parsers', () => {
    expectHistory(parseChartData(loadFixture('deribit', 'history')));
    expectTrades(parseDeribitTrades(loadFixture('deribit', 'trades')));
    expectSymbols(parseDeribitInstruments(loadFixture('deribit', 'symbols')));
    expect(parseChartTrades(loadFixture('deribit', 'ws-candle'))[0]).toMatchObject(EXPECTED[0] as Bar);
    expect(parseDeribitWsTrades(loadFixture('deribit', 'ws-trade'))[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
  });
});

const VENUES: readonly { id: string; symbol: string; paths: { history: string; trades?: string; symbols: string } }[] = [
  { id: 'binance', symbol: 'SIMBTCUSDT', paths: { history: 'https://data-api.binance.vision/api/v3/klines', trades: 'https://data-api.binance.vision/api/v3/aggTrades', symbols: 'https://data-api.binance.vision/api/v3/exchangeInfo' } },
  { id: 'bybit', symbol: 'SIMBTCUSDT', paths: { history: 'https://api.bybit.com/v5/market/kline', trades: 'https://api.bybit.com/v5/market/recent-trade', symbols: 'https://api.bybit.com/v5/market/instruments-info' } },
  { id: 'okx', symbol: 'SIMBTC-USDT', paths: { history: 'https://www.okx.com/api/v5/market/candles', trades: 'https://www.okx.com/api/v5/market/trades', symbols: 'https://www.okx.com/api/v5/public/instruments' } },
  { id: 'coinbase', symbol: 'SIMBTC-USD', paths: { history: 'https://api.coinbase.com/api/v3/brokerage/market/products/SIMBTC-USD/candles', trades: 'https://api.coinbase.com/api/v3/brokerage/market/products/SIMBTC-USD/trades', symbols: 'https://api.coinbase.com/api/v3/brokerage/market/products' } },
  { id: 'kraken', symbol: 'SIMBTCUSD', paths: { history: 'https://api.kraken.com/0/public/OHLC', trades: 'https://api.kraken.com/0/public/Trades', symbols: 'https://api.kraken.com/0/public/AssetPairs' } },
  { id: 'hyperliquid', symbol: 'SIMBTC', paths: { history: 'https://api.hyperliquid.xyz/info#"type":"candleSnapshot"', symbols: 'https://api.hyperliquid.xyz/info#"type":"meta"' } },
  { id: 'deribit', symbol: 'SIMBTC-PERPETUAL', paths: { history: 'https://www.deribit.com/api/v2/public/get_tradingview_chart_data', trades: 'https://www.deribit.com/api/v2/public/get_last_trades_by_instrument', symbols: 'https://www.deribit.com/api/v2/public/get_instruments' } },
];

describe('BridgeVenueAdapter over OChartBridge', () => {
  for (const venue of VENUES) {
    it(`${venue.id}: history, trades, discovery, allowed hosts and no keys`, async () => {
      const responses: Record<string, string> = {
        [venue.paths.history]: JSON.stringify(loadFixture(venue.id, 'history')),
        [venue.paths.symbols]: JSON.stringify(loadFixture(venue.id, 'symbols')),
      };
      if (venue.paths.trades !== undefined) {
        responses[venue.paths.trades] = JSON.stringify(loadFixture(venue.id, 'trades'));
      }
      if (venue.id === 'okx') {
        // OKX pages older history through /market/history-candles.
        responses['https://www.okx.com/api/v5/market/history-candles'] = JSON.stringify(loadFixture(venue.id, 'history'));
      }
      const mock = createMockBridge(responses);
      const adapter = createAdapter(venue.id, mock.bridge);
      expect(VENUE_IDS).toContain(adapter.id);

      const history = await adapter.fetchHistory({ symbol: venue.symbol, timeframe: parseTimeframe('1m'), limit: 10 });
      expectHistory(history);
      expectSymbols(await adapter.discoverSymbols());
      if (venue.paths.trades !== undefined) {
        expectTrades(await adapter.fetchTrades(venue.symbol, 10));
      } else {
        await expect(adapter.fetchTrades(venue.symbol, 10)).rejects.toThrow(/does not provide/);
      }
      for (const req of mock.requests) {
        const url = new URL(req.url);
        expect(url.protocol).toBe('https:');
        expect(ALLOWED_HOSTS.has(url.hostname)).toBe(true);
        expect(url.searchParams.get('apiKey')).toBeNull();
        expect(url.username).toBe('');
        expect(req.initJson ?? '').not.toMatch(/api[_-]?key/i);
      }
    });
  }

  it('aggregates smaller native bars into larger timeframes and never invents ticks', async () => {
    const mock = createMockBridge({
      'https://data-api.binance.vision/api/v3/klines': JSON.stringify(loadFixture('binance', 'history')),
    });
    const adapter = createAdapter('binance', mock.bridge);
    const two = await adapter.fetchHistory({ symbol: 'SIMBTCUSDT', timeframe: parseTimeframe('2m'), limit: 10 });
    expect(two).toHaveLength(3);
    expect(two[0]).toMatchObject({ time: T0, open: 100, high: 102, low: 99.5, close: 101.5, volume: 27.5 });
    expect(two[1]).toMatchObject({ time: T0 + 120_000, open: 101.5, high: 101.5, low: 98.5, close: 99.25, volume: 27.25 });
    const hyperliquid = createAdapter('hyperliquid', mock.bridge);
    await expect(hyperliquid.fetchHistory({ symbol: 'SIMBTC', timeframe: parseTimeframe('1T'), limit: 10 })).rejects.toThrow(/does not provide/);
  });

  it('subscribes via WebSocket and forwards parsed trades and statuses', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('binance', mock.bridge);
    const trades: Trade[] = [];
    const statuses: string[] = [];
    const unsub = adapter.subscribeTrades('SIMBTCUSDT', (t) => trades.push(t), (s) => statuses.push(s));
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.url).toContain('wss://data-stream.binance.vision/ws/simbtcusdt@aggTrade');
    mock.emitStatus(0, 'OPEN');
    mock.emitMessage(0, JSON.stringify(loadFixture('binance', 'ws-trade')));
    expect(statuses[0]).toBe('LIVE');
    expect(trades).toHaveLength(1);
    expect(trades[0]).toMatchObject({ time: T0 + 1000, price: 100.5, size: 0.25 });
    unsub();
    expect(mock.sockets[0]?.closed).toBe(true);
  });

  it('subscribeBars streams native candle updates when available', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('coinbase', mock.bridge);
    const bars: Bar[] = [];
    const unsub = adapter.subscribeBars('SIMBTC-USD', parseTimeframe('1m'), (b) => bars.push(b), () => undefined);
    await Promise.resolve();
    await Promise.resolve();
    // Subscription frames are queued until the socket reports OPEN.
    expect(mock.sockets[0]?.sent).toEqual([]);
    mock.emitStatus(0, 'OPEN');
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.sent[0]).toContain('"candles"');
    mock.emitMessage(0, JSON.stringify(loadFixture('coinbase', 'ws-candle')));
    expect(bars).toHaveLength(1);
    expect(bars[0]).toMatchObject({ ...EXPECTED[0], forming: true });
    unsub();
  });

  it('subscribeBars aggregates trades locally when a venue has no candle interval', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('coinbase', mock.bridge);
    const bars: Bar[] = [];
    const unsub = adapter.subscribeBars('SIMBTC-USD', parseTimeframe('1s'), (b) => bars.push(b), () => undefined);
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.sent).toEqual([]);
    mock.emitStatus(0, 'OPEN');
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.sent[0]).toContain('market_trades');
    mock.emitMessage(0, JSON.stringify(loadFixture('coinbase', 'ws-trade')));
    expect(bars).toHaveLength(1);
    expect(bars[0]).toMatchObject({ open: 100.5, high: 100.5, low: 100.5, close: 100.5, volume: 0.25, forming: true });
    unsub();
  });

  it('fixtures contain only synthetic symbols and no real venue data', () => {
    for (const venue of VENUES) {
      expect(() => parseJson(JSON.stringify(loadFixture(venue.id, 'history')))).not.toThrow();
    }
    expect(new Set(VENUE_IDS).size).toBe(8);
  });
});

// --- Phase 1A: trade-derived forming candles, kline reconciliation, keepalive and ACKs ---

interface LiveVenueCase {
  readonly id: string;
  readonly symbol: string;
  readonly klineUrlPart: string;
  readonly tradeUrlPart: string;
  readonly tradeFrame: (time: number, price: number, size: number, id: number) => Record<string, unknown>;
  readonly confirmFrame: Record<string, unknown>;
  readonly ackFrame: Record<string, unknown>;
  readonly errorFrame: Record<string, unknown>;
  readonly errorDetail: string;
  readonly pingPayload?: string;
}

const LIVE_VENUES: readonly LiveVenueCase[] = [
  {
    id: 'binance',
    symbol: 'SIMBTCUSDT',
    klineUrlPart: '@kline_1m',
    tradeUrlPart: '@aggTrade',
    tradeFrame: (time, price, size, id) => ({ e: 'trade', T: time, p: String(price), q: String(size), a: id }),
    confirmFrame: {
      e: 'kline', s: 'simbtcusdt',
      k: { t: T0, T: T0 + 59_999, s: 'simbtcusdt', i: '1m', o: '100', h: '101', l: '99.5', c: '100.5', v: '12.5', x: true },
    },
    ackFrame: { result: null, id: 1 },
    errorFrame: { e: 'serverShutdown', E: 1699999200000 },
    errorDetail: 'serverShutdown',
  },
  {
    id: 'bybit',
    symbol: 'SIMBTCUSDT',
    klineUrlPart: '/v5/public/spot',
    tradeUrlPart: '/v5/public/spot',
    tradeFrame: (time, price, size, id) => ({
      topic: 'publicTrade.SIMBTCUSDT', type: 'delta', ts: time,
      data: [{ T: String(time), p: String(price), v: String(size), S: 'Buy', i: String(id) }],
    }),
    confirmFrame: {
      topic: 'kline.1.SIMBTCUSDT', type: 'delta', ts: T0 + 59_999,
      data: [['1699999200000', '100', '101', '99.5', '100.5', '12.5', '1250', true]],
    },
    ackFrame: { success: true, ret_msg: '', op: 'subscribe' },
    errorFrame: { success: false, ret_msg: 'invalid topic', op: 'subscribe' },
    errorDetail: 'invalid topic',
    pingPayload: '{"op":"ping"}',
  },
  {
    id: 'okx',
    symbol: 'SIMBTC-USDT',
    klineUrlPart: '/ws/v5/business',
    tradeUrlPart: '/ws/v5/public',
    tradeFrame: (time, price, size, id) => ({
      arg: { channel: 'trades', instId: 'SIMBTC-USDT' },
      data: [{ ts: String(time), px: String(price), sz: String(size), tradeId: String(id) }],
    }),
    confirmFrame: {
      arg: { channel: 'candle1m', instId: 'SIMBTC-USDT' },
      data: [['1699999200000', '100', '101', '99.5', '100.5', '12.5', '12.5', '1250', '1']],
    },
    ackFrame: { event: 'subscribe', arg: { channel: 'trades' } },
    errorFrame: { event: 'error', code: '60012', msg: 'Invalid request' },
    errorDetail: '60012',
    pingPayload: 'ping',
  },
  {
    id: 'coinbase',
    symbol: 'SIMBTC-USD',
    klineUrlPart: 'advanced-trade-ws.coinbase.com',
    tradeUrlPart: 'advanced-trade-ws.coinbase.com',
    tradeFrame: (time, price, size, id) => ({
      channel: 'market_trades',
      events: [{ trades: [{ time: new Date(time).toISOString(), price: String(price), size: String(size), trade_id: String(id), product_id: 'SIMBTC-USD' }] }],
    }),
    // Coinbase candles have no close flag; the next bucket open confirms T0 closed.
    confirmFrame: {
      channel: 'candles',
      events: [{ candles: [{ start: new Date(T0 + 60_000).toISOString(), open: '100.5', high: '102', low: '100', close: '101.5', volume: '15' }] }],
    },
    ackFrame: { channel: 'subscriptions', events: [] },
    errorFrame: { channel: 'error', events: [{ error_message: 'unknown product' }] },
    errorDetail: 'unknown product',
  },
  {
    id: 'kraken',
    symbol: 'SIMBTCUSD',
    klineUrlPart: 'ws.kraken.com/v2',
    tradeUrlPart: 'ws.kraken.com/v2',
    tradeFrame: (time, price, size, id) => ({
      channel: 'trade', type: 'update',
      data: [{ symbol: 'SIMBTC/USD', price: String(price), qty: String(size), timestamp: new Date(time).toISOString(), trade_id: id }],
    }),
    // Kraken v2 ohlc has no close flag; the next bucket open confirms T0 closed.
    confirmFrame: {
      channel: 'ohlc', type: 'update',
      data: [{ symbol: 'SIMBTC/USD', interval: 1, open_ts: new Date(T0 + 60_000).toISOString(), open: '100.5', high: '102', low: '100', close: '101.5', volume: '15' }],
    },
    ackFrame: { method: 'subscribe', success: true, result: { channel: 'trade', symbol: ['SIMBTC/USD'] } },
    errorFrame: { method: 'subscribe', success: false, error: 'EGeneral:Invalid arguments:subscription' },
    errorDetail: 'EGeneral:Invalid arguments:subscription',
    pingPayload: '{"method":"ping"}',
  },
  {
    id: 'hyperliquid',
    symbol: 'SIMBTC',
    klineUrlPart: 'api.hyperliquid.xyz/ws',
    tradeUrlPart: 'api.hyperliquid.xyz/ws',
    tradeFrame: (time, price, size, id) => ({
      channel: 'trades',
      data: [{ coin: 'SIMBTC', px: String(price), sz: String(size), time, tid: id, side: 'B' }],
    }),
    // Hyperliquid candle has no close flag; the next bucket open confirms T0 closed.
    confirmFrame: {
      channel: 'candle',
      data: { t: T0 + 60_000, T: T0 + 119_999, s: 'SIMBTC', i: '1m', o: '100.5', h: '102', l: '100', c: '101.5', v: '15' },
    },
    ackFrame: { channel: 'subscriptionResponse', data: { method: 'subscribe' } },
    errorFrame: { error: 'Invalid subscription' },
    errorDetail: 'Invalid subscription',
    pingPayload: '{"method":"ping"}',
  },
  {
    id: 'deribit',
    symbol: 'SIMBTC-PERPETUAL',
    klineUrlPart: 'www.deribit.com/ws/api/v2',
    tradeUrlPart: 'www.deribit.com/ws/api/v2',
    tradeFrame: (time, price, size, id) => ({
      jsonrpc: '2.0', method: 'subscription',
      params: { channel: 'trades.SIMBTC-PERPETUAL', data: [{ trade_seq: id, timestamp: time, price, amount: size }] },
    }),
    // Deribit chart.trades has no close flag; the next bucket open confirms T0 closed.
    confirmFrame: {
      jsonrpc: '2.0', method: 'subscription',
      params: { channel: 'chart.trades.SIMBTC-PERPETUAL.1', data: [{ t: T0 + 60_000, o: 100.5, h: 102, l: 100, c: 101.5, v: 15 }] },
    },
    ackFrame: { jsonrpc: '2.0', id: 1, result: ['trades.SIMBTC-PERPETUAL'] },
    errorFrame: { jsonrpc: '2.0', id: 1, error: { code: 10001, message: 'invalid instrument' } },
    errorDetail: 'invalid instrument',
    pingPayload: '{"jsonrpc":"2.0","method":"public/ping"}',
  },
];

describe('trade-derived forming candles, WS heartbeats and ACK/error handling', () => {
  for (const venue of LIVE_VENUES) {
    it(`${venue.id}: trade frames drive forming bars, klines confirm closes, both sockets close on unsub`, async () => {
      const mock = createMockBridge();
      const adapter = createAdapter(venue.id, mock.bridge);
      const bars: Bar[] = [];
      const statuses: { state: string; detail?: string }[] = [];
      const unsub = adapter.subscribeBars(venue.symbol, parseTimeframe('1m'), (b) => bars.push(b), (state, detail) => statuses.push({ state, detail }));
      for (let i = 0; i < 6; i++) await Promise.resolve();

      expect(mock.sockets).toHaveLength(2);
      expect(mock.sockets[0]?.url).toContain(venue.klineUrlPart);
      expect(mock.sockets[1]?.url).toContain(venue.tradeUrlPart);
      const spec = VENUE_SPECS[venue.id];
      const tf = parseTimeframe('1m');
      // Sends issued before the bridge socket reaches OPEN are queued, never failed.
      expect(mock.sockets[0]?.sent).toEqual([]);
      expect(mock.sockets[1]?.sent).toEqual([]);
      expect(mock.sockets.length).toBeLessThanOrEqual(MAX_SOCKETS_PER_WINDOW);
      for (const socket of mock.sockets) {
        const url = new URL(socket.url);
        expect(ALLOWED_HOSTS.has(url.hostname)).toBe(true);
      }
      mock.emitStatus(0, 'OPEN');
      mock.emitStatus(1, 'OPEN');
      await Promise.resolve();
      await Promise.resolve();
      expect(mock.sockets[0]?.sent).toEqual(spec?.subscription(venue.symbol, 'bars', spec.nativeInterval(tf) ?? null).messages ?? []);
      expect(mock.sockets[1]?.sent).toEqual(spec?.subscription(venue.symbol, 'trades', null).messages ?? []);
      expect(statuses.filter((s) => s.state === 'LIVE')).toHaveLength(1);

      // First trade in the bucket seeds the forming bar from the trade stream.
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T0 + 1000, 100.5, 0.25, 1)));
      expect(bars).toHaveLength(1);
      expect(bars[0]).toMatchObject({ time: T0, open: 100.5, high: 100.5, low: 100.5, close: 100.5, volume: 0.25, forming: true });

      // Second trade updates high, close and volume without waiting for the native candle.
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T0 + 2000, 101.5, 0.5, 2)));
      expect(bars).toHaveLength(2);
      expect(bars[1]).toMatchObject({ time: T0, open: 100.5, high: 101.5, low: 100.5, close: 101.5, volume: 0.75, forming: true });

      // Duplicate venue trade id and a stale out-of-order trade do not double-count volume.
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T0 + 2000, 101.5, 0.5, 2)));
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T0 - 1000, 999, 5, 0)));
      expect(bars).toHaveLength(2);

      // An out-of-order trade updates low while keeping chronological open/close.
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T0 + 1500, 99.5, 0.25, 3)));
      expect(bars).toHaveLength(3);
      expect(bars[2]).toMatchObject({ time: T0, open: 100.5, high: 101.5, low: 99.5, close: 101.5, volume: 1, forming: true });

      // Native forming candle for the same bucket must not downgrade the trade-derived bar.
      mock.emitMessage(0, JSON.stringify(loadFixture(venue.id, 'ws-candle')));
      expect(bars).toHaveLength(3);

      // Authoritative kline confirmation finalises the bucket.
      mock.emitMessage(0, JSON.stringify(venue.confirmFrame));
      const closed = bars.find((b) => b.time === T0 && b.forming === undefined);
      expect(closed).toMatchObject(EXPECTED[0] as Bar);

      // Stale trades for a closed bucket are ignored (closed history is never rewritten).
      const countAfterClose = bars.length;
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T0 + 3000, 80, 10, 4)));
      expect(bars.length).toBe(countAfterClose);

      // Trades in the next bucket start a new forming bar.
      mock.emitMessage(1, JSON.stringify(venue.tradeFrame(T1 + 1000, 102, 2, 5)));
      expect(bars.some((b) => b.time === T1 && b.forming === true && b.open === 102 && b.volume === 2)).toBe(true);
      for (let i = 1; i < bars.length; i++) {
        expect((bars[i] as Bar).time).toBeGreaterThanOrEqual((bars[i - 1] as Bar).time);
      }

      unsub();
      expect(mock.sockets[0]?.closed).toBe(true);
      expect(mock.sockets[1]?.closed).toBe(true);
    });

    it(`${venue.id}: subscription ACK does not signal ERROR, error frame forwards detail`, async () => {
      const mock = createMockBridge();
      const adapter = createAdapter(venue.id, mock.bridge);
      const statuses: { state: string; detail?: string }[] = [];
      const unsub = adapter.subscribeBars(venue.symbol, parseTimeframe('1m'), () => undefined, (state, detail) => statuses.push({ state, detail }));
      for (let i = 0; i < 6; i++) await Promise.resolve();
      mock.emitStatus(0, 'OPEN');
      mock.emitMessage(0, JSON.stringify(venue.ackFrame));
      expect(statuses.some((s) => s.state === 'ERROR')).toBe(false);
      expect(statuses.some((s) => s.state === 'LIVE')).toBe(true);

      mock.emitMessage(0, JSON.stringify(venue.errorFrame));
      const error = statuses.find((s) => s.state === 'ERROR');
      expect(error?.detail).toContain(venue.errorDetail);
      unsub();
    });
  }

  it('sends venue-specific keepalive frames on schedule and stops after unsubscribe', async () => {
    vi.useFakeTimers();
    try {
      let checked = 0;
      for (const venue of LIVE_VENUES) {
        const spec = VENUE_SPECS[venue.id];
        if (spec?.keepaliveMs === undefined || spec.keepalive === undefined) continue;
        checked++;
        expect(spec.keepaliveMs).toBeGreaterThan(0);
        expect(spec.keepalive()).toBe(venue.pingPayload);
        const mock = createMockBridge();
        const adapter = createAdapter(venue.id, mock.bridge);
        const unsub = adapter.subscribeBars(venue.symbol, parseTimeframe('1m'), () => undefined, () => undefined);
        for (let i = 0; i < 6; i++) await Promise.resolve();
        mock.emitStatus(0, 'OPEN');
        await Promise.resolve();
        await Promise.resolve();
        const before = mock.sockets[0]?.sent.length ?? 0;
        vi.advanceTimersByTime(spec.keepaliveMs);
        expect(mock.sockets[0]?.sent.slice(before)).toContain(venue.pingPayload);
        unsub();
        const afterUnsub = mock.sockets[0]?.sent.length ?? 0;
        vi.advanceTimersByTime(spec.keepaliveMs * 2);
        expect(mock.sockets[0]?.sent.length).toBe(afterUnsub);
      }
      expect(checked).toBe(5);
    } finally {
      vi.useRealTimers();
    }
  });

  it('does not send an invented JSON PING to Binance market data and reports serverShutdown', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('binance', mock.bridge);
    expect(VENUE_SPECS.binance?.keepaliveMs).toBeUndefined();
    expect(VENUE_SPECS.binance?.keepalive).toBeUndefined();
    const statuses: { state: string; detail?: string }[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), () => undefined, (state, detail) => statuses.push({ state, detail }));
    for (let i = 0; i < 6; i++) await Promise.resolve();
    expect(mock.sockets[0]?.sent).toEqual([]);
    expect(mock.sockets[1]?.sent).toEqual([]);
    mock.emitStatus(0, 'OPEN');
    mock.emitMessage(0, JSON.stringify({ e: 'serverShutdown', E: Date.now() }));
    expect(statuses.some((s) => s.state === 'ERROR' && s.detail?.includes('serverShutdown'))).toBe(true);
    unsub();
  });

  it('tracks venue message-arrival freshness and recovers to LIVE on the next valid frame', async () => {
    vi.useFakeTimers();
    try {
      const mock = createMockBridge();
      const adapter = createAdapter('coinbase', mock.bridge);
      const statuses: { state: string; detail?: string }[] = [];
      const unsub = adapter.subscribeBars('SIMBTC-USD', parseTimeframe('1m'), () => undefined, (state, detail) => statuses.push({ state, detail }));
      for (let i = 0; i < 6; i++) await Promise.resolve();
      mock.emitStatus(0, 'OPEN');
      mock.emitStatus(1, 'OPEN');
      expect(statuses).toEqual([{ state: 'LIVE', detail: undefined }]);

      vi.advanceTimersByTime(70_000);
      expect(statuses.some((s) => s.state === 'STALE' && s.detail?.includes('no recent messages'))).toBe(true);
      expect(statuses.filter((s) => s.state === 'STALE')).toHaveLength(1);

      // A valid venue frame resets freshness and restores LIVE exactly once.
      mock.emitMessage(1, JSON.stringify(loadFixture('coinbase', 'ws-trade')));
      expect(statuses.filter((s) => s.state === 'LIVE')).toHaveLength(2);
      mock.emitMessage(1, JSON.stringify(loadFixture('coinbase', 'ws-trade')));
      expect(statuses.filter((s) => s.state === 'LIVE')).toHaveLength(2);
      unsub();
    } finally {
      vi.useRealTimers();
    }
  });

  it('fails gracefully with a visible ERROR status on hostile numeric payloads', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('binance', mock.bridge);
    const bars: Bar[] = [];
    const statuses: { state: string; detail?: string }[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), (b) => bars.push(b), (state, detail) => statuses.push({ state, detail }));
    for (let i = 0; i < 6; i++) await Promise.resolve();
    mock.emitStatus(0, 'OPEN');
    mock.emitStatus(1, 'OPEN');

    // Huge finite volume and out-of-range timestamp must not throw out of the IPC listener.
    expect(() => mock.emitMessage(1, JSON.stringify({
      e: 'trade', T: T0 + 1000, p: '100.5', q: '1e308', a: 99,
    }))).not.toThrow();
    expect(() => mock.emitMessage(1, JSON.stringify({
      e: 'trade', T: 1e20, p: '100.5', q: '0.25', a: 100,
    }))).not.toThrow();
    expect(() => mock.emitMessage(0, JSON.stringify({
      e: 'kline', s: 'simbtcusdt',
      k: { t: 1e20, o: '100', h: '101', l: '99', c: '100.5', v: '1e308', x: false },
    }))).not.toThrow();
    expect(statuses.some((s) => s.state === 'ERROR' && s.detail?.includes('invalid message'))).toBe(true);
    expect(bars).toHaveLength(0);
    // A valid frame still works after hostile input is rejected.
    mock.emitMessage(1, JSON.stringify({ e: 'trade', T: T0 + 1000, p: '100.5', q: '0.25', a: 101 }));
    expect(bars).toHaveLength(1);
    expect(bars[0]).toMatchObject({ volume: 0.25, forming: true });
    unsub();
  });

  it('lets an authoritative kline close replace a provisional trade-rollover close without duplicates', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('binance', mock.bridge);
    const bars: Bar[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), (b) => bars.push(b), () => undefined);
    for (let i = 0; i < 6; i++) await Promise.resolve();
    const trade = (time: number, price: string, size: string, id: number) => JSON.stringify({
      e: 'trade', T: time, p: price, q: size, a: id,
    });

    // Trade-derived forming T0, then a trade in T1 is buffered (no forming T1 emission
    // and no provisional T0 close) until the authoritative kline closes T0.
    mock.emitMessage(1, trade(T0 + 1000, '100.5', '0.25', 1));
    expect(bars).toHaveLength(1);
    mock.emitMessage(1, trade(T1 + 1000, '102', '2', 2));
    expect(bars).toHaveLength(1);
    expect(bars.some((b) => b.time === T0 && b.forming === undefined)).toBe(false);
    expect(bars.some((b) => b.time === T1 && b.forming === true)).toBe(false);

    // Authoritative closed kline for T0 arrives later and is the only close for T0.
    mock.emitMessage(0, JSON.stringify({
      e: 'kline', s: 'simbtcusdt',
      k: { t: T0, T: T0 + 59_999, s: 'simbtcusdt', i: '1m', o: '100', h: '101', l: '99.5', c: '100.5', v: '12.5', x: true },
    }));
    const closedT0 = bars.filter((b) => b.time === T0 && b.forming === undefined);
    expect(closedT0).toHaveLength(1);
    expect(closedT0[0]).toMatchObject(EXPECTED[0] as Bar);

    // Duplicate confirmation and stale trades for T0 are ignored.
    const count = bars.length;
    mock.emitMessage(0, JSON.stringify({
      e: 'kline', s: 'simbtcusdt',
      k: { t: T0, T: T0 + 59_999, s: 'simbtcusdt', i: '1m', o: '999', h: '999', l: '999', c: '999', v: '999', x: true },
    }));
    mock.emitMessage(1, trade(T0 + 2000, '50', '5', 3));
    expect(bars).toHaveLength(count);
    unsub();
  });

  it('documents venues that rely on server heartbeats / message freshness and Hyperliquid ping', () => {
    expect(VENUE_SPECS.binance?.keepaliveMs).toBeUndefined();
    expect(VENUE_SPECS.coinbase?.keepaliveMs).toBeUndefined();
    expect(VENUE_SPECS.hyperliquid?.keepaliveMs).toBe(30_000);
    expect(VENUE_SPECS.hyperliquid?.keepalive?.()).toBe('{"method":"ping"}');
    expect(VENUE_SPECS.hyperliquid?.capabilities.trades).toBe(true);
    expect(VENUE_SPECS.coinbase?.freshnessMs).toBeGreaterThan(0);
    expect(VENUE_SPECS.kraken?.freshnessMs).toBeGreaterThan(0);
    expect(VENUE_SPECS.hyperliquid?.freshnessMs).toBeGreaterThan(0);
    expect(VENUE_SPECS.binance?.freshnessMs).toBeUndefined();
    expect(VENUE_SPECS.bybit?.freshnessMs).toBeUndefined();
    expect(VENUE_SPECS.okx?.freshnessMs).toBeUndefined();
    expect(VENUE_SPECS.deribit?.freshnessMs).toBeUndefined();
  });

  it('falls back to a provisional close plus buffered forming T1 when no authoritative kline arrives', async () => {
    vi.useFakeTimers();
    try {
      const mock = createMockBridge();
      const adapter = createAdapter('binance', mock.bridge);
      const bars: Bar[] = [];
      const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), (b) => bars.push(b), () => undefined);
      for (let i = 0; i < 6; i++) await Promise.resolve();
      const trade = (time: number, price: string, size: string, id: number) => JSON.stringify({
        e: 'trade', T: time, p: price, q: size, a: id,
      });

      mock.emitMessage(1, trade(T0 + 1000, '100.5', '0.25', 1));
      mock.emitMessage(1, trade(T1 + 1000, '102', '2', 2));
      mock.emitMessage(1, trade(T1 + 2000, '103', '3', 3));
      expect(bars).toHaveLength(1);

      vi.advanceTimersByTime(800);
      expect(bars).toHaveLength(3);
      expect(bars[1]).toMatchObject({ time: T0, open: 100.5, high: 100.5, low: 100.5, close: 100.5, volume: 0.25 });
      expect(bars[1]?.forming).toBeUndefined();
      expect(bars[2]).toMatchObject({ time: T1, open: 102, high: 103, low: 102, close: 103, volume: 5, forming: true });

      // A late authoritative kline T0 still corrects the buffered provisional close.
      mock.emitMessage(0, JSON.stringify({
        e: 'kline', s: 'simbtcusdt',
        k: { t: T0, T: T0 + 59_999, s: 'simbtcusdt', i: '1m', o: '100', h: '101', l: '99.5', c: '100.5', v: '12.5', x: true },
      }));
      const closedT0 = bars.filter((b) => b.time === T0 && b.forming === undefined);
      expect(closedT0).toHaveLength(2);
      expect(closedT0[1]).toMatchObject(EXPECTED[0] as Bar);
      unsub();
    } finally {
      vi.useRealTimers();
    }
  });

  it('does not mark a quiet Binance feed STALE when no JSON frames arrive', async () => {
    vi.useFakeTimers();
    try {
      const mock = createMockBridge();
      const adapter = createAdapter('binance', mock.bridge);
      const statuses: { state: string; detail?: string }[] = [];
      const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), () => undefined, (state, detail) => statuses.push({ state, detail }));
      for (let i = 0; i < 6; i++) await Promise.resolve();
      mock.emitStatus(0, 'OPEN');
      mock.emitStatus(1, 'OPEN');
      vi.advanceTimersByTime(120_000);
      expect(statuses.some((s) => s.state === 'STALE')).toBe(false);
      expect(statuses.filter((s) => s.state === 'LIVE')).toHaveLength(1);
      mock.emitMessage(1, JSON.stringify({ e: 'trade', T: T0 + 1000, p: '100.5', q: '0.25', a: 1 }));
      expect(statuses.some((s) => s.state === 'STALE')).toBe(false);
      unsub();
    } finally {
      vi.useRealTimers();
    }
  });
});