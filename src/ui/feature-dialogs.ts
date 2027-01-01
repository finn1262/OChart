import type { Bar, ChartLayout, ChartPaneState, LayoutKind, SymbolInfo, Timeframe, WorkspaceDocument } from '../shared/types.js';
import type { OChartBridge } from '../shared/contracts.js';
import { parseCsvImport, parseJsonImport } from '../data/adapters/catalog.js';
import type { ImportOptions, ImportResult } from '../data/adapters/catalog.js';
import { validateBar } from '../data/aggregation.js';
import { clampSplit, isLayoutKind, paneCount } from './layout.js';
import type { Split } from './layout.js';
import { createDefaultWorkspace } from './workspace.js';

/**
 * Phase 2D UI-ready feature helpers: CSV/JSON import/export, workspace migration
 * and layout linking. Pure helpers have no DOM dependency so they can be tested
 * under the node runner; dialog components are appended below.
 */

/** Optional main-process extensions the integrator exposes on `window.ochart`. */
export interface FeatureBridge {
  readonly readImportFile?: (filePath: string) => Promise<string>;
  readonly writeExportFile?: (filePath: string, content: string) => Promise<void>;
  readonly workspaceStatus?: () => Promise<{ readonly warnings: readonly string[] }>;
}

export type ImportExportBridge = OChartBridge & FeatureBridge;

export type ImportExportFormat = 'csv' | 'json';
const MAX_EXPORT_BYTES = 32 * 1024 * 1024;
export const LAYOUT_LINKS_FILE = 'layout-links.json';

export interface WorkspaceImportResult {
  readonly document: WorkspaceDocument | null;
  readonly warnings: readonly string[];
}

/** Persisted, sanitized layout linking settings (sidecar to the workspace document). */
export interface LayoutLinkSettings {
  readonly linkSymbols: boolean;
  readonly linkTimeframes: boolean;
  readonly splits: Readonly<Record<string, Split>>;
}

export const DEFAULT_LAYOUT_LINKS: LayoutLinkSettings = Object.freeze({
  linkSymbols: false,
  linkTimeframes: false,
  splits: Object.freeze({}),
});

const IMPORT_EXTENSIONS: ReadonlySet<string> = new Set(['.csv', '.json', '.txt']);

/** Validates an absolute file path chosen through the OS file dialog. */
function isAbsolutePath(value: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(value) || value.startsWith('/') || value.startsWith('\\\\');
}

function pathExtension(value: string): string {
  const base = value.split(/[\\/]/).pop() ?? '';
  const dot = base.lastIndexOf('.');
  return dot >= 0 ? base.slice(dot).toLowerCase() : '';
}

export function validateImportExportPath(filePath: unknown, extensions: ReadonlySet<string> = IMPORT_EXTENSIONS): string {
  if (typeof filePath !== 'string' || filePath.length === 0 || filePath.length > 4096
    || filePath.includes('\0') || !isAbsolutePath(filePath)) {
    throw new Error('Invalid file path');
  }
  if (!extensions.has(pathExtension(filePath))) throw new Error('Unsupported file extension');
  return filePath;
}

export function detectImportFormat(filePath: string): ImportExportFormat | null {
  const lower = filePath.toLowerCase();
  if (lower.endsWith('.csv') || lower.endsWith('.txt')) return 'csv';
  if (lower.endsWith('.json')) return 'json';
  return null;
}

/** Parses untrusted CSV/JSON text with the existing quarantining parsers. */
export function parseImportText(text: string, format: ImportExportFormat, options: ImportOptions = {}): ImportResult {
  return format === 'csv' ? parseCsvImport(text, options) : parseJsonImport(text, options);
}

function escapeCsvCell(value: string): string {
  return /[",\r\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
}

/** Serializes validated closed bars to CSV or JSON (no forming bars in exports). */
export function serializeBars(bars: readonly Bar[], format: ImportExportFormat): string {
  for (let i = 0; i < bars.length; i++) validateBar(bars[i] as Bar, i);
  if (format === 'json') return JSON.stringify({ version: 1, bars }, null, 2);
  const lines = ['time,open,high,low,close,volume'];
  for (const bar of bars) {
    lines.push([bar.time, bar.open, bar.high, bar.low, bar.close, bar.volume].map(String).map(escapeCsvCell).join(','));
  }
  return `${lines.join('\n')}\n`;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function finite(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function cloneDefaultWorkspace(): WorkspaceDocument {
  return structuredClone(createDefaultWorkspace());
}

/**
 * Validates a v1 workspace document and normalizes known fields. Malformed
 * records are quarantined (returns null + warning) rather than crashing.
 */
export function normalizeWorkspaceDocument(raw: unknown): WorkspaceImportResult {
  if (!isRecord(raw)) return { document: null, warnings: ['Workspace is not a JSON object'] };
  const version = raw.version === undefined ? 0 : raw.version;
  if (version === 0) return migrateWorkspaceV0(raw);
  if (version !== 1) return { document: null, warnings: [`Unsupported workspace version ${String(version)}`] };
  const defaults = cloneDefaultWorkspace();
  const warnings: string[] = [];
  if (!Array.isArray(raw.layouts) || raw.layouts.length === 0 || raw.layouts.length > 32) {
    return { document: null, warnings: ['Workspace layouts are missing or invalid'] };
  }
  const layouts: ChartLayout[] = [];
  for (const item of raw.layouts) {
    if (!isRecord(item) || typeof item.id !== 'string' || !isLayoutKind(item.kind)
      || !Array.isArray(item.panes) || item.panes.length !== paneCount(item.kind)) {
      warnings.push('Dropped an invalid layout record');
      continue;
    }
    const panes: ChartPaneState[] = [];
    for (const pane of item.panes) {
      if (!isRecord(pane) || !isRecord(pane.symbol) || !isRecord(pane.timeframe)
        || typeof pane.symbol.symbol !== 'string' || typeof pane.symbol.venue !== 'string'
        || !finite(pane.timeframe.value) || typeof pane.timeframe.unit !== 'string') {
        warnings.push('Dropped an invalid pane in layout');
        continue;
      }
      const base = defaults.layouts[0]?.panes[0];
      if (base === undefined) break;
      panes.push({
        ...base,
        id: typeof pane.id === 'string' ? pane.id.slice(0, 64) : `pane-${panes.length + 1}`,
        symbol: { ...base.symbol, symbol: pane.symbol.symbol.slice(0, 64), venue: pane.symbol.venue.slice(0, 40) },
        timeframe: {
          id: typeof pane.timeframe.id === 'string' ? pane.timeframe.id.slice(0, 16) : '1m',
          value: Math.floor(pane.timeframe.value),
          unit: pane.timeframe.unit as Timeframe['unit'],
        },
      });
    }
    if (panes.length === 0) {
      warnings.push('Dropped a layout with no valid panes');
      continue;
    }
    layouts.push({
      id: item.id.slice(0, 64),
      name: typeof item.name === 'string' ? item.name.slice(0, 80) : 'Imported layout',
      kind: item.kind as LayoutKind,
      panes: panes.slice(0, paneCount(item.kind as LayoutKind)),
      syncCrosshair: item.syncCrosshair === true,
    });
  }
  if (layouts.length === 0) return { document: null, warnings: [...warnings, 'No valid layouts in workspace'] };
  const activeLayoutId = typeof raw.activeLayoutId === 'string' && layouts.some((l) => l.id === raw.activeLayoutId)
    ? raw.activeLayoutId : (layouts[0] as ChartLayout).id;
  return {
    document: { ...defaults, activeLayoutId, layouts, watchlists: Array.isArray(raw.watchlists) ? defaults.watchlists : [] },
    warnings,
  };
}

/** Forward migration hook for v0 workspace documents (missing version field). */
export function migrateWorkspaceV0(raw: Record<string, unknown>): WorkspaceImportResult {
  const defaults = cloneDefaultWorkspace();
  const normalized = normalizeWorkspaceDocument({
    ...raw, version: 1, layouts: Array.isArray(raw.layouts) ? raw.layouts : defaults.layouts,
    activeLayoutId: raw.activeLayoutId ?? 'layout-imported',
  });
  if (normalized.document === null) {
    return { document: defaults, warnings: ['Legacy workspace was corrupt; loaded a fresh default workspace'] };
  }
  return { document: normalized.document, warnings: ['Migrated workspace from version 0 to version 1', ...normalized.warnings] };
}

/** Parses exported workspace JSON, migrating v0 or quarantining malformed input. */
export function parseWorkspaceImport(text: string): WorkspaceImportResult {
  if (text.length > MAX_EXPORT_BYTES) return { document: null, warnings: ['Workspace file exceeds 32 MiB limit'] };
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return { document: null, warnings: ['Malformed JSON: workspace quarantined'] };
  }
  const root = isRecord(raw) && isRecord(raw.document) && raw.format === 'ochart-workspace' ? raw.document : raw;
  return normalizeWorkspaceDocument(root);
}

/** Serializes a workspace document with an export envelope. */
export function serializeWorkspace(document: WorkspaceDocument): string {
  return JSON.stringify({ format: 'ochart-workspace', version: 1, document }, null, 2);
}

async function readBridgeFile(bridge: ImportExportBridge, filePath: string): Promise<string> {
  if (bridge.readImportFile !== undefined) return bridge.readImportFile(filePath);
  return bridge.readWorkspaceFile(filePath);
}

async function writeBridgeFile(bridge: ImportExportBridge, filePath: string, content: string): Promise<void> {
  if (new TextEncoder().encode(content).byteLength > MAX_EXPORT_BYTES) throw new Error('Export exceeds 32 MiB limit');
  if (bridge.writeExportFile !== undefined) return bridge.writeExportFile(filePath, content);
  return bridge.writeWorkspaceFile(filePath, content);
}

/** Opens an OS file dialog, reads the chosen CSV/JSON and returns parsed bars. */
export async function pickAndImportBars(
  bridge: ImportExportBridge,
  options: ImportOptions = {},
): Promise<{ readonly filePath: string; readonly result: ImportResult } | null> {
  const choice = await bridge.showOpenDialog([
    { name: 'Bar data', extensions: ['csv', 'json', 'txt'] },
  ]);
  const filePath = choice.filePaths?.[0];
  if (choice.canceled || filePath === undefined) return null;
  const format = detectImportFormat(filePath);
  if (format === null) throw new Error('Unsupported import file type (use .csv or .json)');
  const text = await readBridgeFile(bridge, filePath);
  return { filePath, result: parseImportText(text, format, options) };
}

/** Opens a save dialog and writes serialized bars. */
export async function pickAndExportBars(
  bridge: ImportExportBridge,
  bars: readonly Bar[],
  defaultName = 'ochart-bars',
  format: ImportExportFormat = 'csv',
): Promise<string | null> {
  const choice = await bridge.showSaveDialog(`${defaultName}.${format}`);
  const filePath = choice.filePath;
  if (choice.canceled || filePath === undefined) return null;
  await writeBridgeFile(bridge, filePath, serializeBars(bars, format));
  return filePath;
}

/** Opens a save dialog and writes the workspace document. */
export async function pickAndExportWorkspace(
  bridge: ImportExportBridge,
  document: WorkspaceDocument,
  defaultName = 'ochart-workspace',
): Promise<string | null> {
  const choice = await bridge.showSaveDialog(`${defaultName}.json`);
  const filePath = choice.filePath;
  if (choice.canceled || filePath === undefined) return null;
  await writeBridgeFile(bridge, filePath, serializeWorkspace(document));
  return filePath;
}

/** Opens a file dialog and imports/migrates a workspace document with warnings. */
export async function pickAndImportWorkspace(
  bridge: ImportExportBridge,
): Promise<{ readonly filePath: string; readonly result: WorkspaceImportResult } | null> {
  const choice = await bridge.showOpenDialog([{ name: 'Workspace', extensions: ['json'] }]);
  const filePath = choice.filePaths?.[0];
  if (choice.canceled || filePath === undefined) return null;
  const text = await readBridgeFile(bridge, filePath);
  return { filePath, result: parseWorkspaceImport(text) };
}

/** Returns quarantine warnings recorded by main when a corrupt workspace was isolated. */
export async function loadWorkspaceWarnings(bridge: ImportExportBridge): Promise<readonly string[]> {
  if (bridge.workspaceStatus === undefined) return [];
  try {
    const status = await bridge.workspaceStatus();
    return status.warnings;
  } catch {
    return [];
  }
}

export function normalizeSplitRatios(raw: unknown): Readonly<Record<string, Split>> {
  if (!isRecord(raw)) return {};
  const out: Record<string, Split> = {};
  for (const [key, value] of Object.entries(raw)) {
    if (key.length > 64 || !isRecord(value)) continue;
    out[key] = { x: clampSplit(Number(value.x)), y: clampSplit(Number(value.y)) };
  }
  return out;
}

export function parseLayoutLinks(text: string): LayoutLinkSettings {
  try {
    const raw: unknown = JSON.parse(text);
    if (!isRecord(raw)) return DEFAULT_LAYOUT_LINKS;
    return {
      linkSymbols: raw.linkSymbols === true,
      linkTimeframes: raw.linkTimeframes === true,
      splits: normalizeSplitRatios(raw.splits),
    };
  } catch {
    return DEFAULT_LAYOUT_LINKS;
  }
}

export async function loadLayoutLinkSettings(bridge: OChartBridge): Promise<LayoutLinkSettings> {
  try {
    return parseLayoutLinks(await bridge.readWorkspaceFile(LAYOUT_LINKS_FILE));
  } catch {
    return DEFAULT_LAYOUT_LINKS;
  }
}

export async function saveLayoutLinkSettings(bridge: OChartBridge, settings: LayoutLinkSettings): Promise<void> {
  const payload = JSON.stringify({
    linkSymbols: settings.linkSymbols === true,
    linkTimeframes: settings.linkTimeframes === true,
    splits: normalizeSplitRatios(settings.splits),
  });
  await bridge.writeWorkspaceFile(LAYOUT_LINKS_FILE, payload);
}

/** Returns pane ids that should follow a change from `sourcePaneId` under the linking policy. */
export function linkedPaneIds(
  layout: ChartLayout,
  sourcePaneId: string,
  settings: LayoutLinkSettings,
  kind: 'symbol' | 'timeframe',
): readonly string[] {
  const enabled = kind === 'symbol' ? settings.linkSymbols : settings.linkTimeframes;
  if (!enabled || layout.panes.length < 2) return [];
  return layout.panes.filter((pane) => pane.id !== sourcePaneId).map((pane) => pane.id);
}

/** Immutable symbol synchronization across linked panes. */
export function applyLinkedSymbol(
  layout: ChartLayout,
  sourcePaneId: string,
  symbol: SymbolInfo,
  settings: LayoutLinkSettings,
): ChartLayout {
  const targets = new Set(linkedPaneIds(layout, sourcePaneId, settings, 'symbol'));
  if (targets.size === 0 && !layout.panes.some((p) => p.id === sourcePaneId)) return layout;
  return {
    ...layout,
    panes: layout.panes.map((pane) => targets.has(pane.id) || pane.id === sourcePaneId ? { ...pane, symbol } : pane),
  };
}

/** Immutable timeframe synchronization across linked panes. */
export function applyLinkedTimeframe(
  layout: ChartLayout,
  sourcePaneId: string,
  timeframe: Timeframe,
  settings: LayoutLinkSettings,
): ChartLayout {
  const targets = new Set(linkedPaneIds(layout, sourcePaneId, settings, 'timeframe'));
  if (targets.size === 0 && !layout.panes.some((p) => p.id === sourcePaneId)) return layout;
  return {
    ...layout,
    panes: layout.panes.map((pane) => targets.has(pane.id) || pane.id === sourcePaneId ? { ...pane, timeframe } : pane),
  };
}

/** Persisted split-ratio update for a layout kind; clamped to layout bounds. */
export function updateLayoutSplit(
  settings: LayoutLinkSettings,
  layoutId: string,
  axis: 'x' | 'y',
  value: number,
): LayoutLinkSettings {
  const existing = settings.splits[layoutId] ?? { x: 0.5, y: 0.5 };
  return {
    ...settings,
    splits: { ...settings.splits, [layoutId]: { ...existing, [axis]: clampSplit(value) } },
  };
}