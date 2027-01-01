import { describe, expect, it } from 'vitest';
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
});