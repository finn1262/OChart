import { describe, expect, it } from 'vitest';
import type { Bar, ChartLayout, ChartPaneState, SymbolInfo, Timeframe } from '../../src/shared/types.js';
import type { OChartBridge } from '../../src/shared/contracts.js';
import { createDefaultWorkspace } from '../../src/ui/workspace.js';
import { MAX_SPLIT } from '../../src/ui/layout.js';
import {
  applyLinkedSymbol, applyLinkedTimeframe, DEFAULT_LAYOUT_LINKS, detectImportFormat,
  loadLayoutLinkSettings, parseImportText, parseLayoutLinks, parseWorkspaceImport,
  saveLayoutLinkSettings, serializeBars, serializeWorkspace, updateLayoutSplit, validateImportExportPath,
} from '../../src/ui/feature-dialogs.js';
import type { LayoutLinkSettings } from '../../src/ui/feature-dialogs.js';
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
describe('import/export helpers, workspace migration and layout linking', () => {
  const sampleBars: Bar[] = [
    { time: Date.UTC(2023, 0, 1), open: 100, high: 102, low: 99, close: 101, volume: 10 },
    { time: Date.UTC(2023, 0, 1, 1), open: 101, high: 103, low: 100, close: 102, volume: 12.5 },
  ];

  it('round-trips bars through CSV and JSON and rejects malformed input', () => {
    const csv = serializeBars(sampleBars, 'csv');
    expect(csv.startsWith('time,open,high,low,close,volume\n')).toBe(true);
    expect(parseImportText(csv, 'csv').bars).toEqual(sampleBars);
    const json = serializeBars(sampleBars, 'json');
    expect(parseImportText(json, 'json').bars).toEqual(sampleBars);
    expect(detectImportFormat('C:\\data\\bars.CSV')).toBe('csv');
    expect(detectImportFormat('bars.json')).toBe('json');
    expect(detectImportFormat('bars.exe')).toBeNull();
    expect(() => parseImportText('{bad json', 'json')).toThrow(/Malformed JSON/);
    expect(parseImportText('time,open,high,low,close,volume\n1,bad,2,1,1,1', 'csv').skipped).toBe(1);
    expect(() => serializeBars([{ ...sampleBars[0] as Bar, high: Number.NaN }], 'csv')).toThrow();
  });

  it('serializes, imports and migrates workspaces while quarantining corrupt files', () => {
    const doc = createDefaultWorkspace();
    const exported = serializeWorkspace(doc);
    const imported = parseWorkspaceImport(exported);
    expect(imported.warnings).toEqual([]);
    expect(imported.document?.activeLayoutId).toBe(doc.activeLayoutId);
    expect(imported.document?.layouts).toHaveLength(1);

    const migrated = parseWorkspaceImport(JSON.stringify({ version: 0, activeLayoutId: 'main' }));
    expect(migrated.document?.version).toBe(1);
    expect(migrated.warnings.some((w) => w.includes('version 0'))).toBe(true);

    const corrupt = parseWorkspaceImport('{not-json');
    expect(corrupt.document).toBeNull();
    expect(corrupt.warnings[0]).toMatch(/quarantined/);
    expect(parseWorkspaceImport('{"version":99}').document).toBeNull();
  });

  it('round-trips a 5R range timeframe through workspace import/export and quarantines invalid ranges (#212)', () => {
    const doc = createDefaultWorkspace();
    const withRange = {
      ...doc,
      layouts: doc.layouts.map((layout) => ({
        ...layout,
        panes: layout.panes.map((pane, i) => i === 0
          ? { ...pane, timeframe: { id: '5R', value: 5, unit: 'ranges' as const } }
          : pane),
      })),
    };
    const roundTrip = parseWorkspaceImport(serializeWorkspace(withRange));
    expect(roundTrip.warnings).toEqual([]);
    expect(roundTrip.document?.layouts[0]?.panes[0]?.timeframe).toMatchObject({ id: '5R', value: 5, unit: 'ranges' });

    const outOfBounds = {
      ...withRange,
      layouts: withRange.layouts.map((layout) => ({
        ...layout,
        panes: layout.panes.map((pane, i) => i === 0
          ? { ...pane, timeframe: { id: '5000R', value: 5000, unit: 'ranges' } }
          : pane),
      })),
    };
    expect(parseWorkspaceImport(JSON.stringify(outOfBounds)).document).toBeNull();
    expect(parseWorkspaceImport(JSON.stringify(outOfBounds)).warnings.some((w) => w.includes('quarantined'))).toBe(true);

    const conflictingId = {
      ...withRange,
      layouts: withRange.layouts.map((layout) => ({
        ...layout,
        panes: layout.panes.map((pane, i) => i === 0
          ? { ...pane, timeframe: { id: '10R', value: 5, unit: 'ranges' } }
          : pane),
      })),
    };
    expect(parseWorkspaceImport(JSON.stringify(conflictingId)).document).toBeNull();
  });

  it('validates external file paths for import/export IPC', () => {
    expect(validateImportExportPath('C:\\data\\bars.csv')).toBe('C:\\data\\bars.csv');
    expect(() => validateImportExportPath('relative/bars.csv')).toThrow(/Invalid file path/);
    expect(() => validateImportExportPath('C:\\data\\bars.exe')).toThrow(/Unsupported file extension/);
    expect(() => validateImportExportPath('C:\\data\\bars.csv\0')).toThrow(/Invalid file path/);
  });

  it('synchronizes linked panes and clamps persisted split ratios', async () => {
    const links: LayoutLinkSettings = { linkSymbols: true, linkTimeframes: false, splits: {} };
    const layout = createDefaultWorkspace().layouts[0] as ChartLayout;
    const added: ChartLayout = { ...layout, panes: [layout.panes[0] as ChartPaneState, { ...layout.panes[0] as ChartPaneState, id: 'pane-2' }] };
    const eth: SymbolInfo = { symbol: 'ETHUSDT', description: 'Ethereum', venue: 'BINANCE', market: 'spot' };
    const linked = applyLinkedSymbol(added, 'pane-1', eth, links);
    expect(linked.panes.map((p) => p.symbol.symbol)).toEqual(['ETHUSDT', 'ETHUSDT']);
    const tf: Timeframe = { id: '5m', value: 5, unit: 'minutes' };
    expect(applyLinkedTimeframe(linked, 'pane-1', tf, links).panes[1]?.timeframe).toEqual(layout.panes[0]?.timeframe);

    const updated = updateLayoutSplit(links, layout.id, 'x', 0.99);
    expect(updated.splits[layout.id]?.x).toBe(MAX_SPLIT);
    expect(parseLayoutLinks('{"linkTimeframes":true,"splits":{"a":{"x":0.2,"y":9}}}')).toEqual({
      linkSymbols: false, linkTimeframes: true, splits: { a: { x: 0.2, y: MAX_SPLIT } },
    });
    expect(parseLayoutLinks('bad-json')).toEqual(DEFAULT_LAYOUT_LINKS);

    const store: Record<string, string> = {};
    const bridge = {
      readWorkspaceFile: async (key: string): Promise<string> => store[key] ?? '',
      writeWorkspaceFile: async (key: string, value: string): Promise<void> => { store[key] = value; },
    } as unknown as OChartBridge;
    await saveLayoutLinkSettings(bridge, updated);
    expect((await loadLayoutLinkSettings(bridge)).splits[layout.id]?.x).toBe(MAX_SPLIT);
  });
});
describe('hardened import/export validation', () => {
  it('quarantines workspaces with invalid timeframe units or out-of-bounds values', () => {
    const valid = createDefaultWorkspace();
    const clone = (): Record<string, unknown> => JSON.parse(JSON.stringify(valid)) as Record<string, unknown>;
    const paneOf = (doc: Record<string, unknown>): Record<string, unknown> =>
      ((doc.layouts as Record<string, unknown>[])[0]?.panes as Record<string, unknown>[])[0] as Record<string, unknown>;

    const badUnit = clone();
    (paneOf(badUnit).timeframe as Record<string, unknown>).unit = 'fortnights';
    expect(parseWorkspaceImport(JSON.stringify(badUnit))).toMatchObject({ document: null });

    const tooLarge = clone();
    (paneOf(tooLarge).timeframe as Record<string, unknown>).value = 46; // minutes cap is 45
    expect(parseWorkspaceImport(JSON.stringify(tooLarge))).toMatchObject({ document: null });

    const negative = clone();
    (paneOf(negative).timeframe as Record<string, unknown>).value = -1;
    expect(parseWorkspaceImport(JSON.stringify(negative))).toMatchObject({ document: null });

    const conflictingId = clone();
    (paneOf(conflictingId).timeframe as Record<string, unknown>).id = '99D';
    expect(parseWorkspaceImport(JSON.stringify(conflictingId))).toMatchObject({ document: null });

    expect(parseWorkspaceImport(JSON.stringify(valid)).document?.version).toBe(1);
  });

  it('rejects forming bars in exports', () => {
    const bars: Bar[] = [{ time: Date.UTC(2023, 0, 1), open: 100, high: 102, low: 99, close: 101, volume: 10 }];
    expect(() => serializeBars([...bars, { ...bars[0] as Bar, forming: true }], 'csv')).toThrow(/Forming bar/);
    expect(() => serializeBars([...bars, { ...bars[0] as Bar, forming: true }], 'json')).toThrow(/Forming bar/);
  });

  it('enforces the UTF-8 byte limit on workspace imports', () => {
    // UTF-16 length stays under 32 MiB while UTF-8 exceeds it.
    const large = 'é'.repeat(17 * 1024 * 1024);
    expect(large.length).toBeLessThan(32 * 1024 * 1024);
    expect(parseWorkspaceImport(large)).toMatchObject({ document: null });
  });
});