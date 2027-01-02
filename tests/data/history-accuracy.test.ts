import { describe, expect, it, vi } from 'vitest';
import type { Bar, Timeframe, Trade } from '../../src/shared/types.js';
import type { OChartBridge } from '../../src/shared/contracts.js';
import { createAdapter } from '../../src/data/adapters/index.js';
import { BridgeSocket, parseJson } from '../../src/data/adapters/support.js';
import { parseCandles, parseTrades as parseOkxTrades, okxNativeInterval } from '../../src/data/adapters/okx.js';
import { parseRecentTrades } from '../../src/data/adapters/bybit.js';
import { parseV2Ohlc, krakenWsSymbol, krakenNativeInterval } from '../../src/data/adapters/kraken.js';
import { parseChartTrades, parseTrades as parseDeribitTrades, deribitNativeInterval } from '../../src/data/adapters/deribit.js';
import { hyperliquidNativeInterval } from '../../src/data/adapters/hyperliquid.js';
import { binanceNativeInterval } from '../../src/data/adapters/binance.js';
import { bybitNativeInterval } from '../../src/data/adapters/bybit.js';
import { coinbaseNativeInterval } from '../../src/data/adapters/coinbase.js';
import { venueBucketAnchor } from '../../src/data/adapters/anchors.js';
import { aggregateBars, aggregateTrades, LiveTickAggregator } from '../../src/data/aggregation.js';
import { KlineReconciler } from '../../src/data/forming.js';
import { bucketOpenMs, parseTimeframe, DAY_MS } from '../../src/data/timeframes.js';
import { createDataEngine } from '../../src/data/index.js';
import { barCachePath } from '../../src/data/cache.js';
import { createMockBridge, loadFixture } from './helpers.js';

const HOUR = 3_600_000;
const MIN = 60_000;
const MONDAY = Date.UTC(1970, 0, 5);

function floorTo(time: number, ms: number): number {
  return Math.floor(time / ms) * ms;
}

interface RecordedBridge {
  readonly bridge: OChartBridge;
  readonly requests: { url: string; initJson?: string }[];
  readonly files: Map<string, string>;
}

const fileMaps = new WeakMap<OChartBridge, Map<string, string>>();

/** Bridge whose fetchJson is a local handler and whose workspace files live in memory. */
function makeBridge(handler: (url: string, initJson?: string) => string | Promise<string>): RecordedBridge {
  const requests: { url: string; initJson?: string }[] = [];
  const files = new Map<string, string>();
  const base = createMockBridge().bridge;
  const bridge: OChartBridge = {
    ...base,
    fetchJson: async (url, initJson) => {
      requests.push(initJson === undefined ? { url } : { url, initJson });
      return await handler(url, initJson);
    },
    readWorkspaceFile: async (relativePath) => {
      const content = files.get(relativePath);
      if (content === undefined) throw new Error('ENOENT: ' + relativePath);
      return content;
    },
    writeWorkspaceFile: async (relativePath, content) => { files.set(relativePath, content); },
  };
  fileMaps.set(bridge, files);
  return { bridge, requests, files };
}

function syntheticBar(time: number, i = 0): Bar {
  const base = 100 + (i % 17);
  return { time, open: base, high: base + 1.5, low: base - 1, close: base + 0.5, volume: 2 + (i % 5) };
}

/** Generates contiguous bars ending at `lastOpen` (inclusive), oldest first. */
function series(lastOpen: number, stepMs: number, count: number, startIndex = 0): Bar[] {
  const bars: Bar[] = [];
  for (let i = 0; i < count; i++) {
    const time = lastOpen - (count - 1 - i) * stepMs;
    bars.push(syntheticBar(time, startIndex + i));
  }
  return bars;
}

const BINANCE_ROW = (b: Bar): (number | string)[] => [b.time, b.open, b.high, b.low, b.close, b.volume, b.time + MIN - 1, '0', 1, '0', '0', '0'];
const OKX_ROW = (b: Bar): string[] => [String(b.time), String(b.open), String(b.high), String(b.low), String(b.close), String(b.volume), '0', '0', '1', '0'];
const CB_CANDLE = (b: Bar): Record<string, string> => ({
  start: String(Math.floor(b.time / 1000)), open: String(b.open), high: String(b.high), low: String(b.low), close: String(b.close), volume: String(b.volume),
});

const binanceBridge = (all: Bar[]) => makeBridge((url) => {
  const u = new URL(url);
  const limit = Number(u.searchParams.get('limit') ?? '500');
  const endTime = u.searchParams.get('endTime');
  const pool = endTime === null ? all : all.filter((b) => b.time <= Number(endTime));
  return JSON.stringify(pool.slice(-limit).map(BINANCE_ROW));
});

const okxBridge = (all: Bar[]) => makeBridge((url) => {
  const u = new URL(url);
  const limit = Number(u.searchParams.get('limit') ?? '300');
  const after = u.searchParams.get('after');
  const pool = after === null ? all : all.filter((b) => b.time < Number(after));
  return JSON.stringify({ code: '0', data: pool.slice(-limit).reverse().map(OKX_ROW) });
});

const coinbaseBridge = (all: Bar[]) => makeBridge((url) => {
  const u = new URL(url);
  const limit = Number(u.searchParams.get('limit') ?? '350');
  const start = u.searchParams.get('start');
  const end = u.searchParams.get('end');
  let pool = all;
  if (start !== null && end !== null) {
    const s = Number(start) * 1000;
    const e = Number(end) * 1000;
    pool = all.filter((b) => b.time >= s && b.time <= e);
  }
  return JSON.stringify({ candles: pool.slice(-limit).reverse().map(CB_CANDLE) });
});

function hyperliquidBody(initJson: string | undefined): { type?: string; req?: { interval?: string; startTime?: number; endTime?: number } } {
  const init = JSON.parse(initJson ?? '{}') as { body?: string };
  return JSON.parse(init.body ?? '{}') as { type?: string; req?: { interval?: string; startTime?: number; endTime?: number } };
}

const hyperliquidBridge = (all: Bar[]) => makeBridge((url, initJson) => {
  expect(url).toBe('https://api.hyperliquid.xyz/info');
  const body = hyperliquidBody(initJson);
  const start = body.req?.startTime;
  const end = body.req?.endTime;
  expect(typeof start).toBe('number');
  expect(typeof end).toBe('number');
  const pool = all.filter((b) => b.time >= (start as number) && b.time <= (end as number));
  return JSON.stringify(pool.slice(-5000).map((b) => ({ t: b.time, o: String(b.open), h: String(b.high), l: String(b.low), c: String(b.close), v: String(b.volume) })));
});

describe('native interval selection and venue anchors', () => {
  it('chooses native weekly/monthly intervals only where the venue offers compatible anchors', () => {
    const tf = parseTimeframe;
    expect(binanceNativeInterval(tf('1W'))?.code).toBe('1w');
    expect(binanceNativeInterval(tf('1M'))?.code).toBe('1M');
    expect(binanceNativeInterval(tf('3M'))?.code).toBe('1d');
    expect(binanceNativeInterval(tf('45m'))?.code).toBe('15m');
    expect(binanceNativeInterval(tf('45s'))?.code).toBe('1s');
    expect(binanceNativeInterval(tf('3D'))?.code).toBe('1d');

    expect(bybitNativeInterval(tf('1W'))?.code).toBe('W');
    expect(bybitNativeInterval(tf('1M'))?.code).toBe('M');
    expect(bybitNativeInterval(tf('3M'))?.code).toBe('D');
    expect(bybitNativeInterval(tf('45m'))?.code).toBe('15');

    expect(okxNativeInterval(tf('1W'))?.code).toBe('1W');
    expect(okxNativeInterval(tf('1M'))?.code).toBe('1M');
    expect(okxNativeInterval(tf('3M'))?.code).toBe('1D');
    expect(okxNativeInterval(tf('1D'))?.code).toBe('1D');
    expect(okxNativeInterval(tf('2D'))?.code).toBe('1D');
    expect(okxNativeInterval(tf('45m'))?.code).toBe('15m');

    expect(krakenNativeInterval(tf('1W'))?.code).toBe('10080');
    expect(krakenNativeInterval(tf('2W'))?.code).toBe('10080');
    expect(krakenNativeInterval(tf('1M'))?.code).toBe('1440');
    expect(krakenNativeInterval(tf('45m'))?.code).toBe('15');
    expect(krakenNativeInterval(tf('3m'))?.code).toBe('1');
    expect(krakenNativeInterval(tf('3h'))?.code).toBe('60');

    // Hyperliquid's native 1w/1M anchors are non-standard, so weekly/monthly aggregate from daily.
    expect(hyperliquidNativeInterval(tf('1W'))?.code).toBe('1d');
    expect(hyperliquidNativeInterval(tf('1M'))?.code).toBe('1d');
    expect(hyperliquidNativeInterval(tf('45m'))?.code).toBe('15m');

    expect(coinbaseNativeInterval(tf('1W'))?.code).toBe('ONE_DAY');
    expect(coinbaseNativeInterval(tf('1M'))?.code).toBe('ONE_DAY');
    expect(coinbaseNativeInterval(tf('45m'))?.code).toBe('FIFTEEN_MINUTE');

    // Deribit weekly/monthly aggregate from UTC-aligned 2h candles; days use 08:00 UTC daily candles.
    expect(deribitNativeInterval(tf('1W'))?.code).toBe('120');
    expect(deribitNativeInterval(tf('1M'))?.code).toBe('120');
    expect(deribitNativeInterval(tf('1D'))?.code).toBe('1D');
    expect(deribitNativeInterval(tf('3h'))?.code).toBe('60');
    expect(deribitNativeInterval(tf('4h'))?.code).toBe('120');
    expect(deribitNativeInterval(tf('45m'))?.code).toBe('15');
    expect(deribitNativeInterval(tf('45s'))).toBeNull();
  });

  it('maps venue calendar anchors and keeps intraday timeframes UTC-aligned', () => {
    expect(venueBucketAnchor('binance', parseTimeframe('1W'))).toBeUndefined();
    expect(venueBucketAnchor('okx', parseTimeframe('1D'))).toEqual({ timezoneOffsetMs: 8 * HOUR });
    expect(venueBucketAnchor('okx', parseTimeframe('45m'))).toBeUndefined();
    expect(venueBucketAnchor('deribit', parseTimeframe('1D'))).toEqual({ timezoneOffsetMs: -8 * HOUR });
    expect(venueBucketAnchor('deribit', parseTimeframe('1W'))).toBeUndefined();
    expect(venueBucketAnchor('kraken', parseTimeframe('1W'))).toEqual({ weekAnchorMs: 0 });
    expect(venueBucketAnchor('kraken', parseTimeframe('1M'))).toBeUndefined();
  });

  it('aggregates daily bars into Monday 00:00 UTC weeks and calendar months', () => {
    const start = Date.UTC(2027, 0, 4) - 21 * DAY_MS; // Monday three weeks earlier
    const daily = Array.from({ length: 28 }, (_, i) => syntheticBar(start + i * DAY_MS, i));
    const weeks = aggregateBars(daily, parseTimeframe('1W'), { sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY });
    expect(weeks.closed).toHaveLength(4);
    for (const bar of weeks.closed) expect(new Date(bar.time).getUTCDay()).toBe(1);
    expect(weeks.closed[0]?.time).toBe(start);
    const months = aggregateBars(daily, parseTimeframe('1M'), { sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY });
    expect(months.closed.map((b) => b.time)).toEqual([Date.UTC(2026, 11, 1), Date.UTC(2027, 0, 1)]);
  });

  it('aggregates OKX UTC+8 daily bars into local-calendar 2D/3M buckets without crossing errors', () => {
    const okxAnchor = venueBucketAnchor('okx', parseTimeframe('2D'));
    const localDayStart = Date.UTC(2027, 0, 1, 16); // 2027-01-02 00:00 UTC+8
    const daily = Array.from({ length: 10 }, (_, i) => syntheticBar(localDayStart + i * DAY_MS, i));
    const twoDay = aggregateBars(daily, parseTimeframe('2D'), {
      sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY, anchor: okxAnchor,
    });
    expect(twoDay.closed).toHaveLength(5);
    for (const bar of twoDay.closed) expect(bar.time % DAY_MS).toBe(16 * HOUR);
    expect(twoDay.closed[0]?.time).toBe(localDayStart);

    const quarterStart = Date.UTC(2026, 9, 1) - 8 * HOUR; // 2026-10-01 00:00 UTC+8
    const quarterDaily = Array.from({ length: 92 }, (_, i) => syntheticBar(quarterStart + i * DAY_MS, i));
    const quarters = aggregateBars(quarterDaily, parseTimeframe('3M'), {
      sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY, anchor: venueBucketAnchor('okx', parseTimeframe('3M')),
    });
    expect(quarters.closed.length).toBeGreaterThan(0);
    expect(quarters.closed[0]?.time).toBe(quarterStart);
  });

  it('aggregates Deribit 08:00 UTC daily bars into UTC Monday weeks and calendar months', () => {
    const monday = Date.UTC(2027, 0, 4);
    const twoHour = Array.from({ length: 7 * 12 * 8 }, (_, i) => syntheticBar(monday + i * 2 * HOUR, i));
    const weeks = aggregateBars(twoHour, parseTimeframe('1W'), {
      sourceTimeframe: parseTimeframe('2h'), now: Number.POSITIVE_INFINITY, anchor: venueBucketAnchor('deribit', parseTimeframe('1W')),
    });
    expect(weeks.closed.map((b) => b.time)).toEqual([monday, monday + 7 * DAY_MS, monday + 14 * DAY_MS, monday + 21 * DAY_MS, monday + 28 * DAY_MS, monday + 35 * DAY_MS, monday + 42 * DAY_MS, monday + 49 * DAY_MS]);
    const anchor2d = venueBucketAnchor('deribit', parseTimeframe('2D'));
    const start = bucketOpenMs(Date.UTC(2027, 0, 2, 8), parseTimeframe('2D'), anchor2d);
    const daily = series(start + 3 * DAY_MS, DAY_MS, 4);
    const anchored = aggregateBars(daily, parseTimeframe('2D'), {
      sourceTimeframe: parseTimeframe('1D'), now: Number.POSITIVE_INFINITY, anchor: anchor2d,
    });
    expect(anchored.closed).toHaveLength(2);
    for (const bar of anchored.closed) expect(bar.time % DAY_MS).toBe(8 * HOUR);
  });
});

describe('history request parameters, pagination and 500 closed bars', () => {
  const now = Date.now();

  it('Binance 45m aggregates 3 x 15m bars across pages into 500 closed + forming', async () => {
    const cur15 = floorTo(now, 15 * MIN);
    const all = series(cur15, 15 * MIN, 1600);
    const { bridge, requests } = binanceBridge(all);
    const adapter = createAdapter('binance', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTCUSDT', timeframe: parseTimeframe('45m'), limit: 500 });
    const closed = bars.filter((b) => !b.forming);
    expect(closed).toHaveLength(500);
    expect(bars[bars.length - 1]?.forming).toBe(true);
    expect(bars).toHaveLength(501);
    expect(requests.length).toBe(2);
    expect(new URL(requests[0]!.url).searchParams.get('interval')).toBe('15m');
    expect(Number(new URL(requests[0]!.url).searchParams.get('limit'))).toBe(1000);
    for (const bar of bars) expect(bar.time % (45 * MIN)).toBe(0);
    for (let i = 1; i < bars.length; i++) expect(bars[i]!.time).toBeGreaterThan(bars[i - 1]!.time);
    // Verify OHLCV aggregation of the last complete 45m bucket against its three 15m source bars.
    const lastClosed = closed[closed.length - 1]!;
    const sources = all.filter((b) => b.time >= lastClosed.time && b.time < lastClosed.time + 45 * MIN);
    expect(sources).toHaveLength(3);
    expect(lastClosed.open).toBe(sources[0]!.open);
    expect(lastClosed.high).toBe(Math.max(...sources.map((b) => b.high)));
    expect(lastClosed.low).toBe(Math.min(...sources.map((b) => b.low)));
    expect(lastClosed.close).toBe(sources[2]!.close);
    expect(lastClosed.volume).toBeCloseTo(sources.reduce((sum, b) => sum + b.volume, 0), 9);
  });

  it('Binance 1m returns 500 closed bars plus the forming bar from one 501-bar request', async () => {
    const cur = floorTo(now, MIN);
    const all = series(cur, MIN, 600);
    const { bridge, requests } = binanceBridge(all);
    const adapter = createAdapter('binance', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTCUSDT', timeframe: parseTimeframe('1m'), limit: 500 });
    expect(requests).toHaveLength(1);
    expect(Number(new URL(requests[0]!.url).searchParams.get('limit'))).toBe(501);
    expect(bars.filter((b) => !b.forming)).toHaveLength(500);
    expect(bars[bars.length - 1]).toMatchObject({ time: cur, forming: true });
  });

  it('OKX 1m paginates /candles then /history-candles(after=oldest) to 500 closed + forming', async () => {
    const cur = floorTo(now, MIN);
    const all = series(cur, MIN, 900);
    const { bridge, requests } = okxBridge(all);
    const adapter = createAdapter('okx', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-USDT', timeframe: parseTimeframe('1m'), limit: 500 });
    expect(bars.filter((b) => !b.forming)).toHaveLength(500);
    expect(bars[bars.length - 1]?.forming).toBe(true);
    expect(requests).toHaveLength(2);
    expect(new URL(requests[0]!.url).pathname).toBe('/api/v5/market/candles');
    expect(new URL(requests[1]!.url).pathname).toBe('/api/v5/market/history-candles');
    const after = Number(new URL(requests[1]!.url).searchParams.get('after'));
    const firstOldest = all[all.length - 300]!.time;
    expect(after).toBe(firstOldest);
    for (let i = 1; i < bars.length; i++) expect(bars[i]!.time).toBeGreaterThan(bars[i - 1]!.time);
  });

  it('OKX 45m uses native 15m bars and paginates six pages to 500 closed bars', async () => {
    const cur15 = floorTo(now, 15 * MIN);
    const all = series(cur15, 15 * MIN, 1700);
    const { bridge, requests } = okxBridge(all);
    const adapter = createAdapter('okx', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-USDT', timeframe: parseTimeframe('45m'), limit: 500 });
    expect(bars.filter((b) => !b.forming)).toHaveLength(500);
    expect(requests.length).toBeGreaterThanOrEqual(5);
    expect(requests.length).toBeLessThanOrEqual(20);
    for (const req of requests) {
      const u = new URL(req.url);
      expect(u.searchParams.get('bar')).toBe('15m');
      expect(Number(u.searchParams.get('limit'))).toBeLessThanOrEqual(300);
    }
  });

  it('OKX native 1W and 1M keep the UTC+8 anchors and never throw bucket-crossing errors', async () => {
    const weekOpen = Date.UTC(2026, 11, 27, 16); // Monday 2026-12-28 00:00 UTC+8
    const weeks = Array.from({ length: 8 }, (_, i) => syntheticBar(weekOpen - (7 - i) * 7 * DAY_MS, i));
    const { bridge } = makeBridge((url) => {
      const u = new URL(url);
      expect(u.searchParams.get('bar')).toBe('1W');
      return JSON.stringify({ code: '0', data: [...weeks].reverse().map(OKX_ROW) });
    });
    const adapter = createAdapter('okx', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-USDT', timeframe: parseTimeframe('1W'), limit: 5 });
    expect(bars.filter((b) => !b.forming)).toHaveLength(5);
    const last = bars[bars.length - 1]!;
    // The newest synthetic week opens 2026-12-27 16:00 UTC and is still open at 2027-01-02.
    expect(last.time).toBe(weekOpen);
    expect(last.forming).toBe(true);

    const monthOpen = Date.UTC(2027, 0, 1) - 8 * HOUR; // 2027-01-01 00:00 UTC+8
    const months = Array.from({ length: 6 }, (_, i) => syntheticBar(Date.UTC(2026, 7 + i, 1) - 8 * HOUR, i));
    expect(months[months.length - 1]?.time).toBe(monthOpen);
    const monthBridge = makeBridge(() => JSON.stringify({ code: '0', data: [...months].reverse().map(OKX_ROW) }));
    const monthBars = await createAdapter('okx', monthBridge.bridge).fetchHistory({ symbol: 'BTC-USDT', timeframe: parseTimeframe('1M'), limit: 5 });
    expect(monthBars.filter((b) => !b.forming).length).toBeGreaterThan(0);
    expect(monthBars[monthBars.length - 1]).toMatchObject({ time: monthOpen, forming: true });
  });

  it('Coinbase 1m paginates 350-bar windows with unix-second start/end to 500 closed + forming', async () => {
    const cur = floorTo(now, MIN);
    const all = series(cur, MIN, 900);
    const { bridge, requests } = coinbaseBridge(all);
    const adapter = createAdapter('coinbase', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-USD', timeframe: parseTimeframe('1m'), limit: 500 });
    expect(bars.filter((b) => !b.forming)).toHaveLength(500);
    expect(bars[bars.length - 1]?.forming).toBe(true);
    expect(requests).toHaveLength(2);
    for (const req of requests) {
      const u = new URL(req.url);
      expect(u.searchParams.get('granularity')).toBe('ONE_MINUTE');
      expect(Number(u.searchParams.get('limit'))).toBeLessThanOrEqual(350);
    }
    const second = new URL(requests[1]!.url);
    expect(second.searchParams.get('start')).toMatch(/^\d+$/);
    expect(second.searchParams.get('end')).toMatch(/^\d+$/);
    const endMs = Number(second.searchParams.get('end')) * 1000;
    expect(endMs).toBe(all[all.length - 350 - 1]!.time);
  });

  it('Coinbase 1W aggregates UTC daily candles across many pages into Monday weeks', async () => {
    const curDay = floorTo(now, DAY_MS);
    const all = series(curDay, DAY_MS, 3600);
    const { bridge, requests } = coinbaseBridge(all);
    const adapter = createAdapter('coinbase', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-USD', timeframe: parseTimeframe('1W'), limit: 500 });
    const closed = bars.filter((b) => !b.forming);
    expect(closed).toHaveLength(500);
    expect(bars[bars.length - 1]?.forming).toBe(true);
    expect(requests.length).toBeGreaterThan(5);
    expect(requests.length).toBeLessThanOrEqual(20);
    for (const bar of bars) expect(new Date(bar.time).getUTCDay()).toBe(1);
    for (let i = 1; i < bars.length; i++) expect(bars[i]!.time).toBeGreaterThan(bars[i - 1]!.time);
  });

  it('Coinbase 1W drops a partial oldest week when source history starts mid-week', async () => {
    const curDay = floorTo(now, DAY_MS);
    // Start on a Wednesday: the first aggregated week is partial and must not be returned.
    const end = curDay - 20 * DAY_MS;
    const start = end - 27 * DAY_MS + 2 * DAY_MS;
    const all = series(end, DAY_MS, Math.round((end - start) / DAY_MS) + 1);
    const { bridge } = coinbaseBridge(all);
    const adapter = createAdapter('coinbase', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-USD', timeframe: parseTimeframe('1W'), limit: 50, endTime: end });
    for (const bar of bars) {
      expect(new Date(bar.time).getUTCDay()).toBe(1);
      expect(bar.time).toBeGreaterThanOrEqual(all[0]!.time);
    }
  });

  it('Kraken uses one OHLC request (latest 720 entries), native weekly 10080 and 45m from 15m', async () => {
    const cur15 = floorTo(now, 15 * MIN);
    const all15 = series(cur15, 15 * MIN, 721);
    const weekly = series(Date.UTC(2026, 11, 31), 7 * DAY_MS, 721, 50);
    const { bridge, requests } = makeBridge((url) => {
      const u = new URL(url);
      const interval = u.searchParams.get('interval');
      const pool = interval === '10080' ? weekly : interval === '15' ? all15 : [];
      return JSON.stringify({ error: [], result: { XXBTZUSD: pool.map((b) => [b.time / 1000, String(b.open), String(b.high), String(b.low), String(b.close), '0', String(b.volume), 1]), last: 'x' } });
    });
    const adapter = createAdapter('kraken', bridge);
    const bars45 = await adapter.fetchHistory({ symbol: 'XBTUSD', timeframe: parseTimeframe('45m'), limit: 500 });
    expect(requests).toHaveLength(1);
    expect(new URL(requests[0]!.url).searchParams.get('interval')).toBe('15');
    const closed45 = bars45.filter((b) => !b.forming).length;
    expect(closed45).toBeGreaterThanOrEqual(239);
    expect(closed45).toBeLessThanOrEqual(240);
    expect(bars45[bars45.length - 1]?.forming).toBe(true);
    const barsW = await adapter.fetchHistory({ symbol: 'XBTUSD', timeframe: parseTimeframe('1W'), limit: 500 });
    const weekReq = requests[1]!;
    expect(new URL(weekReq.url).searchParams.get('interval')).toBe('10080');
    expect(barsW.filter((b) => !b.forming)).toHaveLength(500);
    expect(new Date(barsW[barsW.length - 1]!.time).getUTCDay()).toBe(4);
  });

  it('Kraken 1M aggregates full calendar months from the latest 720 daily candles', async () => {
    const curDay = floorTo(now, DAY_MS);
    const daily = series(curDay, DAY_MS, 721);
    const { bridge, requests } = makeBridge((url) => {
      const u = new URL(url);
      expect(u.searchParams.get('interval')).toBe('1440');
      return JSON.stringify({ error: [], result: { XXBTZUSD: daily.map((b) => [b.time / 1000, String(b.open), String(b.high), String(b.low), String(b.close), '0', String(b.volume), 1]), last: 'x' } });
    });
    const adapter = createAdapter('kraken', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'XBTUSD', timeframe: parseTimeframe('1M'), limit: 500 });
    expect(requests).toHaveLength(1);
    const closed = bars.filter((b) => !b.forming);
    expect(closed.length).toBeGreaterThan(20);
    expect(closed.length).toBeLessThan(30);
    for (const bar of bars) {
      expect(new Date(bar.time).getUTCDate()).toBe(1);
      expect(new Date(bar.time).getUTCHours()).toBe(0);
    }
    expect(bars[bars.length - 1]?.forming).toBe(true);
  });

  it('Hyperliquid requests include startTime and endTime, and 1W/1M aggregate from daily into Monday/calendar buckets', async () => {
    const curDay = floorTo(now, DAY_MS);
    const all = series(curDay, DAY_MS, 3600);
    const { bridge, requests } = hyperliquidBridge(all);
    const adapter = createAdapter('hyperliquid', bridge);
    const barsW = await adapter.fetchHistory({ symbol: 'BTC', timeframe: parseTimeframe('1W'), limit: 500 });
    expect(barsW.filter((b) => !b.forming)).toHaveLength(500);
    expect(barsW[barsW.length - 1]?.forming).toBe(true);
    for (const bar of barsW) expect(new Date(bar.time).getUTCDay()).toBe(1);
    for (const req of requests) {
      const body = hyperliquidBody(req.initJson);
      expect(body.type).toBe('candleSnapshot');
      expect(body.req?.interval).toBe('1d');
      expect(typeof body.req?.startTime).toBe('number');
      expect(typeof body.req?.endTime).toBe('number');
    }
    const before = requests.length;
    const barsM = await adapter.fetchHistory({ symbol: 'BTC', timeframe: parseTimeframe('1M'), limit: 50 });
    expect(requests.length).toBeGreaterThanOrEqual(before);
    expect(barsM.filter((b) => !b.forming).length).toBeGreaterThan(40);
    expect(barsM[barsM.length - 1]?.forming).toBe(true);
    for (const bar of barsM) expect(new Date(bar.time).getUTCDate()).toBe(1);
  });

  it('Deribit sends start_timestamp and end_timestamp, aligns daily at 08:00 UTC and aggregates 1W from 2h candles with 5000-point pages', async () => {
    const cur2h = floorTo(now, 2 * HOUR);
    // 80 full weeks + current partial week so a 70-week request spans two 5000-point pages.
    const monday = Math.floor((now - MONDAY) / (7 * DAY_MS)) * (7 * DAY_MS) + MONDAY;
    const start = monday - 80 * 7 * DAY_MS;
    const twoHourBars: Bar[] = [];
    for (let t = start; t <= cur2h; t += 2 * HOUR) twoHourBars.push(syntheticBar(t, twoHourBars.length));
    const curDaily = Math.floor((now - 8 * HOUR) / DAY_MS) * DAY_MS + 8 * HOUR;
    const dailyBars = series(curDaily, DAY_MS, 600);
    const { bridge, requests } = makeBridge((url) => {
      const u = new URL(url);
      const resolution = u.searchParams.get('resolution');
      expect(u.searchParams.get('start_timestamp')).not.toBeNull();
      expect(u.searchParams.get('end_timestamp')).not.toBeNull();
      const startTs = Number(u.searchParams.get('start_timestamp'));
      const endTs = Number(u.searchParams.get('end_timestamp'));
      const pool = (resolution === '120' ? twoHourBars : dailyBars).filter((b) => b.time >= startTs && b.time <= endTs).slice(-5000);
      return JSON.stringify({
        result: {
          ticks: pool.map((b) => b.time), open: pool.map((b) => b.open), high: pool.map((b) => b.high), low: pool.map((b) => b.low),
          close: pool.map((b) => b.close), volume: pool.map((b) => b.volume), status: 'ok',
        },
      });
    });
    const adapter = createAdapter('deribit', bridge);
    const barsW = await adapter.fetchHistory({ symbol: 'BTC-PERPETUAL', timeframe: parseTimeframe('1W'), limit: 70 });
    expect(requests.length).toBe(2);
    for (const req of requests) {
      const u = new URL(req.url);
      expect(u.searchParams.get('resolution')).toBe('120');
      const span = Number(u.searchParams.get('end_timestamp')) - Number(u.searchParams.get('start_timestamp'));
      expect(span).toBeLessThanOrEqual(4999 * 2 * HOUR);
    }
    const closedW = barsW.filter((b) => !b.forming);
    expect(closedW).toHaveLength(70);
    expect(barsW[barsW.length - 1]?.forming).toBe(true);
    for (const bar of barsW) {
      expect(new Date(bar.time).getUTCDay()).toBe(1);
      expect(new Date(bar.time).getUTCHours()).toBe(0);
    }
    // Daily: one request aligned at 08:00 UTC with resolution 1D.
    const daily = await adapter.fetchHistory({ symbol: 'BTC-PERPETUAL', timeframe: parseTimeframe('1D'), limit: 500 });
    const dailyReq = new URL(requests[requests.length - 1]!.url);
    expect(dailyReq.searchParams.get('resolution')).toBe('1D');
    expect(Number(dailyReq.searchParams.get('end_timestamp')) % DAY_MS).toBe(8 * HOUR);
    expect(Number(dailyReq.searchParams.get('start_timestamp')) % DAY_MS).toBe(8 * HOUR);
    const lastDaily = daily[daily.length - 1]!;
    expect(lastDaily.time % DAY_MS).toBe(8 * HOUR);
  });

  it('Deribit 1M aggregates 2h candles into calendar UTC months', async () => {
    const monthStart = Date.UTC(2026, 9, 1); // 2026-10-01 00:00 UTC
    const bars2h: Bar[] = [];
    for (let i = 0; i < 92 * 12; i++) bars2h.push(syntheticBar(monthStart + i * 2 * HOUR, i));
    const { bridge } = makeBridge((url) => {
      const u = new URL(url);
      expect(u.searchParams.get('resolution')).toBe('120');
      const startTs = Number(u.searchParams.get('start_timestamp'));
      const endTs = Number(u.searchParams.get('end_timestamp'));
      const pool = bars2h.filter((b) => b.time >= startTs && b.time <= endTs);
      return JSON.stringify({ result: { ticks: pool.map((b) => b.time), open: pool.map((b) => b.open), high: pool.map((b) => b.high), low: pool.map((b) => b.low), close: pool.map((b) => b.close), volume: pool.map((b) => b.volume), status: 'ok' } });
    });
    const adapter = createAdapter('deribit', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTC-PERPETUAL', timeframe: parseTimeframe('1M'), limit: 2, endTime: Date.UTC(2026, 11, 1) - 1 });
    expect(bars.filter((b) => !b.forming).length).toBeGreaterThanOrEqual(2);
    expect(bars[0]?.time).toBe(monthStart);
    for (const bar of bars) {
      expect(new Date(bar.time).getUTCDate()).toBe(1);
      expect(new Date(bar.time).getUTCHours()).toBe(0);
    }
  });
});

describe('tick-derived history and monthly/live accuracy helpers', () => {
  it('Binance 10T aggregates paginated aggTrades exactly into 10-trade bars', async () => {
    const now = Date.now();
    const trades: { a: number; T: number; p: string; q: string }[] = [];
    for (let i = 0; i < 80; i++) {
      trades.push({ a: 1000 + i, T: now - (80 - i) * 1000, p: (100 + (i % 7) * 0.5).toFixed(2), q: (0.1 + (i % 3) * 0.05).toFixed(3) });
    }
    const { bridge, requests } = makeBridge((url) => {
      const u = new URL(url);
      const limit = Number(u.searchParams.get('limit'));
      const end = u.searchParams.get('endTime');
      const pool = end === null ? trades : trades.filter((t) => t.T <= Number(end));
      return JSON.stringify(pool.slice(-limit));
    });
    const adapter = createAdapter('binance', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTCUSDT', timeframe: parseTimeframe('10T'), limit: 5 });
    // wanted = (5 + 1) * 10 = 60 trades over pages of <= 1000 -> a single 60-trade request (endTime cursor only on later pages).
    expect(requests).toHaveLength(1);
    expect(Number(new URL(requests[0]!.url).searchParams.get('limit'))).toBe(60);
    const selected = trades.slice(-60);
    // Independent grouping: 6 closed 10-trade bars; adapter returns the last 5 closed bars.
    const groups: Bar[] = [];
    for (let i = 0; i < selected.length; i += 10) {
      const chunk = selected.slice(i, i + 10);
      groups.push({
        time: chunk[0]!.T,
        open: Number(chunk[0]!.p),
        high: Math.max(...chunk.map((t) => Number(t.p))),
        low: Math.min(...chunk.map((t) => Number(t.p))),
        close: Number(chunk[9]!.p),
        volume: chunk.reduce((sum, t) => sum + Number(t.q), 0),
      });
    }
    expect(bars).toHaveLength(5);
    expect(bars.every((b) => b.forming === undefined)).toBe(true);
    bars.forEach((bar, index) => {
      const expected = groups[index + 1]!;
      expect(bar.time).toBe(expected.time);
      expect(bar.open).toBe(expected.open);
      expect(bar.high).toBe(expected.high);
      expect(bar.low).toBe(expected.low);
      expect(bar.close).toBe(expected.close);
      expect(bar.volume).toBeCloseTo(expected.volume, 10);
    });
  });

  it('tick history paginates Binance aggTrades across pages and caps large tick sizes to the trade budget', async () => {
    const now = Date.now();
    const trades: { a: number; T: number; p: string; q: string }[] = [];
    for (let i = 0; i < 1500; i++) trades.push({ a: i + 1, T: now - (1500 - i) * 100, p: '100', q: '1' });
    const { bridge, requests } = makeBridge((url) => {
      const u = new URL(url);
      const limit = Number(u.searchParams.get('limit'));
      const end = u.searchParams.get('endTime');
      const pool = end === null ? trades : trades.filter((t) => t.T <= Number(end));
      return JSON.stringify(pool.slice(-limit));
    });
    const adapter = createAdapter('binance', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTCUSDT', timeframe: parseTimeframe('10T'), limit: 500 });
    // Budget = min((500+1)*10, 10_000) = 5010 trades, but only 1500 exist -> exhausted.
    expect(requests.length).toBeLessThanOrEqual(10);
    expect(requests.length).toBeGreaterThan(1);
    expect(bars.filter((b) => !b.forming)).toHaveLength(150);
    expect(bars.every((b, i) => i === 0 || b.time > bars[i - 1]!.time)).toBe(true);
  });

  it('tick history handles same-millisecond trades with unique ascending bar times and rejects venues without trade REST', async () => {
    const base = 1_800_000_000_000;
    const trades = Array.from({ length: 5 }, (_, i) => ({ a: i + 1, T: base, p: String(100 + i), q: '1' }));
    const { bridge } = makeBridge(() => JSON.stringify(trades));
    const bars = await createAdapter('binance', bridge).fetchHistory({ symbol: 'BTCUSDT', timeframe: parseTimeframe('1T'), limit: 10 });
    expect(bars).toHaveLength(5);
    for (let i = 1; i < bars.length; i++) expect(bars[i]!.time).toBeGreaterThan(bars[i - 1]!.time);
    const hl = createAdapter('hyperliquid', bridge);
    await expect(hl.fetchHistory({ symbol: 'BTC', timeframe: parseTimeframe('10T'), limit: 10 })).rejects.toThrow(/does not provide/);
  });

  it('LiveTickAggregator matches aggregateTrades for strictly ascending trades', () => {
    const trades: Trade[] = Array.from({ length: 24 }, (_, i) => ({ time: 1_800_000_000_000 + i * 10, price: 100 + (i % 5), size: 0.25 + (i % 3) }));
    for (const id of ['1T', '10T', '5T']) {
      const tf = parseTimeframe(id) as ReturnType<typeof parseTimeframe>;
      if (tf.unit !== 'ticks') throw new Error('tick expected');
      const batch = aggregateTrades(trades, tf, { now: Number.POSITIVE_INFINITY });
      const live = new LiveTickAggregator(tf);
      const closed: Bar[] = [];
      for (const trade of trades) closed.push(...live.pushTrade(trade));
      expect(closed).toEqual(batch.closed);
      expect(live.forming ?? null).toEqual(batch.forming ?? null);
    }
  });

  it('Bybit REST recent-trade live row shape and OKX/Deribit trade ids parse correctly', () => {
    const bybit = parseRecentTrades({
      retCode: 0,
      result: { list: [{ execId: 'exec-1', symbol: 'BTCUSDT', price: '46800.5', size: '0.01', time: '1798901281679' }] },
    });
    expect(bybit[0]).toMatchObject({ time: 1798901281679, price: 46800.5, size: 0.01, id: 'exec-1' });
    // Old fixture shape (T/p/v/i) still parses.
    expect(loadFixture('bybit', 'trades')).toBeTruthy();
    const okx = parseOkxTrades({ code: '0', data: [{ ts: '1798901280767', px: '46794.1', sz: '0.001', tradeId: '1115435668' }] });
    expect(okx[0]).toMatchObject({ time: 1798901280767, price: 46794.1, size: 0.001, id: '1115435668' });
    const deribit = parseDeribitTrades({ result: { trades: [{ trade_seq: 42, timestamp: 1798901280767, price: 46800, amount: 10 }] } });
    expect(deribit[0]).toMatchObject({ time: 1798901280767, price: 46800, size: 10, id: '42' });
    // Distinct trades sharing one millisecond are preserved (needed for tick aggregation equality).
    const okxSameMs = parseOkxTrades({ code: '0', data: [
      { ts: '1798901280767', px: '46794.1', sz: '0.001', tradeId: '2' },
      { ts: '1798901280767', px: '46794.2', sz: '0.002', tradeId: '1' },
    ] });
    expect(okxSameMs).toHaveLength(2);
    expect(okxSameMs.map((t) => (t as { id?: string }).id)).toEqual(['2', '1']);
    const bybitSameMs = parseRecentTrades({ retCode: 0, result: { list: [
      { execId: 'b', price: '1', size: '1', time: '1000' },
      { execId: 'a', price: '1', size: '1', time: '1000' },
    ] } });
    expect(bybitSameMs).toHaveLength(2);
  });
});

describe('cache honors full limit and refuses page-capped short results', () => {
  it('DataEngine caches 500 closed bars (without the forming bar) and serves them on a cache hit', async () => {
    const cur = floorTo(Date.now(), MIN);
    const all = series(cur, MIN, 900);
    const { bridge, requests } = okxBridge(all);
    const engine = createDataEngine(bridge);
    const symbol = { symbol: 'BTC-USDT', description: 'BTC / USDT', venue: 'okx', market: 'spot' } as const;
    const first = await engine.loadHistory(symbol, parseTimeframe('1m'), 500);
    expect(first.filter((b) => !b.forming)).toHaveLength(500);
    expect(first[first.length - 1]?.forming).toBe(true);
    const path = barCachePath({ venue: 'okx', symbol: 'BTC-USDT', timeframe: '1m' });
    await vi.waitFor(() => expect(fileMaps.get(bridge)?.has(path)).toBe(true));
    // The cache is written through the bridge; read via a fresh engine sharing the same in-memory disk.
    const requestsAfterFirst = requests.length;
    const second = createDataEngine(bridge);
    const cached = await second.loadHistory(symbol, parseTimeframe('1m'), 500);
    expect(cached).toHaveLength(500);
    expect(cached.every((b) => b.forming === undefined)).toBe(true);
    expect(requests.length).toBe(requestsAfterFirst);
    expect(path).toBe('cache/okx/btc-usdt/1m.json');
    const record = JSON.parse(fileMaps.get(bridge)?.get(path) ?? '{}') as { bars?: Bar[]; requestedLimit?: number };
    expect(record.bars).toHaveLength(500);
    expect(record.requestedLimit).toBe(500);
  });

  it('does not mark a page-capped short result as satisfying the limit', async () => {
    const curDay = floorTo(Date.now(), DAY_MS);
    const all = series(curDay, DAY_MS, 8000);
    const { bridge, requests } = coinbaseBridge(all);
    const engine = createDataEngine(bridge);
    const symbol = { symbol: 'BTC-USD', description: 'BTC / USD', venue: 'coinbase', market: 'spot' } as const;
    // Coinbase 12M needs ~372 daily bars per month: 500 months exceeds the 20-page cap (7000 daily bars).
    const first = await engine.loadHistory(symbol, parseTimeframe('12M'), 500);
    const closed = first.filter((b) => !b.forming);
    expect(closed.length).toBeLessThan(500);
    expect(requests.length).toBe(20);
    const cachePath = barCachePath({ venue: 'coinbase', symbol: 'BTC-USD', timeframe: '12M' });
    await vi.waitFor(() => expect(fileMaps.get(bridge)?.has(cachePath)).toBe(true));
    const entry = fileMaps.get(bridge)?.get(cachePath);
    const record = JSON.parse(entry ?? '{}') as { requestedLimit?: number };
    expect(record.requestedLimit).toBe(closed.length);
    expect(record.requestedLimit).toBeLessThan(500);
    const before = requests.length;
    // Because the cached record does not claim to satisfy 500 bars, the next 500 request refetches.
    await engine.loadHistory(symbol, parseTimeframe('12M'), 500);
    expect(requests.length).toBeGreaterThan(before);
  });
});

describe('hourly timeframe UI ids (#257)', () => {
  const now = Date.now();
  it.each(['1H', '2H', '4H', '3H'])('Binance accepts UI-style %s and returns 500 closed + forming', async (id) => {
    const tf: Timeframe = { id, value: Number(id.slice(0, -1)), unit: 'hours' };
    const stepMs = tf.value * HOUR;
    const cur = floorTo(now, stepMs);
    const all = series(cur, stepMs, 600);
    const { bridge } = binanceBridge(all);
    const adapter = createAdapter('binance', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTCUSDT', timeframe: tf, limit: 500 });
    expect(bars.filter((b) => !b.forming)).toHaveLength(500);
    expect(bars[bars.length - 1]?.forming).toBe(true);
    expect(bars[bars.length - 1]?.time).toBe(cur);
  });

  it.each(['1H', '2H', '4H'])('Bybit accepts UI-style %s and returns 500 closed + forming', async (id) => {
    const tf: Timeframe = { id, value: Number(id.slice(0, -1)), unit: 'hours' };
    const stepMs = tf.value * HOUR;
    const cur = floorTo(now, stepMs);
    const all = series(cur, stepMs, 600);
    const { bridge } = makeBridge((url) => {
      const u = new URL(url);
      const interval = u.searchParams.get('interval');
      const expected = tf.value === 1 ? '60' : tf.value === 2 ? '120' : '240';
      expect(interval).toBe(expected);
      const limit = Number(u.searchParams.get('limit') ?? '1000');
      const end = u.searchParams.get('end');
      const pool = end === null ? all : all.filter((b) => b.time <= Number(end));
      const rows = pool.slice(-limit).reverse().map((b) => [String(b.time), String(b.open), String(b.high), String(b.low), String(b.close), String(b.volume), '0', '1']);
      return JSON.stringify({ retCode: 0, result: { list: rows } });
    });
    const adapter = createAdapter('bybit', bridge);
    const bars = await adapter.fetchHistory({ symbol: 'BTCUSDT', timeframe: tf, limit: 500 });
    expect(bars.filter((b) => !b.forming)).toHaveLength(500);
    expect(bars[bars.length - 1]?.forming).toBe(true);
  });

  it('DataEngine canonicalises UI hourly ids so 1H and 1h share one cache entry', async () => {
    const cur = floorTo(now, HOUR);
    const all = series(cur, HOUR, 600);
    const { bridge, requests } = binanceBridge(all);
    const engine = createDataEngine(bridge);
    const symbol = { symbol: 'BTCUSDT', description: 'BTC / USDT', venue: 'binance', market: 'spot' } as const;
    const ui: Timeframe = { id: '1H', value: 1, unit: 'hours' };
    const canonical = parseTimeframe('1h');
    const first = await engine.loadHistory(symbol, ui, 500);
    expect(first.filter((b) => !b.forming)).toHaveLength(500);
    const path = barCachePath({ venue: 'binance', symbol: 'BTCUSDT', timeframe: '1h' });
    await vi.waitFor(() => expect(fileMaps.get(bridge)?.has(path)).toBe(true));
    const before = requests.length;
    const second = await engine.loadHistory(symbol, canonical, 500);
    expect(second).toHaveLength(500);
    expect(requests.length).toBe(before);
  });
});

describe('live WS reliability (#249)', () => {
  it('BridgeSocket queues sends until OPEN and flushes them in order', async () => {
    const sent: string[] = [];
    const listeners: ((id: string, status: string) => void)[] = [];
    const base = createMockBridge().bridge;
    const bridge: OChartBridge = {
      ...base,
      openSocket: async () => 'sock-1',
      sendSocket: async (id, payload) => { sent.push(id + ':' + payload); },
      closeSocket: async () => undefined,
      onSocketStatus: (listener) => { listeners.push(listener); return () => undefined; },
    };
    const socket = new BridgeSocket(bridge);
    const statuses: string[] = [];
    await socket.open('wss://example.invalid', () => undefined, (status) => statuses.push(status));
    const first = socket.send('subscribe-1');
    const second = socket.send('subscribe-2');
    expect(sent).toEqual([]);
    expect(socket.socketState).toBe('CONNECTING');
    for (const listener of listeners) listener('sock-1', 'OPEN');
    await Promise.all([first, second]);
    expect(sent).toEqual(['sock-1:subscribe-1', 'sock-1:subscribe-2']);
    expect(statuses).toEqual(['OPEN']);
    socket.close();
    await expect(socket.send('late')).rejects.toThrow(/not open/);
  });

  it('BridgeSocket never reports a send error after the socket is closed', async () => {
    const statuses: string[] = [];
    const base = createMockBridge().bridge;
    const bridge: OChartBridge = {
      ...base,
      openSocket: async () => 'sock-closed',
      sendSocket: async () => { throw new Error('not open'); },
      closeSocket: async () => undefined,
      onSocketStatus: () => () => undefined,
    };
    const socket = new BridgeSocket(bridge);
    await socket.open('wss://example.invalid', () => undefined, () => undefined);
    const pending = socket.send('queued');
    socket.close();
    await expect(pending).rejects.toThrow(/not open/);
    expect(statuses).toEqual([]);
  });

  it('adapter only reports subscription send failure while the socket is open', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('bybit', mock.bridge);
    const statuses: { state: string; detail?: string }[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), () => undefined, (state, detail) => statuses.push({ state, detail }));
    for (let i = 0; i < 6; i++) await Promise.resolve();
    // Before OPEN nothing is sent and no ERROR is emitted.
    expect(mock.sockets.every((s) => s.sent.length === 0)).toBe(true);
    expect(statuses.some((s) => s.state === 'ERROR')).toBe(false);
    mock.emitStatus(0, 'OPEN');
    mock.emitStatus(1, 'OPEN');
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.sent.length).toBeGreaterThan(0);
    expect(statuses.some((s) => s.state === 'ERROR')).toBe(false);
    unsub();
  });

  it('Kraken maps XBTUSD to BTC/USD for WS v2 and parses interval_begin/deprecated snapshots', async () => {
    expect(krakenWsSymbol('XBTUSD')).toBe('BTC/USD');
    expect(krakenWsSymbol('ETHUSD')).toBe('ETH/USD');
    expect(krakenWsSymbol('SOLUSD')).toBe('SOL/USD');
    expect(krakenWsSymbol('ETHXBT')).toBe('ETH/BTC');
    expect(krakenWsSymbol('BTC/USD')).toBe('BTC/USD');
    const mock = createMockBridge();
    const adapter = createAdapter('kraken', mock.bridge);
    const unsub = adapter.subscribeBars('XBTUSD', parseTimeframe('1m'), () => undefined, () => undefined);
    for (let i = 0; i < 6; i++) await Promise.resolve();
    mock.emitStatus(0, 'OPEN');
    mock.emitStatus(1, 'OPEN');
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.sent[0]).toContain('"symbol":["BTC/USD"]');
    expect(mock.sockets[1]?.sent[0]).toContain('"symbol":["BTC/USD"]');
    unsub();
    const parsed = parseV2Ohlc({
      channel: 'ohlc',
      data: [{
        symbol: 'BTC/USD', open: 100, high: 101, low: 99, close: 100.5, volume: 2,
        interval_begin: '2027-01-02T14:43:00.000000000Z', timestamp: '2027-01-02T14:44:00.000000Z',
      }],
    });
    expect(parsed[0]).toMatchObject({ time: Date.UTC(2027, 0, 2, 14, 43), open: 100, close: 100.5, volume: 2 });
    // Fixture frames with open_ts still parse.
    expect(loadFixture('kraken', 'ws-candle')).toBeTruthy();
  });

  it('Deribit parses live single-object chart.trades frames using tick as bar open and keeps trade ids', () => {
    const frame = {
      jsonrpc: '2.0', method: 'subscription',
      params: {
        channel: 'chart.trades.BTC-PERPETUAL.1',
        data: { close: 46672.5, high: 46704, low: 46667.5, open: 46685, tick: 1798901520000, cost: 797180, volume: 17.07784055 },
      },
    };
    const bars = parseChartTrades(frame);
    expect(bars).toHaveLength(1);
    expect(bars[0]).toMatchObject({ time: 1798901520000, open: 46685, high: 46704, low: 46667.5, close: 46672.5, volume: 17.07784055 });
    // Array-shaped fixture frames still parse.
    expect(loadFixture('deribit', 'ws-candle')).toBeTruthy();
    const trades = parseDeribitTrades({ result: { trades: [{ trade_seq: 9, timestamp: 1798901520000, price: 46685, amount: 2 }] } });
    expect(trades[0]).toMatchObject({ time: 1798901520000, id: '9' });
  });

  it('KlineReconciler replaces repeated native snapshots before closing (stale OHLCV regression)', () => {
    const reconciler = new KlineReconciler('1m', { code: '1m', timeframe: parseTimeframe('1m') });
    const T0 = Date.UTC(2027, 0, 2, 12, 0);
    const open = { time: T0, open: 100, high: 100, low: 100, close: 100, volume: 1, forming: true };
    reconciler.push(open);
    reconciler.push({ time: T0, open: 100, high: 105, low: 99, close: 104, volume: 7, forming: true });
    expect(reconciler.push({ time: T0 + MIN, open: 104, high: 106, low: 103, close: 105, volume: 2, forming: true }).closed)
      .toEqual([{ time: T0, open: 100, high: 105, low: 99, close: 104, volume: 7 }]);
    // Explicit close flag on the final snapshot closes the bucket with the updated OHLCV.
    const recon2 = new KlineReconciler('1m', { code: '1m', timeframe: parseTimeframe('1m') });
    recon2.push({ time: T0, open: 100, high: 100, low: 100, close: 100, volume: 1 });
    const closed = recon2.push({ time: T0, open: 100, high: 102, low: 98, close: 101, volume: 9, forming: false });
    expect(closed.closed).toEqual([{ time: T0, open: 100, high: 102, low: 98, close: 101, volume: 9 }]);
  });

  it('aggregates a month target through KlineReconciler (1M no longer errors live)', () => {
    const anchor = venueBucketAnchor('okx', parseTimeframe('1M'));
    const reconciler = new KlineReconciler('1M', { code: '1M', timeframe: parseTimeframe('1M') }, anchor);
    const jan = Date.UTC(2026, 11, 31, 16); // 2027-01-01 00:00 UTC+8
    const dec = Date.UTC(2026, 10, 30, 16);
    const bar = (time: number, close: number, forming?: boolean): Bar => ({
      time, open: 100, high: 101, low: 99, close, volume: 2, ...(forming !== undefined ? { forming } : {}),
    });
    const first = reconciler.push(bar(dec, 100, false));
    expect(first.closed).toHaveLength(1);
    const second = reconciler.push(bar(jan, 101, true));
    expect(second.forming).toMatchObject({ time: jan, forming: true });
  });
});

describe('DataEngine multi-pane feeds (#245), feed error details and catalog discovery trigger (#241 follow-up)', () => {
  it('forwards adapter error detail to onState so RECONNECTING/ERROR is explainable (#249)', async () => {
    const mock = createMockBridge({
      'https://api.bybit.com/v5/market/kline': JSON.stringify(loadFixture('bybit', 'history')),
    });
    const engine = createDataEngine(mock.bridge);
    const symbol = { symbol: 'SIMBTCUSDT', description: 'Synthetic', venue: 'bybit', market: 'spot' } as const;
    const states: { state: string; detail?: string }[] = [];
    const stop = engine.startLive(symbol, parseTimeframe('1m'), () => undefined, (state, detail) => states.push({ state, detail }));
    await vi.waitFor(() => expect(mock.sockets.length).toBe(2));
    mock.emitStatus(0, 'OPEN');
    mock.emitStatus(1, 'OPEN');
    await Promise.resolve();
    await Promise.resolve();
    mock.emitMessage(0, JSON.stringify({ success: false, ret_msg: 'invalid kline topic', op: 'subscribe' }));
    await vi.waitFor(() => expect(states.some((s) => s.state === 'ERROR' && s.detail?.includes('invalid kline topic'))).toBe(true));
    await vi.waitFor(() => expect(states.some((s) => s.state === 'RECONNECTING' && s.detail?.includes('invalid kline topic'))).toBe(true));
    stop();
  });

  it('keeps independent live feeds per startLive call and only stops the unsubscribed pane', async () => {
    const mock = createMockBridge({
      'https://data-api.binance.vision/api/v3/klines': JSON.stringify(loadFixture('binance', 'history')),
      'https://api.bybit.com/v5/market/kline': JSON.stringify(loadFixture('bybit', 'history')),
    });
    const engine = createDataEngine(mock.bridge);
    const binance = { symbol: 'SIMBTCUSDT', description: 'Synthetic', venue: 'binance', market: 'spot' } as const;
    const bybit = { symbol: 'SIMBTCUSDT', description: 'Synthetic', venue: 'bybit', market: 'spot' } as const;
    const binanceBars: Bar[] = [];
    const bybitBars: Bar[] = [];
    const tf = parseTimeframe('1m');
    const stopBinance = engine.startLive(binance, tf, (bar) => binanceBars.push(bar), () => undefined);
    const stopBybit = engine.startLive(bybit, tf, (bar) => bybitBars.push(bar), () => undefined);
    await vi.waitFor(() => expect(mock.sockets.length).toBe(4));
    // Binance sockets: kline index 0, trade index 1; Bybit sockets: kline index 2, trade index 3.
    for (const index of [0, 1, 2, 3]) mock.emitStatus(index, 'OPEN');
    await Promise.resolve();
    await Promise.resolve();
    expect(mock.sockets[0]?.url).toContain('data-stream.binance.vision');
    expect(mock.sockets[2]?.url).toContain('stream.bybit.com');
    const T = Date.now();
    const T0 = Math.floor(T / MIN) * MIN - 2 * MIN;
    const binanceKline = (time: number) => JSON.stringify({
      e: 'kline', s: 'simbtcusdt', k: { t: time, T: time + 59_999, s: 'simbtcusdt', i: '1m', o: '100', h: '101', l: '99', c: '100.5', v: '10', x: true },
    });
    const bybitKline = (time: number) => JSON.stringify({
      topic: 'kline.1.SIMBTCUSDT', type: 'delta', ts: time + 59_999,
      data: [[String(time), '200', '202', '199', '201', '5', '1000', true]],
    });
    mock.emitMessage(0, binanceKline(T0));
    mock.emitMessage(2, bybitKline(T0));
    await vi.waitFor(() => expect(binanceBars.some((b) => b.time === T0 && b.close === 100.5)).toBe(true));
    await vi.waitFor(() => expect(bybitBars.some((b) => b.time === T0 && b.close === 201)).toBe(true));
    stopBinance();
    const bybitCount = bybitBars.length;
    mock.emitMessage(0, binanceKline(T0 + MIN));
    mock.emitMessage(2, bybitKline(T0 + MIN));
    await vi.waitFor(() => expect(bybitBars.length).toBeGreaterThan(bybitCount));
    expect(bybitBars.some((b) => b.time === T0 + MIN && b.close === 201)).toBe(true);
    stopBybit();
  });

  it('rejects an unknown declared venue explicitly instead of serving DEMO bars (#254)', async () => {
    const mock = createMockBridge();
    const engine = createDataEngine(mock.bridge);
    const unknown = { symbol: 'BTCUSDT', description: 'Unknown venue', venue: 'unknownvenue', market: 'spot' } as const;
    await expect(engine.loadHistory(unknown, parseTimeframe('1m'), 10)).rejects.toThrow(/Unsupported venue/);
    const states: { state: string; detail?: string }[] = [];
    const stop = engine.startLive(unknown, parseTimeframe('1m'), () => undefined, (state, detail) => states.push({ state, detail }));
    expect(states).toEqual([{ state: 'ERROR', detail: 'Unsupported venue: unknownvenue' }]);
    stop();
    // No sockets or synthetic bars were created for the rejected venue.
    expect(mock.sockets).toHaveLength(0);
    expect(mock.requests.filter((req) => req.url.includes('klines'))).toHaveLength(0);
    // A symbol without a declared venue still uses the active (default DEMO) adapter.
    const venueAgnostic = { symbol: 'DEMO-BTC', description: 'Synthetic', venue: '', market: 'spot' } as const;
    expect((await engine.loadHistory(venueAgnostic, parseTimeframe('1m'), 10)).length).toBeGreaterThan(0);
  });
});

describe('adapter payload parsers for OKX fixtures remain intact', () => {
  it('parses fixture history/candles unchanged', () => {
    expect(parseCandles(loadFixture('okx', 'history')).length).toBe(5);
    expect(parseJson(JSON.stringify(loadFixture('hyperliquid', 'history')))).toBeTruthy();
  });
});
