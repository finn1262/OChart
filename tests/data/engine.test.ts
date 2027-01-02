import { describe, expect, it, vi } from 'vitest';
import type { OChartBridge } from '../../src/shared/contracts.js';
import { barCachePath } from '../../src/data/cache.js';
import { createDataEngine } from '../../src/data/index.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import { createMockBridge, loadFixture } from './helpers.js';

describe('createDataEngine', () => {
  it('implements loadHistory, startLive, setVenue, searchSymbols and refreshCatalog', async () => {
    const mock = createMockBridge({
      'https://data-api.binance.vision/api/v3/klines': JSON.stringify(loadFixture('binance', 'history')),
      'https://data-api.binance.vision/api/v3/exchangeInfo': JSON.stringify(loadFixture('binance', 'symbols')),
    });
    const engine = createDataEngine(mock.bridge);
    const demo = { symbol: 'DEMO-BTC', description: 'Synthetic', venue: 'demo', market: 'spot' } as const;
    expect((await engine.loadHistory(demo, parseTimeframe('1m'), 10)).length).toBeGreaterThan(0);

    engine.setVenue('binance');
    const binance = { symbol: 'SIMBTCUSDT', description: 'Synthetic', venue: 'binance', market: 'spot' } as const;
    const history = await engine.loadHistory(binance, parseTimeframe('1m'), 10);
    expect(history).toHaveLength(5);
    expect((await engine.searchSymbols('BTCUSDT', 10)).map((s) => s.symbol)).toContain('BTCUSDT');
    await engine.refreshCatalog();
    expect((await engine.searchSymbols('sim', 10)).map((s) => s.symbol)).toContain('SIMBTCUSDT');
    expect((await engine.searchSymbols('SIMETH', 10)).map((s) => s.symbol)).toContain('SIMETHUSDT');
    expect(() => engine.setVenue('unknown-venue')).toThrow(/Unknown venue/);

    const states: string[] = [];
    const stop = engine.startLive(demo, parseTimeframe('1m'), () => undefined, (s) => states.push(s));
    expect(states[0]).toBe('DEMO');
    stop();
  });

  it('serves cached closed bars on hit without a REST fetch and preloads live without duplicate history', async () => {
    const files = new Map<string, string>();
    const mock = createMockBridge({
      'https://data-api.binance.vision/api/v3/klines': JSON.stringify(loadFixture('binance', 'history')),
    });
    const bridge: OChartBridge = {
      ...mock.bridge,
      readWorkspaceFile: async (relativePath) => {
        const content = files.get(relativePath);
        if (content === undefined) throw new Error('ENOENT');
        return content;
      },
      writeWorkspaceFile: async (relativePath, content) => { files.set(relativePath, content); },
    };
    const tf = parseTimeframe('1m');
    const binance = { symbol: 'SIMBTCUSDT', description: 'Synthetic', venue: 'binance', market: 'spot' } as const;
    const path = barCachePath({ venue: 'binance', symbol: 'SIMBTCUSDT', timeframe: '1m' });

    const first = createDataEngine(bridge);
    const fetched = await first.loadHistory(binance, tf, 5);
    expect(fetched).toHaveLength(5);
    await vi.waitFor(() => expect(files.has(path)).toBe(true));
    expect(mock.requests.filter((r) => r.url.includes('klines'))).toHaveLength(1);

    const second = createDataEngine(bridge);
    const started = performance.now();
    const cached = await second.loadHistory(binance, tf, 5);
    const elapsed = performance.now() - started;
    expect(cached).toHaveLength(5);
    // Wall-clock bound is generous under CI contention; <10 ms p95 is measured in the benchmark harness.
    expect(elapsed).toBeLessThan(100);
    expect(mock.requests.filter((r) => r.url.includes('klines'))).toHaveLength(1);

    const emitted: number[] = [];
    const stop = second.startLive(binance, tf, (bar) => emitted.push(bar.time), () => undefined, cached);
    expect(emitted).toEqual(cached.map((b) => b.time));
    // Two sockets per live feed: native kline confirmation + trade stream for forming bars.
    expect(mock.sockets).toHaveLength(2);
    // Preloaded cached history must not trigger a duplicate initial REST fetch
    // (a gap backfill with endTime is expected for this 2023 fixture).
    expect(mock.requests.filter((r) => r.url.includes('klines') && !r.url.includes('endTime'))).toHaveLength(1);
    stop();
  });

  it('does not starve a larger limit request with a cached small-limit fetch', async () => {
    const files = new Map<string, string>();
    const mock = createMockBridge();
    const base = Date.now() - 60 * 60_000;
    const klines = Array.from({ length: 30 }, (_, i) => [
      base + i * 60_000, '100', '101', '99', '100.5', '12', base + i * 60_000 + 59_999, '120', 1, '6', '0', '0',
    ]);
    const bridge: OChartBridge = {
      ...mock.bridge,
      fetchJson: async (url) => {
        mock.requests.push({ url });
        const limit = Number(new URL(url).searchParams.get('limit') ?? '500');
        return JSON.stringify(klines.slice(-Math.min(limit, klines.length)));
      },
      readWorkspaceFile: async (relativePath) => {
        const content = files.get(relativePath);
        if (content === undefined) throw new Error('ENOENT');
        return content;
      },
      writeWorkspaceFile: async (relativePath, content) => { files.set(relativePath, content); },
    };
    const tf = parseTimeframe('1m');
    const binance = { symbol: 'SIMBTCUSDT', description: 'Synthetic', venue: 'binance', market: 'spot' } as const;
    const path = barCachePath({ venue: 'binance', symbol: 'SIMBTCUSDT', timeframe: '1m' });
    const engine = createDataEngine(bridge);

    expect(await engine.loadHistory(binance, tf, 10)).toHaveLength(10);
    await vi.waitFor(() => expect(files.has(path)).toBe(true));
    expect(mock.requests.filter((r) => r.url.includes('klines'))).toHaveLength(1);

    expect(await engine.loadHistory(binance, tf, 500)).toHaveLength(30);
    await vi.waitFor(() => expect(JSON.parse(files.get(path) ?? '{}')).toMatchObject({ requestedLimit: 500 }));
    expect(await engine.loadHistory(binance, tf, 500)).toHaveLength(30);
    // The 500-bar request paginates once more (page 2 returns no older bars and stops),
    // and the third load is served from cache without a REST request.
    expect(mock.requests.filter((r) => r.url.includes('klines'))).toHaveLength(3);
    const beforeCacheHit = mock.requests.filter((r) => r.url.includes('klines')).length;
    expect(await engine.loadHistory(binance, tf, 500)).toHaveLength(30);
    expect(mock.requests.filter((r) => r.url.includes('klines')).length).toBe(beforeCacheHit);
  });
});