import { describe, expect, it } from 'vitest';
import type { SymbolInfo } from '../../src/shared/types.js';
import {
  DEFAULT_APPEARANCE, appearanceToCssVars, validateAppearance,
} from '../../src/ui/settings.js';
import {
  DEFAULT_SYMBOL, WORKSPACE_VERSION, activeLayout, createDefaultWorkspace,
  formatChange, formatOhlc, formatPrice, removeWatchlistEntry, setLayoutKind, symbolKey,
  updatePane, validateWorkspaceDocument,
} from '../../src/ui/workspace.js';

describe('workspace document validation and updates', () => {
  it('creates and round-trips a valid default document', () => {
    const doc = createDefaultWorkspace();
    expect(doc.version).toBe(WORKSPACE_VERSION);
    expect(doc.preferences.theme).toBe('dark');
    expect(validateWorkspaceDocument(JSON.parse(JSON.stringify(doc)))).toEqual(doc);
    expect(activeLayout(doc).panes[0]?.symbol).toEqual(DEFAULT_SYMBOL);
  });

  it('rejects corrupt documents without throwing', () => {
    expect(validateWorkspaceDocument(null)).toBeNull();
    expect(validateWorkspaceDocument({})).toBeNull();
    expect(validateWorkspaceDocument({ ...createDefaultWorkspace(), version: 99 })).toBeNull();
    expect(validateWorkspaceDocument({ ...createDefaultWorkspace(), activeLayoutId: 'missing' })).toBeNull();
    const nonFinite = createDefaultWorkspace();
    expect(validateWorkspaceDocument({ ...nonFinite, watchlists: [{ id: 'w', name: 'W', entries: [{ symbol: DEFAULT_SYMBOL, lastPrice: Number.NaN }] }] })).toBeNull();
    const badPanes = createDefaultWorkspace();
    const layout = activeLayout(badPanes);
    expect(validateWorkspaceDocument({ ...badPanes, layouts: [{ ...layout, kind: '2x2' }] })).toBeNull();
    const light = createDefaultWorkspace();
    expect(validateWorkspaceDocument({ ...light, preferences: { ...light.preferences, theme: 'light' } })).toBeNull();
  });

  it('validates optional collapsible panel preferences with safe defaults (#211)', () => {
    const doc = createDefaultWorkspace();
    expect(doc.preferences.showRightPanel).toBe(true);
    expect(doc.preferences.showBottomPanel).toBe(false);
    expect(doc.preferences.bottomPanelHeight).toBe(180);
    const legacy = { ...doc, preferences: { theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true } };
    expect(validateWorkspaceDocument(legacy)?.preferences).toMatchObject({
      showRightPanel: true, showBottomPanel: false, bottomPanelHeight: 180,
    });
    const custom = { ...doc, preferences: { ...doc.preferences, showRightPanel: false, showBottomPanel: true, bottomPanelHeight: 260 } };
    expect(validateWorkspaceDocument(custom)?.preferences).toMatchObject({
      showRightPanel: false, showBottomPanel: true, bottomPanelHeight: 260,
    });
    const invalid = { ...doc, preferences: { ...doc.preferences, bottomPanelHeight: 9999 } };
    expect(validateWorkspaceDocument(invalid)?.preferences.bottomPanelHeight).toBe(180);
  });

  it('preserves pane state when switching layouts and clones new panes', () => {
    const original = createDefaultWorkspace();
    const updated = updatePane(original, 0, (pane) => ({ ...pane, chartType: 'heikin-ashi', volume: false }));
    const two = setLayoutKind(updated, '2-v');
    expect(activeLayout(two).kind).toBe('2-v');
    expect(activeLayout(two).panes).toHaveLength(2);
    expect(activeLayout(two).panes[0]?.chartType).toBe('heikin-ashi');
    expect(activeLayout(two).panes[1]?.chartType).toBe('heikin-ashi');
    expect(activeLayout(two).panes[1]?.id).not.toBe(activeLayout(two).panes[0]?.id);
    const four = setLayoutKind(two, '2x2');
    expect(activeLayout(four).panes).toHaveLength(4);
    const backToOne = setLayoutKind(four, '1');
    expect(activeLayout(backToOne).panes).toHaveLength(1);
    expect(validateWorkspaceDocument(backToOne)).toEqual(backToOne);
  });

  it('removes a watchlist entry by venue+symbol without dropping other venues', () => {
    const binance: SymbolInfo = { ...DEFAULT_SYMBOL, venue: 'BINANCE' };
    const bybit: SymbolInfo = { ...DEFAULT_SYMBOL, venue: 'BYBIT' };
    const doc = createDefaultWorkspace();
    expect(symbolKey(binance)).toBe('BTCUSDT@BINANCE');
    expect(symbolKey(bybit)).toBe('BTCUSDT@BYBIT');
    const withBoth = {
      ...doc,
      watchlists: [{ id: 'w', name: 'W', entries: [{ symbol: binance }, { symbol: bybit }] }],
    };
    const removed = removeWatchlistEntry(withBoth, symbolKey(binance));
    expect(removed.watchlists[0]?.entries).toEqual([{ symbol: bybit }]);
    expect(validateWorkspaceDocument(removed)).toEqual(removed);
  });

  it('formats prices, OHLC and change safely', () => {
    expect(formatPrice(Number.NaN)).toBe('—');
    expect(formatPrice(1234.5)).toBe('1234.50');
    expect(formatOhlc(undefined)).toBe('O —  H —  L —  C —');
    expect(formatOhlc({ time: 1, open: 1, high: 2, low: 0.5, close: 1.5, volume: 10, forming: true }))
      .toContain('*');
    expect(formatChange(1.234)).toBe('+1.23%');
    expect(formatChange(-2.5)).toBe('-2.50%');
    expect(formatChange(undefined)).toBe('—');
  });
});

describe('chart appearance settings', () => {
  it('validates defaults and maps CSS variables', () => {
    expect(validateAppearance(DEFAULT_APPEARANCE)).toEqual(DEFAULT_APPEARANCE);
    expect(appearanceToCssVars(DEFAULT_APPEARANCE)['--up']).toBe(DEFAULT_APPEARANCE.up);
    expect(appearanceToCssVars({ ...DEFAULT_APPEARANCE, showGrid: false })['--grid-visible']).toBe('0');
  });

  it('rejects invalid colours, scales or crosshair modes', () => {
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, up: 'red' })).toBeNull();
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, scaleMode: 'bogus' })).toBeNull();
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, crosshairMode: 'none' })).toBeNull();
    expect(validateAppearance(null)).toBeNull();
  });
});
