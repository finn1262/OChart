import path from 'node:path';
import { describe, expect, it } from 'vitest';
import { DialogPathGrants, resolveRendererRequestPath } from '../src/main/security.js';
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

  it('grants dialog paths one-shot and rejects unapproved/relative grants', () => {
    const grants = new DialogPathGrants(2);
    const approved = path.resolve('approved.csv');
    grants.grant(approved);
    expect(grants.consume(approved)).toBe(true);
    expect(grants.consume(approved)).toBe(false);
    expect(grants.consume(path.resolve('unapproved.csv'))).toBe(false);
    grants.grant('relative.csv');
    expect(grants.consume('relative.csv')).toBe(false);
    grants.grant(path.resolve('a.csv'));
    grants.grant(path.resolve('b.csv'));
    grants.grant(path.resolve('c.csv'));
    expect(grants.consume(path.resolve('a.csv'))).toBe(false);
    expect(grants.consume(path.resolve('b.csv'))).toBe(true);
    grants.grant(path.resolve('d.csv'));
    grants.clear();
    expect(grants.consume(path.resolve('d.csv'))).toBe(false);
  });

  it('resolves ochart renderer paths safely', () => {
    const root = path.resolve('renderer-root');
    expect(resolveRendererRequestPath('/index.html', root)).toBe(path.join(root, 'index.html'));
    expect(resolveRendererRequestPath('/', root)).toBe(path.join(root, 'index.html'));
    expect(resolveRendererRequestPath('/assets/app.js', root)).toBe(path.join(root, 'assets', 'app.js'));
    expect(resolveRendererRequestPath('/%E0%A4%A', root)).toBeNull();
    expect(resolveRendererRequestPath('/%00', root)).toBeNull();
    expect(resolveRendererRequestPath('/../secret.txt', root)).toBeNull();
    expect(resolveRendererRequestPath('/..%2fsecret.txt', root)).toBeNull();
    expect(resolveRendererRequestPath('/a\\b.js', root)).toBeNull();
  });
});