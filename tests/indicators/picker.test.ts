import { describe, expect, it } from 'vitest';
import {
  buildPickerGroups, defaultIndicatorPreferences, filterPickerPlugins, INDICATOR_PREFS_FILE,
  IndicatorPreferencesStore, parseIndicatorPreferences, pluginCategory, recordUsage,
  serializeIndicatorPreferences, toggleFavorite, type IndicatorPrefsBridge, type IndicatorPickerPlugin,
} from '../../src/indicators/picker.js';
import { builtinPlugins } from '../../src/indicators/builtins.js';

const plugins: IndicatorPickerPlugin[] = [
  ...builtinPlugins().map((p) => ({
    id: p.id, name: p.name, pane: p.pane,
    ...(p.category === undefined ? {} : { category: p.category }),
    ...(p.description === undefined ? {} : { description: p.description }),
  })),
  { id: 'script-javascript-11111111', name: 'My JS Oscillator', pane: 'pane', description: 'custom script' },
  { id: 'pine-22222222', name: 'Pine Trend', pane: 'overlay' },
  { id: 'mystery', name: 'Mystery Study', pane: 'overlay', category: 'Experimental' },
];

function memoryBridge(initial: Record<string, string> = {}): IndicatorPrefsBridge & { readonly files: Map<string, string> } {
  const files = new Map<string, string>(Object.entries(initial));
  return {
    files,
    async readWorkspaceFile(path) {
      const value = files.get(path);
      if (value === undefined) throw new Error(`ENOENT: ${path}`);
      return value;
    },
    async writeWorkspaceFile(path, content) {
      files.set(path, content);
    },
  };
}

describe('indicator categories', () => {
  it('classifies every built-in into the documented picker categories', () => {
    const groups = new Map<string, string[]>();
    for (const plugin of builtinPlugins()) {
      const category = pluginCategory(plugin);
      groups.set(category, [...(groups.get(category) ?? []), plugin.id]);
    }
    expect(groups.get('Moving Averages')).toEqual(expect.arrayContaining(['sma', 'ema', 'wma', 'hma', 'vwma', 'vwap', 'session-vwap']));
    expect(groups.get('Volatility')).toEqual(expect.arrayContaining(['bollinger', 'keltner', 'donchian', 'supertrend', 'atr']));
    expect(groups.get('Momentum')).toEqual(expect.arrayContaining(['rsi', 'macd', 'stochastic', 'stoch-rsi', 'cci', 'williams-r', 'roc']));
    expect(groups.get('Trend')).toEqual(expect.arrayContaining(['ichimoku', 'adx']));
    expect(groups.get('Volume')).toEqual(expect.arrayContaining(['volume', 'obv', 'mfi']));
    expect(builtinPlugins().every((p) => pluginCategory(p) !== 'Other')).toBe(true);
    expect(pluginCategory({ id: 'mystery' })).toBe('Other');
  });

  it('routes scripts to Custom / Scripts and classifies overlay vs pane studies', () => {
    expect(pluginCategory(plugins.find((p) => p.id === 'script-javascript-11111111') as IndicatorPickerPlugin)).toBe('Custom / Scripts');
    expect(pluginCategory(plugins.find((p) => p.id === 'pine-22222222') as IndicatorPickerPlugin)).toBe('Custom / Scripts');
    expect(pluginCategory({ id: 'python-abc', category: 'Trend' })).toBe('Custom / Scripts');
    const byId = new Map(plugins.map((p) => [p.id, p]));
    for (const overlay of ['sma', 'ema', 'bollinger', 'keltner', 'donchian', 'supertrend', 'ichimoku', 'vwap', 'session-vwap', 'vwma', 'wma', 'hma']) {
      expect(byId.get(overlay)?.pane, overlay).toBe('overlay');
    }
    for (const pane of ['rsi', 'macd', 'atr', 'stochastic', 'volume', 'stoch-rsi', 'adx', 'obv', 'cci', 'williams-r', 'roc', 'mfi']) {
      expect(byId.get(pane)?.pane, pane).toBe('pane');
    }
  });
});

describe('picker filtering and grouping', () => {
  it('matches tokens against id, name, category and description', () => {
    expect(filterPickerPlugins(plugins, '').length).toBe(plugins.length);
    expect(filterPickerPlugins(plugins, 'keltner').map((p) => p.id)).toEqual(['keltner']);
    expect(filterPickerPlugins(plugins, 'KELT').map((p) => p.id)).toEqual(['keltner']);
    expect(filterPickerPlugins(plugins, 'williams').map((p) => p.id)).toEqual(['williams-r']);
    expect(filterPickerPlugins(plugins, 'custom / scripts').map((p) => p.id)).toEqual(['script-javascript-11111111', 'pine-22222222']);
    // Description text is searchable: Keltner's description mentions ATR.
    expect(filterPickerPlugins(plugins, 'atr').map((p) => p.id)).toEqual(expect.arrayContaining(['atr', 'keltner']));
    // Multiple tokens are ANDed.
    expect(filterPickerPlugins(plugins, 'moving average').map((p) => p.id)).toEqual(expect.arrayContaining(['sma', 'ema', 'wma', 'hma', 'vwma']));
    expect(filterPickerPlugins(plugins, 'keltner volume')).toEqual([]);
    expect(filterPickerPlugins(plugins, 'zzz-no-match')).toEqual([]);
  });

  it('orders Favorites, Recent and then categories by usage and name', () => {
    let prefs = defaultIndicatorPreferences();
    prefs = toggleFavorite(prefs, 'rsi');
    prefs = toggleFavorite(prefs, 'ichimoku');
    prefs = recordUsage(prefs, 'ema');
    prefs = recordUsage(prefs, 'ema');
    prefs = recordUsage(prefs, 'sma');
    prefs = recordUsage(prefs, 'rsi');
    const groups = buildPickerGroups(plugins, prefs, '');
    expect(groups[0]?.key).toBe('favorites');
    expect(groups[0]?.plugins.map((p) => p.id)).toEqual(['rsi', 'ichimoku']);
    expect(groups[1]?.key).toBe('recent');
    expect(groups[1]?.plugins.map((p) => p.id)).toEqual(['sma', 'ema']);
    const moving = groups.find((g) => g.title === 'Moving Averages');
    expect(moving?.plugins.some((p) => p.id === 'rsi' || p.id === 'ema' || p.id === 'sma')).toBe(false);
    expect(moving?.plugins.map((p) => p.id)).toEqual(expect.arrayContaining(['wma', 'hma', 'vwma', 'vwap', 'session-vwap']));
    // Remaining plugins appear exactly once across all groups when not searching.
    const allIds = groups.flatMap((g) => g.plugins.map((p) => p.id));
    expect(new Set(allIds).size).toBe(allIds.length);
    expect(allIds.length).toBe(plugins.length);
    // Category groups follow the documented order; unknown categories go before Custom / Scripts.
    const titles = groups.map((g) => g.title);
    expect(titles.indexOf('Moving Averages')).toBeLessThan(titles.indexOf('Volatility'));
    expect(titles.indexOf('Trend')).toBeLessThan(titles.indexOf('Volume'));
    expect(titles.indexOf('Experimental')).toBeLessThan(titles.indexOf('Custom / Scripts'));
  });

  it('groups search results by category with favorites ranked first', () => {
    let prefs = defaultIndicatorPreferences();
    prefs = toggleFavorite(prefs, 'stoch-rsi');
    const groups = buildPickerGroups(plugins, prefs, 'stoch');
    expect(groups.map((g) => g.title)).toEqual(['Momentum']);
    expect(groups[0]?.plugins.map((p) => p.id)).toEqual(['stoch-rsi', 'stochastic']);
    const scriptGroups = buildPickerGroups(plugins, prefs, 'script');
    expect(scriptGroups.map((g) => g.title)).toEqual(['Custom / Scripts']);
    expect(scriptGroups[0]?.plugins.map((p) => p.id)).toEqual(['script-javascript-11111111', 'pine-22222222']);
    const oscillator = buildPickerGroups(plugins, prefs, 'oscillator');
    expect(oscillator.map((g) => g.title)).toEqual(['Momentum', 'Custom / Scripts']);
    expect(oscillator[0]?.plugins.map((p) => p.id)).toEqual(['stochastic']);
    expect(oscillator[1]?.plugins.map((p) => p.id)).toEqual(['script-javascript-11111111']);
  });

  it('orders non-favorite, non-recent category entries by usage count then name', () => {
    let prefs = defaultIndicatorPreferences();
    prefs = recordUsage(prefs, 'williams-r');
    prefs = recordUsage(prefs, 'williams-r');
    prefs = recordUsage(prefs, 'roc');
    // Push both out of the 8-slot Recent list while keeping their usage counts.
    for (let i = 0; i < 8; i++) prefs = recordUsage(prefs, `other-${i}`);
    expect(prefs.recent).not.toContain('williams-r');
    const momentum = buildPickerGroups(plugins, prefs, '').find((g) => g.title === 'Momentum');
    const order = momentum?.plugins.map((p) => p.id) ?? [];
    expect(order.slice(0, 3)).toEqual(['williams-r', 'roc', 'cci']);
  });
});

describe('preferences model and persistence', () => {
  it('toggles favorites with a cap and trims invalid ids', () => {
    let prefs = defaultIndicatorPreferences();
    prefs = toggleFavorite(prefs, 'sma');
    prefs = toggleFavorite(prefs, 'rsi');
    expect(prefs.favorites).toEqual(['sma', 'rsi']);
    prefs = toggleFavorite(prefs, 'sma');
    expect(prefs.favorites).toEqual(['rsi']);
    expect(toggleFavorite(prefs, '   ').favorites).toEqual(['rsi']);
    let full = prefs;
    for (let i = 0; i < 130; i++) full = toggleFavorite(full, `id-${i}`);
    expect(full.favorites.length).toBe(100);
  });

  it('records usage counts and recent items (deduped, newest first, capped at 8)', () => {
    let prefs = defaultIndicatorPreferences();
    for (let i = 0; i < 12; i++) prefs = recordUsage(prefs, `p${i}`);
    prefs = recordUsage(prefs, 'p5');
    expect(prefs.recent[0]).toBe('p5');
    expect(prefs.recent.length).toBe(8);
    expect(new Set(prefs.recent).size).toBe(8);
    expect(prefs.usage['p5']).toBe(2);
    expect(recordUsage(prefs, '')).toBe(prefs);
  });

  it('parses valid prefs and degrades corrupt or hostile JSON to defaults', () => {
    expect(parseIndicatorPreferences('{not json')).toEqual(defaultIndicatorPreferences());
    expect(parseIndicatorPreferences('null')).toEqual(defaultIndicatorPreferences());
    expect(parseIndicatorPreferences('[]')).toEqual(defaultIndicatorPreferences());
    expect(parseIndicatorPreferences('"text"')).toEqual(defaultIndicatorPreferences());
    expect(parseIndicatorPreferences(42)).toEqual(defaultIndicatorPreferences());
    const parsed = parseIndicatorPreferences(JSON.stringify({
      version: 99,
      favorites: ['sma', 'sma', 7, '', 'rsi'],
      recent: ['ema', null, 'ema'],
      usage: { sma: 3, rsi: -2, bad: 'x', ema: 1.9 },
    }));
    expect(parsed).toEqual({ version: 1, favorites: ['sma', 'rsi'], recent: ['ema'], usage: { sma: 3, ema: 1 } });
    const round = parseIndicatorPreferences(serializeIndicatorPreferences({ version: 1, favorites: ['a'], recent: ['b'], usage: { a: 2 } }));
    expect(round).toEqual({ version: 1, favorites: ['a'], recent: ['b'], usage: { a: 2 } });
  });

  it('persists favorites and recents in indicator-prefs.json across store instances', async () => {
    const bridge = memoryBridge();
    const store = new IndicatorPreferencesStore(bridge);
    await store.load();
    expect(store.snapshot()).toEqual(defaultIndicatorPreferences());
    await store.toggleFavorite('keltner');
    await store.recordUse('keltner');
    await store.recordUse('adx');
    await store.flush();
    expect(bridge.files.has(INDICATOR_PREFS_FILE)).toBe(true);
    const saved = JSON.parse(bridge.files.get(INDICATOR_PREFS_FILE) ?? '{}') as Record<string, unknown>;
    expect(saved['favorites']).toEqual(['keltner']);
    expect(saved['recent']).toEqual(['adx', 'keltner']);
    expect(saved['usage']).toEqual({ keltner: 1, adx: 1 });

    // Simulated restart: a fresh store reads the persisted file.
    const restarted = new IndicatorPreferencesStore(bridge);
    await restarted.load();
    expect(restarted.isFavorite('keltner')).toBe(true);
    expect(restarted.snapshot().recent).toEqual(['adx', 'keltner']);
    await restarted.toggleFavorite('keltner');
    await restarted.flush();
    expect(JSON.parse(bridge.files.get(INDICATOR_PREFS_FILE) ?? '{}')['favorites']).toEqual([]);
  });

  it('handles corrupt files, read failures and write failures without throwing', async () => {
    const corrupt = memoryBridge({ [INDICATOR_PREFS_FILE]: '{broken' });
    const fromCorrupt = new IndicatorPreferencesStore(corrupt);
    await fromCorrupt.load();
    expect(fromCorrupt.snapshot()).toEqual(defaultIndicatorPreferences());
    await fromCorrupt.toggleFavorite('sma');
    await fromCorrupt.flush();
    expect(JSON.parse(corrupt.files.get(INDICATOR_PREFS_FILE) ?? '{}')['favorites']).toEqual(['sma']);

    const failingRead: IndicatorPrefsBridge = {
      readWorkspaceFile: async () => { throw new Error('EACCES'); },
      writeWorkspaceFile: async () => { throw new Error('EACCES'); },
    };
    const store = new IndicatorPreferencesStore(failingRead);
    await expect(store.toggleFavorite('rsi')).resolves.toMatchObject({ favorites: ['rsi'] });
    await expect(store.flush()).resolves.toBeUndefined();

    const memoryOnly = new IndicatorPreferencesStore(undefined);
    await memoryOnly.load();
    await memoryOnly.toggleFavorite('ema');
    expect(memoryOnly.snapshot().favorites).toEqual(['ema']);
  });
});
