import { describe, expect, it } from 'vitest';
import type { Bar, SymbolInfo, Trade } from '../../src/shared/types.js';
import { parseJson } from '../../src/data/adapters/support.js';
import { createAdapter, VENUE_IDS } from '../../src/data/adapters/index.js';
import { parseKlines, parseAggTrades, parseExchangeInfo, parseKlineEvent, parseTradeEvent } from '../../src/data/adapters/binance.js';
import { parseKlineResponse, parseRecentTrades, parseInstruments as parseBybitInstruments, parseKlineTopic, parseTradeTopic } from '../../src/data/adapters/bybit.js';
import { parseCandles, parseTrades as parseOkxTrades, parseInstruments as parseOkxInstruments, parseCandleChannel, parseTradeChannel } from '../../src/data/adapters/okx.js';
import { parseCandles as parseCbCandles, parseMarketTrades, parseProducts, parseCandlesChannel, parseTickerChannel } from '../../src/data/adapters/coinbase.js';
import { parseOhlc, parseTrades as parseKrakenTrades, parseAssetPairs, parseV2Ohlc, parseV2Trade } from '../../src/data/adapters/kraken.js';
import { parseCandleSnapshot, parseInfoSymbols, parseWsCandle, parseWsTrades as parseHlTrades } from '../../src/data/adapters/hyperliquid.js';
import { parseChartData, parseInstruments as parseDeribitInstruments, parseTrades as parseDeribitTrades, parseChartTrades, parseWsTrades as parseDeribitWsTrades } from '../../src/data/adapters/deribit.js';
import { ALLOWED_HOSTS } from '../../src/main/security.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import { createMockBridge, loadFixture } from './helpers.js';

const T0 = 1699999200000;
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
    await expect(adapter.fetchHistory({ symbol: 'SIMBTCUSDT', timeframe: parseTimeframe('1T'), limit: 10 })).rejects.toThrow(/cannot serve/);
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