import { describe, expect, it } from 'vitest';
import { SymbolCatalog, inferColumnMapping, parseCsvImport, parseJsonImport } from '../../src/data/adapters/catalog.js';
import { DEMO_SYMBOLS } from '../../src/data/adapters/demo.js';

const CSV = [
  'timestamp,open,high,low,close,volume',
  '2023-01-01T00:00:00Z,100,102,99,101,10',
  '1672531260,101,103,100,102,12',
  '2023-01-01T00:05:00Z,102,104,101,103,0',
  '2023-01-01T00:02:00Z,999,999,999,999,1',
  '2023-01-01T00:05:00Z,103,104,102,104,5',
  '2023-01-01T00:06:00Z,NaN,104,102,104,5',
].join('\n');

describe('CSV/JSON import and symbol catalog', () => {
  it('infers aliases and imports valid ascending rows while quarantining bad rows', () => {
    expect(inferColumnMapping(['Date', 'O', 'H', 'L', 'C', 'Vol'])).toEqual({
      time: 'Date', open: 'O', high: 'H', low: 'L', close: 'C', volume: 'Vol',
    });
    const result = parseCsvImport(CSV);
    expect(result.bars).toHaveLength(3);
    expect(result.skipped).toBe(3);
    expect(result.warnings.some((w) => w.includes('out-of-order'))).toBe(true);
    expect(result.bars[0]).toMatchObject({ time: Date.UTC(2023, 0, 1), open: 100, close: 101, volume: 10 });
    expect(result.bars[1]?.time).toBe(Date.UTC(2023, 0, 1, 0, 1));
    expect(result.bars[2]?.volume).toBe(0);
  });

  it('supports explicit column mapping and custom delimiters', () => {
    const csv = 't;o;h;l;c;v\n1672531200;10;12;9;11;1.5';
    const result = parseCsvImport(csv, { delimiter: ';', mapping: { time: 't', open: 'o', high: 'h', low: 'l', close: 'c', volume: 'v' } });
    expect(result.bars).toHaveLength(1);
    expect(result.bars[0]).toMatchObject({ open: 10, high: 12, low: 9, close: 11, volume: 1.5 });
  });

  it('imports JSON object arrays, wrappers and positional arrays with validation', () => {
    const objects = JSON.stringify([
      { time: 1672531200000, open: 100, high: 101, low: 99, close: 100.5, volume: 1 },
      { time: 1672531260000, open: 100.5, high: 102, low: 100, close: 101, volume: -1 },
      { time: 1672531200000, open: 100.5, high: 102, low: 100, close: 101, volume: 2 },
    ]);
    const fromObjects = parseJsonImport(objects);
    expect(fromObjects.bars).toHaveLength(1);
    expect(fromObjects.skipped).toBe(2);

    const wrapped = JSON.stringify({ bars: [[1672531200000, 100, 101, 99, 100.5, 1], [1672531260000, 100.5, 102, 100, 101, 2]] });
    expect(parseJsonImport(wrapped).bars).toHaveLength(2);
  });

  it('catalogs and searches symbols with prefix-first ranking', () => {
    const catalog = new SymbolCatalog();
    catalog.upsert(DEMO_SYMBOLS);
    catalog.upsert([
      { symbol: 'SIMBTCUSDT', description: 'SIMBTC / USDT Spot', venue: 'binance', market: 'spot' },
      { symbol: 'SIMETHUSDT', description: 'SIMETH / USDT Spot', venue: 'binance', market: 'spot' },
    ]);
    expect(catalog.size).toBe(5);
    expect(catalog.search('sim', 10, 'binance').map((s) => s.symbol)).toEqual(['SIMBTCUSDT', 'SIMETHUSDT']);
    expect(catalog.search('btc')[0]?.symbol).toBe('DEMO-BTC');
    expect(catalog.search('nonexistent')).toEqual([]);
  });
});