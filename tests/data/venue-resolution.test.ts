import { describe, expect, it, vi } from 'vitest';
import { createDataEngine } from '../../src/data/index.js';
import { DEFAULT_SYMBOL } from '../../src/ui/workspace.js';
import { DEMO_SYMBOLS } from '../../src/data/adapters/demo.js';
import type { OChartBridge } from '../../src/shared/contracts.js';

function stubBridge(): OChartBridge {
  return {
    platform: 'win32', version: '0.2.0',
    loadWorkspace: async () => null,
    saveWorkspace: async () => true,
    workspaceStatus: async () => ({ warnings: [] }),
    readCache: async () => null,
    writeCache: async () => undefined,
    fetchJson: async () => '[]',
    openSocket: (async () => 'sock-0') as OChartBridge['openSocket'],
    sendSocket: async () => undefined,
    closeSocket: async () => undefined,
    onSocketMessage: () => () => undefined,
    onSocketStatus: () => () => undefined,
    readImportFile: async () => '',
    writeExportFile: async () => undefined,
  } as unknown as OChartBridge;
}

describe('data engine venue resolution (#208)', () => {
  it('routes the default Binance symbol to Binance, not the demo adapter', async () => {
    const calls: string[] = [];
    const bridge = stubBridge();
    bridge.fetchJson = async (url: string) => {
      calls.push(url);
      return '[]';
    };
    const engine = createDataEngine(bridge);
    await engine.loadHistory(DEFAULT_SYMBOL, { id: '1m', value: 1, unit: 'minutes' });
    expect(calls.some((url) => url.includes('data-api.binance.vision'))).toBe(true);
    expect(calls.some((url) => url.includes('demo'))).toBe(false);
  });

  it('starts live Binance sockets and connects state for a Binance-labeled symbol', async () => {
    const sockets: string[] = [];
    const bridge = stubBridge();
    bridge.fetchJson = async () => '[]';
    bridge.openSocket = (async (url: string) => {
      sockets.push(url);
      return 'sock-0';
    }) as OChartBridge['openSocket'];
    const engine = createDataEngine(bridge);
    const states: string[] = [];
    const stop = engine.startLive(
      DEFAULT_SYMBOL,
      { id: '1m', value: 1, unit: 'minutes' },
      () => undefined,
      (state) => states.push(state),
    );
    expect(states[0]).toBe('CONNECTING');
    await vi.waitFor(() => expect(sockets.length).toBeGreaterThan(0));
    expect(sockets.some((url) => url.includes('data-stream.binance.vision'))).toBe(true);
    expect(sockets.some((url) => url.includes('demo'))).toBe(false);
    stop();
  });

  it('routes a DEMO symbol to the demo adapter even when activeVenue is a live venue', async () => {
    const engine = createDataEngine(stubBridge());
    engine.setVenue('binance');
    const bars = await engine.loadHistory(
      DEMO_SYMBOLS[0] as typeof DEFAULT_SYMBOL,
      { id: '1m', value: 1, unit: 'minutes' },
      5,
    );
    expect(bars.length).toBeGreaterThan(0);
  });

  it('never labels a DEMO feed as LIVE', () => {
    const engine = createDataEngine(stubBridge());
    const states: string[] = [];
    const stop = engine.startLive(
      DEMO_SYMBOLS[0] as typeof DEFAULT_SYMBOL,
      { id: '1m', value: 1, unit: 'minutes' },
      () => undefined,
      (state) => states.push(state),
    );
    expect(states[0]).toBe('DEMO');
    expect(states).not.toContain('LIVE');
    stop();
  });

  it('refreshes the catalogue from live venues, never from the demo adapter', async () => {
    const urls: string[] = [];
    const bridge = stubBridge();
    bridge.fetchJson = async (url: string) => {
      urls.push(url);
      return '[]';
    };
    const engine = createDataEngine(bridge);
    await engine.refreshCatalog();
    expect(urls.length).toBeGreaterThanOrEqual(7);
    expect(urls.every((url) => !url.includes('demo'))).toBe(true);
  });

  it('keeps live symbols discoverable even when DEMO symbols match the query', async () => {
    const engine = createDataEngine(stubBridge());
    const found = await engine.searchSymbols('BTC', 100);
    expect(found.some((s) => s.venue !== 'demo')).toBe(true);
  });

  it('exposes canonical uppercase venue labels across discovery and default catalogs', async () => {
    const engine = createDataEngine(stubBridge());
    const found = await engine.searchSymbols('BTCUSDT', 40);
    expect(found[0]?.venue).toBe('BINANCE');
    expect(found.every((s) => s.venue === s.venue.toUpperCase())).toBe(true);
  });

  it('does not trigger venue discovery REST calls for a local symbol hit', async () => {
    const urls: string[] = [];
    const bridge = stubBridge();
    bridge.fetchJson = async (url: string) => {
      urls.push(url);
      return '[]';
    };
    const engine = createDataEngine(bridge);
    expect((await engine.searchSymbols('BTCUSDT', 20)).length).toBeGreaterThan(0);
    expect(urls).toEqual([]);
  });

  it('does not replay stale preloaded bars when setVenue restarts a venue-agnostic feed', () => {
    const urls: string[] = [];
    const bridge = stubBridge();
    bridge.fetchJson = async (url: string) => {
      urls.push(url);
      return '[]';
    };
    const engine = createDataEngine(bridge);
    const venueAgnostic = { symbol: 'BTCUSDT', description: 'Bitcoin', venue: '', market: 'spot' } as typeof DEFAULT_SYMBOL;
    const states: string[] = [];
    const stop = engine.startLive(venueAgnostic, { id: '1m', value: 1, unit: 'minutes' }, () => undefined, (s) => states.push(s), [
      { time: 1_700_000_000_000, open: 1, high: 2, low: 1, close: 1.5, volume: 1 },
    ]);
    expect(states[0]).toBe('DEMO');
    engine.setVenue('binance');
    expect(states.at(-1)).toBe('CONNECTING');
    expect(urls.some((url) => url.includes('data-api.binance.vision'))).toBe(true);
    stop();
  });
});
