import { describe, expect, it } from 'vitest';
import { validateFetchInit, validateWorkspaceDocument } from '../src/main/validation.js';

describe('main IPC payload validation', () => {
  it('allows safe GET/POST init and rejects disallowed options', () => {
    expect(validateFetchInit()).toEqual({ method: 'GET' });
    expect(validateFetchInit(JSON.stringify({ method: 'post', body: '{}' }))).toEqual({ method: 'POST', body: '{}' });
    expect(() => validateFetchInit(JSON.stringify({ redirect: 'follow' }))).toThrow(/Disallowed/);
    expect(() => validateFetchInit(JSON.stringify({ method: 'PUT' }))).toThrow(/GET and POST/);
    expect(() => validateFetchInit('x'.repeat(70000))).toThrow(/exceeds limit/);
  });

  it('validates workspace document shape', () => {
    const valid = {
      version: 1,
      activeLayoutId: 'main',
      layouts: [{ id: 'main', name: 'Main', kind: '1', syncCrosshair: false, panes: [{
        id: 'p1',
        symbol: { symbol: 'BTCUSDT', description: 'BTC', venue: 'binance', market: 'spot' },
        timeframe: { id: '1m', value: 1, unit: 'minutes' },
        chartType: 'candles', volume: true,
        priceScale: { mode: 'regular', auto: true, invert: false },
        studies: [], drawings: [],
      }] }],
      watchlists: [],
      preferences: { theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true },
    };
    expect(() => validateWorkspaceDocument(valid)).not.toThrow();
    expect(() => validateWorkspaceDocument({ ...valid, version: 99 })).toThrow(/version/);
    expect(() => validateWorkspaceDocument({ ...valid, layouts: 'bad' })).toThrow(/layouts/);
    expect(() => validateWorkspaceDocument({ ...valid, layouts: [{ ...valid.layouts[0], kind: '9x9' }] })).toThrow(/layout/);
  });
});