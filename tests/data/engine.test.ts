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
    const fetched = await first.loadHistory(binance, tf, 10);
    expect(fetched).toHaveLength(5);
    await vi.waitFor(() => expect(files.has(path)).toBe(true));
    expect(mock.requests.filter((r) => r.url.includes('klines'))).toHaveLength(1);

    const second = createDataEngine(bridge);
    const started = performance.now();
    const cached = await second.loadHistory(binance, tf, 10);
    const elapsed = performance.now() - started;
    expect(cached).toHaveLength(5);
    expect(elapsed).toBeLessThan(10);
    expect(mock.requests.filter((r) => r.url.includes('klines'))).toHaveLength(1);

    const emitted: number[] = [];
    const stop = second.startLive(binance, tf, (bar) => emitted.push(bar.time), () => undefined, cached);
    expect(emitted).toEqual(cached.map((b) => b.time));
    expect(mock.sockets).toHaveLength(1);
    stop();
  });
});