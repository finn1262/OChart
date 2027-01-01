import { describe, expect, it } from 'vitest';
import type { SymbolInfo } from '../../src/shared/types.js';
import { mergeCatalog, rankSymbols } from '../../src/ui/symbol-search.js';

const catalog: readonly SymbolInfo[] = [
  { symbol: 'BTCUSDT', description: 'Bitcoin / Tether', venue: 'BINANCE', market: 'spot' },
  { symbol: 'BTC-USD', description: 'Bitcoin / US Dollar', venue: 'COINBASE', market: 'spot' },
  { symbol: 'ETHBTC', description: 'Ethereum / Bitcoin', venue: 'BINANCE', market: 'spot' },
  { symbol: 'SOLUSDT', description: 'Solana / Tether', venue: 'BYBIT', market: 'perp' },
  { symbol: 'XRPUSDT', description: 'Ripple / Tether', venue: 'BINANCE', market: 'spot' },
];

describe('symbol search ranking', () => {
  it('ranks exact symbol first', () => {
    const results = rankSymbols(catalog, 'btcusdt');
    expect(results[0]?.symbol).toBe('BTCUSDT');
    expect(results[0]?.venue).toBe('BINANCE');
  });

  it('prefers symbol prefix over description and venue matches', () => {
    const results = rankSymbols(catalog, 'btc');
    expect(results.map((item) => item.symbol)).toEqual(['BTCUSDT', 'BTC-USD', 'ETHBTC']);
  });

  it('matches descriptions and venues when symbols do not match', () => {
    expect(rankSymbols(catalog, 'solana').map((item) => item.symbol)).toEqual(['SOLUSDT']);
    expect(rankSymbols(catalog, 'coinbase').map((item) => item.symbol)).toEqual(['BTC-USD']);
  });

  it('handles base/quote pair queries', () => {
    const results = rankSymbols(catalog, 'BTC/USD');
    expect(results[0]?.symbol).toBe('BTC-USD');
  });

  it('returns catalog head for an empty query and honors the limit', () => {
    expect(rankSymbols(catalog, '')).toHaveLength(catalog.length);
    expect(rankSymbols(catalog, '', 2)).toHaveLength(2);
    expect(rankSymbols(catalog, 'usdt', 2)).toHaveLength(2);
    expect(rankSymbols(catalog, 'zzzz')).toEqual([]);
  });

  it('merges catalogs without duplicate symbol+venue entries', () => {
    const merged = mergeCatalog([catalog[0]!], catalog);
    expect(merged).toHaveLength(catalog.length);
    const extra: SymbolInfo = { symbol: 'BTCUSDT', description: 'Bitcoin / Tether Perp', venue: 'BYBIT', market: 'perp' };
    expect(mergeCatalog([extra], catalog)).toHaveLength(catalog.length + 1);
  });
});
