import type {
  AnyTimeframe, Bar, ChartLayout, ChartPaneState, ChartType, Drawing, DrawingAnchor, DrawingStyle,
  FeedState, LayoutKind, PriceScale, PriceScaleMode, StudyInstance, SymbolInfo,
  Timeframe, TimeframeUnit, Watchlist, WatchlistEntry, WorkspaceDocument, WorkspacePreferences,
} from '../shared/types.js';
import { paneCount } from './layout.js';

/** Pure workspace defaults, defensive validation and immutable updates. */

export const WORKSPACE_VERSION = 1;

export const DEFAULT_SYMBOL: SymbolInfo = {
  symbol: 'BTCUSDT',
  description: 'Bitcoin / Tether',
  venue: 'BINANCE',
  market: 'spot',
  tickSize: 0.01,
};

/** Offline symbol metadata only; never real venue quotes or market data. */
export const DEFAULT_CATALOG: readonly SymbolInfo[] = [
  DEFAULT_SYMBOL,
  { symbol: 'ETHUSDT', description: 'Ethereum / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 },
  { symbol: 'SOLUSDT', description: 'Solana / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 },
  { symbol: 'BNBUSDT', description: 'BNB / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 },
  { symbol: 'XRPUSDT', description: 'XRP / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.0001 },
  { symbol: 'DOGEUSDT', description: 'Dogecoin / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.00001 },
  { symbol: 'BTC-USD', description: 'Bitcoin / US Dollar', venue: 'COINBASE', market: 'spot', tickSize: 0.01 },
  { symbol: 'ETH-USD', description: 'Ethereum / US Dollar', venue: 'COINBASE', market: 'spot', tickSize: 0.01 },
  { symbol: 'BTCUSD', description: 'Bitcoin / US Dollar Perpetual', venue: 'HYPERLIQUID', market: 'perp', tickSize: 0.1 },
  { symbol: 'BTC-PERP', description: 'Bitcoin Perpetual', venue: 'DERIBIT', market: 'perp', tickSize: 0.5 },
  { symbol: 'ETH-PERP', description: 'Ethereum Perpetual', venue: 'DERIBIT', market: 'perp', tickSize: 0.05 },
  { symbol: 'BTCUSDT', description: 'Bitcoin / Tether Perpetual', venue: 'BYBIT', market: 'perp', tickSize: 0.1 },
];

export const DEFAULT_TIMEFRAME: Timeframe = { id: '1m', value: 1, unit: 'minutes' };

export const DEFAULT_PRICE_SCALE: PriceScale = { mode: 'regular', auto: true, invert: false };
export const DEFAULT_DRAWING_STYLE: DrawingStyle = {
  color: '#f0a948',
  lineWidth: 2,
  lineStyle: 'solid',
  opacity: 1,
};

const CHART_TYPES: readonly string[] = ['candles', 'hollow-candles', 'bars', 'line', 'area', 'heikin-ashi'];
const SCALE_MODES: readonly string[] = ['regular', 'log', 'percent', 'indexed'];
const LINE_STYLES: readonly string[] = ['solid', 'dashed', 'dotted'];
const TIMEFRAME_UNITS: readonly string[] = ['ticks', 'seconds', 'minutes', 'hours', 'days', 'weeks', 'months'];
const MARKETS: readonly string[] = ['spot', 'perp', 'future'];

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function finite(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function text(value: unknown): value is string {
  return typeof value === 'string';
}

export function createPane(id: string, symbol: SymbolInfo = DEFAULT_SYMBOL): ChartPaneState {
  return {
    id,
    symbol,
    timeframe: DEFAULT_TIMEFRAME,
    chartType: 'candles',
    volume: true,
    priceScale: DEFAULT_PRICE_SCALE,
    studies: [],
    drawings: [],
  };
}

export function createDefaultWorkspace(): WorkspaceDocument {
  const pane = createPane('pane-1');
  const layout: ChartLayout = {
    id: 'layout-default',
    name: 'Default',
    kind: '1',
    panes: [pane],
    syncCrosshair: true,
  };
  const watchlist: Watchlist = {
    id: 'watchlist-default',
    name: 'Watchlist',
    entries: DEFAULT_CATALOG.slice(0, 6).map((entry) => ({ symbol: entry })),
  };
  const preferences: WorkspacePreferences = {
    theme: 'dark',
    feedStateVisible: true,
    showWatchlist: true,
    showDrawingToolbar: true,
    showRightPanel: true,
    showBottomPanel: false,
    bottomPanelHeight: 180,
  };
  return { version: WORKSPACE_VERSION, activeLayoutId: layout.id, layouts: [layout], watchlists: [watchlist], preferences };
}

function parseSymbolInfo(raw: unknown): SymbolInfo | null {
  if (!record(raw)) return null;
  if (!text(raw.symbol) || raw.symbol.length === 0 || raw.symbol.length > 64) return null;
  if (!text(raw.description) || raw.description.length > 160) return null;
  if (!text(raw.venue) || raw.venue.length === 0 || raw.venue.length > 40) return null;
  if (typeof raw.market !== 'string' || !MARKETS.includes(raw.market)) return null;
  const base: SymbolInfo = {
    symbol: raw.symbol,
    description: raw.description,
    venue: raw.venue,
    market: raw.market as SymbolInfo['market'],
  };
  return raw.tickSize === undefined
    ? base
    : finite(raw.tickSize) && raw.tickSize > 0
      ? { ...base, tickSize: raw.tickSize }
      : null;
}

function parseTimeframe(raw: unknown): AnyTimeframe | null {
  if (!record(raw) || !text(raw.id) || !finite(raw.value) || raw.value < 1 || raw.value > 1000) return null;
  if (raw.unit === 'ranges') return { id: raw.id.slice(0, 16), value: Math.floor(raw.value), unit: 'ranges' };
  if (typeof raw.unit !== 'string' || !TIMEFRAME_UNITS.includes(raw.unit)) return null;
  return { id: raw.id.slice(0, 16), value: Math.floor(raw.value), unit: raw.unit as TimeframeUnit };
}

function parsePriceScale(raw: unknown): PriceScale | null {
  if (!record(raw) || typeof raw.mode !== 'string' || !SCALE_MODES.includes(raw.mode)) return null;
  if (typeof raw.auto !== 'boolean' || typeof raw.invert !== 'boolean') return null;
  const base: PriceScale = { mode: raw.mode as PriceScaleMode, auto: raw.auto, invert: raw.invert };
  return raw.lockedBarSpacing === undefined
    ? base
    : finite(raw.lockedBarSpacing) && raw.lockedBarSpacing > 0
      ? { ...base, lockedBarSpacing: raw.lockedBarSpacing }
      : null;
}

function parseDrawingStyle(raw: unknown): DrawingStyle | null {
  if (!record(raw) || !text(raw.color) || !/^#[0-9a-fA-F]{6}$/.test(raw.color)) return null;
  if (!finite(raw.lineWidth) || raw.lineWidth < 1 || raw.lineWidth > 16) return null;
  if (typeof raw.lineStyle !== 'string' || !LINE_STYLES.includes(raw.lineStyle)) return null;
  if (!finite(raw.opacity) || raw.opacity < 0 || raw.opacity > 1) return null;
  let style: DrawingStyle = {
    color: raw.color,
    lineWidth: Math.floor(raw.lineWidth),
    lineStyle: raw.lineStyle as DrawingStyle['lineStyle'],
    opacity: raw.opacity,
  };
  if (raw.fontSize !== undefined) {
    if (!finite(raw.fontSize) || raw.fontSize < 6 || raw.fontSize > 96) return null;
    style = { ...style, fontSize: Math.floor(raw.fontSize) };
  }
  if (raw.text !== undefined) {
    if (!text(raw.text) || raw.text.length > 2000) return null;
    style = { ...style, text: raw.text };
  }
  return style;
}

function parseDrawing(raw: unknown): Drawing | null {
  if (!record(raw) || !text(raw.id) || !text(raw.tool) || !Array.isArray(raw.anchors)) return null;
  if (raw.anchors.length > 64) return null;
  const anchors: DrawingAnchor[] = [];
  for (const anchor of raw.anchors) {
    if (!record(anchor) || !finite(anchor.time) || !finite(anchor.price)) return null;
    anchors.push({ time: anchor.time, price: anchor.price });
  }
  const style = parseDrawingStyle(raw.style);
  if (!style) return null;
  let drawing: Drawing = { id: raw.id.slice(0, 64), tool: raw.tool.slice(0, 64), anchors, style };
  if (raw.symbol !== undefined) {
    if (!text(raw.symbol) || raw.symbol.length > 64) return null;
    drawing = { ...drawing, symbol: raw.symbol };
  }
  if (raw.locked !== undefined) {
    if (typeof raw.locked !== 'boolean') return null;
    drawing = { ...drawing, locked: raw.locked };
  }
  if (raw.hidden !== undefined) {
    if (typeof raw.hidden !== 'boolean') return null;
    drawing = { ...drawing, hidden: raw.hidden };
  }
  if (raw.zIndex !== undefined) {
    if (!finite(raw.zIndex)) return null;
    drawing = { ...drawing, zIndex: raw.zIndex };
  }
  return drawing;
}

function parseStudy(raw: unknown): StudyInstance | null {
  if (!record(raw) || !text(raw.id) || !text(raw.pluginId)) return null;
  if (raw.pane !== 'overlay' && !(finite(raw.pane) && raw.pane >= 0 && raw.pane <= 16)) return null;
  if (!record(raw.inputs) || !record(raw.styles) || typeof raw.visible !== 'boolean') return null;
  const inputs: Record<string, number | boolean | string> = {};
  for (const [key, value] of Object.entries(raw.inputs)) {
    if (key.length > 64) return null;
    if (typeof value === 'string' && value.length <= 512) inputs[key] = value;
    else if (typeof value === 'boolean') inputs[key] = value;
    else if (finite(value)) inputs[key] = value;
    else return null;
  }
  const styles: Record<string, string> = {};
  for (const [key, value] of Object.entries(raw.styles)) {
    if (key.length > 64 || !text(value) || value.length > 128) return null;
    styles[key] = value;
  }
  return {
    id: raw.id.slice(0, 64),
    pluginId: raw.pluginId.slice(0, 64),
    pane: raw.pane === 'overlay' ? 'overlay' : Math.floor(raw.pane),
    inputs,
    styles,
    visible: raw.visible,
  };
}

function parseChartType(raw: unknown): ChartType | null {
  return typeof raw === 'string' && CHART_TYPES.includes(raw) ? raw as ChartType : null;
}

function parsePane(raw: unknown): ChartPaneState | null {
  if (!record(raw) || !text(raw.id) || typeof raw.volume !== 'boolean') return null;
  const symbol = parseSymbolInfo(raw.symbol);
  const timeframe = parseTimeframe(raw.timeframe);
  const chartType = parseChartType(raw.chartType);
  const priceScale = parsePriceScale(raw.priceScale);
  if (!symbol || !timeframe || !chartType || !priceScale) return null;
  if (!Array.isArray(raw.studies) || raw.studies.length > 64) return null;
  if (!Array.isArray(raw.drawings) || raw.drawings.length > 500) return null;
  const studies: StudyInstance[] = [];
  for (const item of raw.studies) {
    const parsed = parseStudy(item);
    if (!parsed) return null;
    studies.push(parsed);
  }
  const drawings: Drawing[] = [];
  for (const item of raw.drawings) {
    const parsed = parseDrawing(item);
    if (!parsed) return null;
    drawings.push(parsed);
  }
  return { id: raw.id.slice(0, 64), symbol, timeframe, chartType, volume: raw.volume, priceScale, studies, drawings };
}

function parseLayout(raw: unknown): ChartLayout | null {
  if (!record(raw) || !text(raw.id) || !text(raw.name) || typeof raw.syncCrosshair !== 'boolean') return null;
  if (!Array.isArray(raw.panes)) return null;
  const kind = raw.kind;
  if (kind !== '1' && kind !== '2-v' && kind !== '2-h' && kind !== '2x2') return null;
  const expected = paneCount(kind);
  if (raw.panes.length !== expected) return null;
  const panes: ChartPaneState[] = [];
  for (let index = 0; index < expected; index++) {
    const parsed = parsePane(raw.panes[index]);
    if (!parsed) return null;
    panes.push({ ...parsed });
  }
  return { id: raw.id.slice(0, 64), name: raw.name.slice(0, 80), kind, panes, syncCrosshair: raw.syncCrosshair };
}

function parseWatchlist(raw: unknown): Watchlist | null {
  if (!record(raw) || !text(raw.id) || !text(raw.name) || !Array.isArray(raw.entries)) return null;
  if (raw.entries.length > 500) return null;
  const entries: WatchlistEntry[] = [];
  for (const item of raw.entries) {
    if (!record(item)) return null;
    const symbol = parseSymbolInfo(item.symbol);
    if (!symbol) return null;
    let entry: WatchlistEntry = { symbol };
    if (item.lastPrice !== undefined) {
      if (!finite(item.lastPrice) || item.lastPrice < 0) return null;
      entry = { ...entry, lastPrice: item.lastPrice };
    }
    if (item.changePercent !== undefined) {
      if (!finite(item.changePercent)) return null;
      entry = { ...entry, changePercent: item.changePercent };
    }
    entries.push(entry);
  }
  return { id: raw.id.slice(0, 64), name: raw.name.slice(0, 80), entries };
}

/** Validate an untrusted persisted document; returns null when corrupt. */
export function validateWorkspaceDocument(raw: unknown): WorkspaceDocument | null {
  if (!record(raw) || raw.version !== WORKSPACE_VERSION) return null;
  if (!text(raw.activeLayoutId) || !Array.isArray(raw.layouts) || raw.layouts.length === 0 || raw.layouts.length > 32) return null;
  if (!Array.isArray(raw.watchlists) || raw.watchlists.length > 32) return null;
  const preferences = raw.preferences;
  if (!record(preferences) || preferences.theme !== 'dark') return null;
  if (typeof preferences.feedStateVisible !== 'boolean' ||
      typeof preferences.showWatchlist !== 'boolean' ||
      typeof preferences.showDrawingToolbar !== 'boolean') return null;
  const layouts: ChartLayout[] = [];
  for (const item of raw.layouts) {
    const parsed = parseLayout(item);
    if (!parsed) return null;
    layouts.push(parsed);
  }
  if (!layouts.some((layout) => layout.id === raw.activeLayoutId)) return null;
  const watchlists: Watchlist[] = [];
  for (const item of raw.watchlists) {
    const parsed = parseWatchlist(item);
    if (!parsed) return null;
    watchlists.push(parsed);
  }
  const cleanPreferences: WorkspacePreferences = {
    theme: 'dark',
    feedStateVisible: preferences.feedStateVisible,
    showWatchlist: preferences.showWatchlist,
    showDrawingToolbar: preferences.showDrawingToolbar,
    showRightPanel: typeof preferences.showRightPanel === 'boolean' ? preferences.showRightPanel : true,
    showBottomPanel: typeof preferences.showBottomPanel === 'boolean' ? preferences.showBottomPanel : false,
    bottomPanelHeight: typeof preferences.bottomPanelHeight === 'number' &&
      Number.isFinite(preferences.bottomPanelHeight) &&
      preferences.bottomPanelHeight >= 100 && preferences.bottomPanelHeight <= 360
      ? preferences.bottomPanelHeight : 180,
  };
  return {
    version: WORKSPACE_VERSION,
    activeLayoutId: raw.activeLayoutId,
    layouts,
    watchlists,
    preferences: cleanPreferences,
  };
}

/** Stable key for a watchlist entry: venue + symbol, never symbol alone. */
export function symbolKey(symbol: SymbolInfo): string {
  return `${symbol.symbol.toUpperCase()}@${symbol.venue.toUpperCase()}`;
}

/** Remove exactly one watchlist entry by venue+symbol key, leaving other venues intact. */
export function removeWatchlistEntry(doc: WorkspaceDocument, key: string): WorkspaceDocument {
  return {
    ...doc,
    watchlists: doc.watchlists.map((list) => ({
      ...list,
      entries: list.entries.filter((entry) => symbolKey(entry.symbol) !== key),
    })),
  };
}

export function activeLayout(doc: WorkspaceDocument): ChartLayout {
  return doc.layouts.find((layout) => layout.id === doc.activeLayoutId) ?? doc.layouts[0] ?? createDefaultWorkspace().layouts[0]!;
}

/** Switch the active layout's grid, preserving pane state and cloning for new panes. */
export function setLayoutKind(doc: WorkspaceDocument, kind: LayoutKind): WorkspaceDocument {
  const count = paneCount(kind);
  const layouts = doc.layouts.map((layout) => {
    if (layout.id !== doc.activeLayoutId || layout.kind === kind) return layout;
    const first = layout.panes[0] ?? createPane('pane-1');
    const panes: ChartPaneState[] = [];
    for (let index = 0; index < count; index++) {
      const existing = layout.panes[index];
      panes.push(existing ? { ...existing } : { ...first, id: `pane-${index + 1}` });
    }
    return { ...layout, kind, panes };
  });
  return { ...doc, layouts };
}

export function updatePane(
  doc: WorkspaceDocument,
  index: number,
  update: (pane: ChartPaneState) => ChartPaneState,
): WorkspaceDocument {
  return {
    ...doc,
    layouts: doc.layouts.map((layout) => {
      if (layout.id !== doc.activeLayoutId) return layout;
      const panes = layout.panes.map((pane, paneIndex) => paneIndex === index ? update(pane) : pane);
      return { ...layout, panes };
    }),
  };
}

export function cloneDocument(doc: WorkspaceDocument): WorkspaceDocument {
  return JSON.parse(JSON.stringify(doc)) as WorkspaceDocument;
}

/** Feed states shown verbatim in the status chip; never relabel stale as live. */
export const FEED_STATES: readonly FeedState[] = [
  'DEMO', 'CONNECTING', 'LIVE', 'RECONNECTING', 'STALE', 'DELAYED', 'OFFLINE', 'ERROR',
];

export function isFeedState(value: string): value is FeedState {
  return (FEED_STATES as readonly string[]).includes(value);
}

export function formatOhlc(bar: Bar | undefined): string {
  if (!bar) return 'O —  H —  L —  C —';
  return `O ${formatPrice(bar.open)}  H ${formatPrice(bar.high)}  L ${formatPrice(bar.low)}  C ${formatPrice(bar.close)}${bar.forming ? ' *' : ''}`;
}

export function formatPrice(value: number): string {
  if (!Number.isFinite(value)) return '—';
  const abs = Math.abs(value);
  const digits = abs >= 1000 ? 2 : abs >= 1 ? 4 : 6;
  return value.toFixed(digits);
}

export function formatChange(percent: number | undefined): string {
  if (percent === undefined || !Number.isFinite(percent)) return '—';
  const sign = percent > 0 ? '+' : '';
  return `${sign}${percent.toFixed(2)}%`;
}
