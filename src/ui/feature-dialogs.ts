import type { AnyTimeframe, Bar, ChartLayout, SymbolInfo, WorkspaceDocument } from '../shared/types.js';
import type { OChartBridge } from '../shared/contracts.js';
import { parseCsvImport, parseJsonImport } from '../data/adapters/catalog.js';
import type { ImportOptions, ImportResult } from '../data/adapters/catalog.js';
import { validateBar } from '../data/aggregation.js';
import { RANGE_BOUNDS, TIMEFRAME_BOUNDS, tryParseTimeframe } from '../data/timeframes.js';
import type { TimeframeUnit } from '../shared/types.js';
import { clampSplit, isLayoutKind, paneCount } from './layout.js';
import type { Split } from './layout.js';
import { createDefaultWorkspace, validateWorkspaceDocument } from './workspace.js';
import { clearChildren } from './dom.js';
import { cursorProgress, REPLAY_SPEEDS } from '../replay/index.js';
import type { ReplayCursor, ReplaySpeed } from '../replay/index.js';
import type { AlertLogEntry, AlertRule } from '../alerts/types.js';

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

const TIMEFRAME_UNITS: ReadonlySet<string> = new Set(Object.keys(TIMEFRAME_BOUNDS));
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
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i] as Bar;
    validateBar(bar, i);
    if (bar.forming === true) throw new Error(`Forming bar at index ${i} cannot be exported`);
  }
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

function cloneDefaultWorkspace(): WorkspaceDocument {
  return structuredClone(createDefaultWorkspace());
}

/**
 * Validates a v1 workspace document and normalizes known fields. Malformed
 * records are quarantined (returns null + warning) rather than crashing.
 */
function validateImportedTimeframes(rawLayouts: readonly unknown[]): string | null {
  for (const layout of rawLayouts) {
    if (!isRecord(layout) || !Array.isArray(layout.panes)) continue;
    for (const pane of layout.panes) {
      if (!isRecord(pane) || !isRecord(pane.timeframe)) continue;
      const tf = pane.timeframe;
      const unit = tf.unit;
      const value = tf.value;
      if (unit === 'ranges' && Number.isInteger(value)) {
        if ((value as number) < RANGE_BOUNDS.min || (value as number) > RANGE_BOUNDS.max) {
          return 'Workspace range timeframe is outside supported bounds; quarantined';
        }
        if (typeof tf.id === 'string' && tf.id.length > 0 && tf.id !== `${value}R`) {
          return 'Workspace range timeframe id conflicts with its value; quarantined';
        }
      } else if (typeof unit !== 'string' || !TIMEFRAME_UNITS.has(unit) || !Number.isInteger(value)) {
        return 'Workspace contains an invalid timeframe unit or value; quarantined';
      } else {
        const bounds = TIMEFRAME_BOUNDS[unit as TimeframeUnit];
        if ((value as number) < bounds.min || (value as number) > bounds.max) {
          return 'Workspace timeframe is outside supported bounds; quarantined';
        }
        if (typeof tf.id === 'string' && tf.id.length > 0) {
          const parsedId = tryParseTimeframe(tf.id);
          if (parsedId === null || parsedId.value !== value || parsedId.unit !== unit) {
            return 'Workspace timeframe id conflicts with its value and unit; quarantined';
          }
        }
      }
    }
  }
  return null;
}

export function normalizeWorkspaceDocument(raw: unknown): WorkspaceImportResult {
  if (!isRecord(raw)) return { document: null, warnings: ['Workspace is not a JSON object'] };
  const version = raw.version === undefined ? 0 : raw.version;
  if (version === 0) return migrateWorkspaceV0(raw);
  if (version !== 1) return { document: null, warnings: [`Unsupported workspace version ${String(version)}`] };
  const defaults = cloneDefaultWorkspace();
  const defaultLayout = defaults.layouts[0] as ChartLayout;
  const warnings: string[] = [];
  if (!Array.isArray(raw.layouts) || raw.layouts.length === 0 || raw.layouts.length > 32) {
    return { document: null, warnings: ['Workspace layouts are missing or invalid'] };
  }
  const timeframeError = validateImportedTimeframes(raw.layouts);
  if (timeframeError !== null) return { document: null, warnings: [timeframeError] };

  let preferences = defaults.preferences;
  if (raw.preferences !== undefined) {
    const prefDoc = validateWorkspaceDocument({
      version: 1, activeLayoutId: defaultLayout.id, layouts: [defaultLayout], watchlists: [], preferences: raw.preferences,
    });
    if (prefDoc !== null) preferences = prefDoc.preferences;
    else warnings.push('Dropped invalid workspace preferences');
  }
  let watchlists = defaults.watchlists;
  if (raw.watchlists !== undefined) {
    const watchlistDoc = validateWorkspaceDocument({
      version: 1, activeLayoutId: defaultLayout.id, layouts: [defaultLayout], watchlists: raw.watchlists,
      preferences: defaults.preferences,
    });
    if (watchlistDoc !== null) watchlists = watchlistDoc.watchlists;
    else warnings.push('Dropped invalid watchlists');
  }

  const layouts: ChartLayout[] = [];
  for (const item of raw.layouts) {
    if (!isRecord(item) || typeof item.id !== 'string' || item.id.length === 0 || item.id.length > 128
      || !isLayoutKind(item.kind) || !Array.isArray(item.panes) || item.panes.length !== paneCount(item.kind)) {
      warnings.push('Dropped an invalid layout record');
      continue;
    }
    const candidate = validateWorkspaceDocument({
      version: 1, activeLayoutId: item.id, layouts: [item], watchlists: [], preferences: defaults.preferences,
    });
    const layout = candidate?.layouts[0];
    if (!layout) {
      warnings.push('Dropped an invalid layout record');
      continue;
    }
    if (layouts.some((existing) => existing.id === layout.id)) {
      warnings.push('Dropped a duplicate layout id');
      continue;
    }
    layouts.push(layout);
  }
  if (layouts.length === 0) return { document: null, warnings: [...warnings, 'No valid layouts in workspace'] };
  const activeLayoutId = typeof raw.activeLayoutId === 'string' && layouts.some((l) => l.id === raw.activeLayoutId)
    ? raw.activeLayoutId : (layouts[0] as ChartLayout).id;
  return {
    document: { version: 1, activeLayoutId, layouts, watchlists, preferences },
    warnings,
  };
}

/** Forward migration hook for v0 workspace documents (missing version field). */
export function migrateWorkspaceV0(raw: Record<string, unknown>): WorkspaceImportResult {
  const defaults = cloneDefaultWorkspace();
  const normalized = normalizeWorkspaceDocument({
    ...raw, version: 1, layouts: Array.isArray(raw.layouts) ? raw.layouts : defaults.layouts,
    activeLayoutId: raw.activeLayoutId,
  });
  if (normalized.document === null) {
    return { document: defaults, warnings: ['Legacy workspace was corrupt; loaded a fresh default workspace'] };
  }
  return { document: normalized.document, warnings: ['Migrated workspace from version 0 to version 1', ...normalized.warnings] };
}

/** Parses exported workspace JSON, migrating v0 or quarantining malformed input. */
export function parseWorkspaceImport(text: string): WorkspaceImportResult {
  if (new TextEncoder().encode(text).byteLength > MAX_EXPORT_BYTES) {
    return { document: null, warnings: ['Workspace file exceeds 32 MiB limit'] };
  }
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
  timeframe: AnyTimeframe,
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
/** Small DOM construction helpers for Phase 2D dialogs (user strings use textContent). */
function node<K extends keyof HTMLElementTagNameMap>(tag: K, className = '', text?: string): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

function button(label: string, onClick: () => void, className = 'ochart-btn'): HTMLButtonElement {
  const element = node('button', className, label);
  element.type = 'button';
  element.addEventListener('click', onClick);
  return element;
}

function row(...children: HTMLElement[]): HTMLDivElement {
  const element = node('div', 'ochart-menu-custom');
  element.append(...children);
  return element;
}

export interface ImportExportDialogCallbacks {
  readonly getBars: () => readonly Bar[];
  readonly getWorkspace: () => WorkspaceDocument;
  readonly onBarsImported: (result: ImportResult, filePath: string) => void;
  readonly onWorkspaceImported: (result: WorkspaceImportResult, filePath: string) => void;
}

export interface FeatureDialogHandle {
  readonly element: HTMLElement;
  close(): void;
}

export interface BarImportOutcome {
  readonly apply: boolean;
  readonly message: string;
  readonly error: boolean;
}

/** Decides whether a parsed bar import should replace the chart; empty/failed imports never clear it. */
export function barImportOutcome(result: ImportResult): BarImportOutcome {
  const warnings = result.warnings.length > 0 ? ` (${result.warnings.length} warnings)` : '';
  if (result.bars.length === 0) {
    return {
      apply: false,
      error: true,
      message: `No valid bars imported; chart unchanged. Quarantined ${result.skipped}${warnings}`,
    };
  }
  return {
    apply: true,
    error: false,
    message: `Imported ${result.bars.length} bars, quarantined ${result.skipped}${warnings}`,
  };
}

/** Strips Electron's IPC wrapper so alert errors are readable in the dialog. */
export function formatAlertError(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error);
  return raw.replace(/^Error invoking remote method '[^']+':\s*(?:Error:\s*)?/, '');
}

/** Modal-free import/export panel; integrator mounts its `element` in the shell. */
export function createImportExportDialog(
  bridge: ImportExportBridge,
  callbacks: ImportExportDialogCallbacks,
): FeatureDialogHandle {
  const card = node('div', 'ochart-menu-card ochart-feature-panel');
  card.appendChild(node('div', 'ochart-menu-title', 'Import / export'));
  const status = node('div', 'ochart-form-error');
  const report = (message: string, error = false): void => {
    status.textContent = message;
    status.classList.toggle('ochart-form-error', error);
  };
  const run = async (task: () => Promise<void>): Promise<void> => {
    try {
      await task();
    } catch (error) {
      report(error instanceof Error ? error.message : String(error), true);
    }
  };

  const barActions = node('div', 'ochart-feature-actions');
  barActions.append(
    button('Import CSV / JSON bars', () => void run(async () => {
      const picked = await pickAndImportBars(bridge);
      if (picked === null) return;
      const outcome = barImportOutcome(picked.result);
      if (outcome.apply) callbacks.onBarsImported(picked.result, picked.filePath);
      report(outcome.message, outcome.error);
    })),
    button('Export bars CSV', () => void run(async () => {
      const path = await pickAndExportBars(bridge, callbacks.getBars(), 'ochart-bars', 'csv');
      if (path !== null) report(`Exported bars to ${path}`);
    })),
    button('Export bars JSON', () => void run(async () => {
      const path = await pickAndExportBars(bridge, callbacks.getBars(), 'ochart-bars', 'json');
      if (path !== null) report(`Exported bars to ${path}`);
    })),
  );
  const workspaceActions = node('div', 'ochart-feature-actions');
  workspaceActions.append(
    button('Import workspace', () => void run(async () => {
      const picked = await pickAndImportWorkspace(bridge);
      if (picked === null) return;
      callbacks.onWorkspaceImported(picked.result, picked.filePath);
      report(picked.result.document === null
        ? `Workspace quarantined: ${picked.result.warnings.join('; ')}`
        : `Workspace imported${picked.result.warnings.length > 0 ? `: ${picked.result.warnings.join('; ')}` : ''}`);
    })),
    button('Export workspace', () => void run(async () => {
      const path = await pickAndExportWorkspace(bridge, callbacks.getWorkspace());
      if (path !== null) report(`Exported workspace to ${path}`);
    })),
  );
  card.append(
    node('div', 'ochart-feature-section-label', 'Price bars'),
    barActions,
    node('div', 'ochart-feature-section-label', 'Workspace'),
    workspaceActions,
  );
  const warnings = node('div', 'ochart-form-error');
  void loadWorkspaceWarnings(bridge).then((items) => { warnings.textContent = items.join(' '); });
  card.append(status, warnings);
  return {
    element: card,
    close: () => { card.remove(); },
  };
}

/** Renderer-side alert callbacks; integrator exposes `alertInvoke` via preload. */
export interface AlertBridge {
  readonly alertInvoke?: (channel: string, ...args: unknown[]) => Promise<unknown>;
}

export function createBridgeAlertCallbacks(bridge: OChartBridge & AlertBridge): AlertsDialogCallbacks {
  const invoke = async (channel: string, ...args: unknown[]): Promise<unknown> => {
    if (bridge.alertInvoke === undefined) throw new Error('Alert IPC is not available');
    return bridge.alertInvoke(channel, ...args);
  };
  return {
    async getRules(): Promise<readonly AlertRule[]> {
      const state = JSON.parse(await invoke('alerts:state') as string) as { rules?: readonly AlertRule[] };
      return state.rules ?? [];
    },
    async getLog(): Promise<readonly AlertLogEntry[]> {
      return await invoke('alerts:log') as readonly AlertLogEntry[];
    },
    async addRule(rule) { await invoke('alerts:add-rule', rule); },
    async removeRule(id) { await invoke('alerts:remove-rule', id); },
    async setEnabled(id, enabled) { await invoke('alerts:set-enabled', id, enabled); },
    async rearm(id) { await invoke('alerts:rearm', id); },
    async setSecret(id, secret) { await invoke('alerts:set-secret', id, secret); },
  };
}

export interface AlertsDialogCallbacks {
  readonly getRules: () => Promise<readonly AlertRule[]>;
  readonly getLog: () => Promise<readonly AlertLogEntry[]>;
  readonly addRule: (rule: AlertRule) => Promise<void>;
  readonly removeRule: (id: string) => Promise<void>;
  readonly setEnabled: (id: string, enabled: boolean) => Promise<void>;
  readonly rearm: (id: string) => Promise<void>;
  readonly setSecret: (id: string, secret: string) => Promise<void>;
}

/** Alert rule editor and redacted delivery log panel. */
export function createAlertsDialog(callbacks: AlertsDialogCallbacks): FeatureDialogHandle {
  const card = node('div', 'ochart-menu-card ochart-feature-panel');
  card.appendChild(node('div', 'ochart-menu-title', 'Alerts (bar close only)'));
  const error = node('div', 'ochart-form-error');
  const list = node('div', 'ochart-menu-section');
  const log = node('div', 'ochart-menu-section');

  const idInput = node('input', 'ochart-input');
  idInput.placeholder = 'Rule id';
  const levelInput = node('input', 'ochart-input');
  levelInput.type = 'number';
  levelInput.step = 'any';
  levelInput.min = '0.00000001';
  levelInput.placeholder = 'Price level';
  const condition = node('select', 'ochart-input');
  const conditions: readonly (readonly [string, string])[] = [['crossing_up', 'Crossing up'], ['crossing_down', 'Crossing down'], ['crossing_either', 'Either direction']];
  for (const [value, label] of conditions) {
    const option = node('option', '', label);
    option.value = value;
    condition.appendChild(option);
  }
  const frequency = node('select', 'ochart-input');
  const frequencies: readonly (readonly [string, string])[] = [['once', 'Once'], ['every_crossing', 'Every crossing']];
  for (const [value, label] of frequencies) {
    const option = node('option', '', label);
    option.value = value;
    frequency.appendChild(option);
  }
  const urlInput = node('input', 'ochart-input');
  urlInput.type = 'url';
  urlInput.placeholder = 'Webhook URL (https://…)';
  const secretInput = node('input', 'ochart-input');
  secretInput.type = 'password';
  secretInput.placeholder = 'Webhook secret (memory only)';
  secretInput.autocomplete = 'off';

  idInput.setAttribute('aria-label', 'Rule id');
  levelInput.setAttribute('aria-label', 'Price level');
  condition.setAttribute('aria-label', 'Alert condition');
  frequency.setAttribute('aria-label', 'Alert frequency');
  urlInput.setAttribute('aria-label', 'Webhook URL');
  secretInput.setAttribute('aria-label', 'Webhook secret');
  const formField = (label: string, control: HTMLElement): HTMLLabelElement => {
    const wrap = node('label', 'ochart-field');
    wrap.append(node('span', 'ochart-field-label', label), control);
    return wrap;
  };
  const formGrid = node('div', 'ochart-settings-grid');
  formGrid.append(
    formField('Rule id', idInput),
    formField('Price level', levelInput),
    formField('Condition', condition),
    formField('Frequency', frequency),
  );
  const urlField = formField('Webhook URL', urlInput);
  urlField.classList.add('ochart-field-wide');
  const secretField = formField('Webhook secret (memory only)', secretInput);
  secretField.classList.add('ochart-field-wide');
  const form = node('form', 'ochart-feature-form');
  form.append(formGrid, urlField, secretField);
  const submit = button('Add alert', () => undefined, 'ochart-btn ochart-btn-primary');
  submit.type = 'submit';
  const submitRow = node('div', 'ochart-form-actions');
  submitRow.appendChild(submit);
  form.appendChild(submitRow);
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    const level = Number(levelInput.value);
    const id = idInput.value.trim().slice(0, 64);
    if (!id || !Number.isFinite(level) || level <= 0) {
      error.textContent = 'Enter a rule id and a positive price level.';
      return;
    }
    const rule: AlertRule = {
      id,
      series: { venue: 'ACTIVE', symbol: 'ACTIVE', timeframe: '1m' },
      level,
      condition: condition.value as AlertRule['condition'],
      frequency: frequency.value as AlertRule['frequency'],
      enabled: true,
      ...(urlInput.value.trim() !== '' ? { webhookUrl: urlInput.value.trim() } : {}),
    };
    void (async () => {
      try {
        await callbacks.addRule(rule);
        if (secretInput.value.length > 0) await callbacks.setSecret(id, secretInput.value);
        secretInput.value = '';
        error.textContent = '';
        await refresh();
      } catch (err) {
        error.textContent = formatAlertError(err);
      }
    })();
  });

  function runRuleAction(task: () => Promise<void>): void {
    error.textContent = '';
    void task().then(refresh).catch((err) => {
      error.textContent = formatAlertError(err);
    });
  }

  async function refresh(): Promise<void> {
    try {
      const rules = await callbacks.getRules();
      clearChildren(list);
      list.appendChild(node('div', 'ochart-menu-title', 'Rules'));
      if (rules.length === 0) list.appendChild(node('div', 'ochart-empty', 'No alerts yet'));
      for (const rule of rules) {
        const item = node('div', 'ochart-menu-section');
        item.appendChild(node('div', '', `${rule.id} · ${rule.condition} ${rule.level} (${rule.frequency})`));
        const actions = row(
          button(rule.enabled ? 'Disable' : 'Enable', () => runRuleAction(() => callbacks.setEnabled(rule.id, !rule.enabled))),
          button('Rearm', () => runRuleAction(() => callbacks.rearm(rule.id))),
          button('Remove', () => runRuleAction(() => callbacks.removeRule(rule.id)), 'ochart-btn ochart-btn-danger'),
        );
        item.appendChild(actions);
        list.appendChild(item);
      }
      const entries = await callbacks.getLog();
      clearChildren(log);
      log.appendChild(node('div', 'ochart-menu-title', 'Recent delivery log (redacted)'));
      if (entries.length === 0) log.appendChild(node('div', 'ochart-empty', 'No alert activity'));
      for (const entry of entries.slice(-20).reverse()) {
        log.appendChild(node('div', '', `${entry.kind} · ${entry.ruleId} · bar ${entry.barTime ?? '-'}`));
      }
    } catch (err) {
      error.textContent = formatAlertError(err);
    }
  }
  card.append(form, error, list, log);
  void refresh();
  return { element: card, close: () => { card.remove(); } };
}

export interface ReplayDialogCallbacks {
  readonly getCursor: () => ReplayCursor;
  readonly onToggle: () => void;
  readonly onStep: (delta: number) => void;
  readonly onSpeed: (speed: ReplaySpeed) => void;
  readonly onJumpToRealtime: () => void;
}

/** Bar-replay controls panel; cursor state is supplied by the shell's scheduler. */
export function createReplayDialog(callbacks: ReplayDialogCallbacks): FeatureDialogHandle & { refresh(): void } {
  const card = node('div', 'ochart-menu-card ochart-feature-panel ochart-replay-panel');
  card.appendChild(node('div', 'ochart-menu-title', 'Bar replay'));
  const status = node('div', 'ochart-replay-status');
  const toggle = button('Play', callbacks.onToggle);
  const speedSelect = node('select', 'ochart-input');
  for (const speed of REPLAY_SPEEDS) {
    const option = node('option', '', `${speed}x`);
    option.value = String(speed);
    speedSelect.appendChild(option);
  }
  speedSelect.addEventListener('change', () => callbacks.onSpeed(Number(speedSelect.value) as ReplaySpeed));
  const controls = node('div', 'ochart-replay-controls');
  controls.append(
    button('◀', () => callbacks.onStep(-1), 'ochart-btn ochart-replay-step'),
    toggle,
    button('▶', () => callbacks.onStep(1), 'ochart-btn ochart-replay-step'),
    speedSelect,
  );
  card.append(
    controls,
    button('Jump to realtime', callbacks.onJumpToRealtime),
    status,
  );
  function refresh(): void {
    const cursor = callbacks.getCursor();
    toggle.textContent = cursor.playing ? 'Pause' : 'Play';
    speedSelect.value = String(cursor.speed);
    status.textContent = `${cursor.revealed} / ${cursor.total} bars · ${Math.round(cursorProgress(cursor) * 100)}%${cursor.buffering ? ' · buffering' : ''}`;
  }
  refresh();
  return { element: card, refresh, close: () => { card.remove(); } };
}