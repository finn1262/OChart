/** Pure keyboard shortcut parsing and resolution. No DOM globals. */
import { DRAWING_TOOLS, type DrawingTool } from '../chart/drawings.js';

export interface ShortcutSpec {
  readonly ctrl: boolean;
  readonly alt: boolean;
  readonly shift: boolean;
  readonly meta: boolean;
  readonly key: string;
}

export interface KeyEventLike {
  readonly key: string;
  readonly ctrlKey: boolean;
  readonly altKey: boolean;
  readonly shiftKey: boolean;
  readonly metaKey: boolean;
}

export type ShortcutAction =
  | 'symbol-search'
  | 'save-layout'
  | 'undo'
  | 'redo'
  | 'delete'
  | 'escape'
  | 'indicators'
  | 'settings'
  | 'add-watchlist'
  | 'magnet'
  | 'lock-drawings'
  | 'hide-drawings'
  | 'reset-scales'
  | 'toggle-grid'
  | 'toggle-sync'
  | 'crosshair-magnet'
  | 'toggle-right-panel'
  | 'toggle-bottom-panel'
  | 'tool-cursor'
  | 'tool-crossline'
  | 'tool-trendline'
  | 'tool-ray'
  | 'tool-hline'
  | 'tool-vline'
  | 'tool-rectangle'
  | 'tool-fib'
  | 'tool-text'
  | 'tool-measure'
  | 'tool-brush'
  | 'tool-long'
  | 'tool-short';

interface ToolShortcut {
  readonly action: string;
  readonly combos: readonly string[];
}

/**
 * Canonical tool IDs come from src/chart/drawings.ts; adding a tool there automatically
 * produces a default `tool-<id>` action and mapping without duplicating ID lists here.
 */
const CANONICAL_TOOL_SHORTCUTS: Partial<Record<DrawingTool, ToolShortcut>> = {
  trendline: { action: 'tool-trendline', combos: ['Alt+T'] },
  ray: { action: 'tool-ray', combos: ['Alt+J'] },
  'horizontal-line': { action: 'tool-hline', combos: ['Alt+H'] },
  'vertical-line': { action: 'tool-vline', combos: ['Alt+V'] },
  rectangle: { action: 'tool-rectangle', combos: ['Alt+Shift+R'] },
  'fib-retracement': { action: 'tool-fib', combos: ['Alt+F'] },
  text: { action: 'tool-text', combos: ['Alt+E'] },
  measure: { action: 'tool-measure', combos: ['Alt+M'] },
  brush: { action: 'tool-brush', combos: ['Alt+B'] },
  'long-position': { action: 'tool-long', combos: ['Alt+L'] },
  'short-position': { action: 'tool-short', combos: ['Alt+S'] },
};

/** Every named action must have at least one binding. */
type CoreShortcutAction = Exclude<ShortcutAction, `tool-${string}`> | 'tool-cursor' | 'tool-crossline';

const CORE_BINDINGS: Readonly<Record<CoreShortcutAction, readonly string[]>> = {
  'symbol-search': ['Ctrl+K', 'Meta+K'],
  'save-layout': ['Ctrl+S', 'Meta+S'],
  undo: ['Ctrl+Z', 'Meta+Z'],
  redo: ['Ctrl+Y', 'Meta+Y', 'Ctrl+Shift+Z'],
  delete: ['Delete', 'Backspace'],
  escape: ['Escape'],
  indicators: ['/'],
  settings: ['Ctrl+,'],
  'add-watchlist': ['Alt+W'],
  magnet: ['Ctrl+Alt+M'],
  'lock-drawings': ['Ctrl+Alt+L'],
  'hide-drawings': ['Ctrl+Alt+H'],
  'reset-scales': ['Alt+0'],
  'toggle-grid': ['Ctrl+Alt+G'],
  'toggle-sync': ['Ctrl+Alt+Y'],
  'crosshair-magnet': ['Ctrl+Alt+X'],
  'toggle-right-panel': ['Alt+1'],
  'toggle-bottom-panel': ['Alt+2'],
  'tool-cursor': ['Alt+Q'],
  'tool-crossline': ['Alt+C'],
};

export const SHORTCUT_BINDINGS: Readonly<Record<ShortcutAction, readonly string[]>> = {
  ...CORE_BINDINGS,
  ...Object.fromEntries(DRAWING_TOOLS.flatMap((tool) => {
    const spec = CANONICAL_TOOL_SHORTCUTS[tool];
    return spec ? [[spec.action, spec.combos]] : [];
  })),
} as Readonly<Record<ShortcutAction, readonly string[]>>;

export const SHORTCUT_TO_TOOL: Readonly<Record<string, string>> = Object.fromEntries(
  DRAWING_TOOLS.map((tool) => [CANONICAL_TOOL_SHORTCUTS[tool]?.action ?? `tool-${tool}`, tool]),
);

/** True for an action whose resolved tool is in the canonical DRAWING_TOOLS catalogue. */
export function isCanonicalToolAction(action: string): boolean {
  const tool = SHORTCUT_TO_TOOL[action];
  return tool !== undefined && (DRAWING_TOOLS as readonly string[]).includes(tool);
}

function normalizeKey(key: string): string {
  if (key.length === 1) return key.toLowerCase();
  return key.charAt(0).toUpperCase() + key.slice(1);
}

const MODIFIER_NAMES = new Set(['ctrl', 'control', 'alt', 'option', 'shift', 'meta', 'cmd', 'command']);

export function parseShortcut(combo: string): ShortcutSpec | null {
  const trimmed = combo.trim();
  if (trimmed.length === 0 || /^\+|\+$|\+\+/.test(trimmed)) return null;
  const tokens = trimmed.split('+').map((token) => token.trim());
  if (tokens.some((token) => token.length === 0)) return null;
  const key = tokens.pop();
  if (!key || MODIFIER_NAMES.has(key.toLowerCase())) return null;
  const spec = { ctrl: false, alt: false, shift: false, meta: false, key: normalizeKey(key) };
  for (const token of tokens) {
    const mod = token.toLowerCase();
    if (mod === 'ctrl' || mod === 'control') spec.ctrl = true;
    else if (mod === 'alt' || mod === 'option') spec.alt = true;
    else if (mod === 'shift') spec.shift = true;
    else if (mod === 'meta' || mod === 'cmd' || mod === 'command') spec.meta = true;
    else return null;
  }
  return spec;
}

export function formatShortcut(spec: ShortcutSpec): string {
  const parts: string[] = [];
  if (spec.ctrl) parts.push('Ctrl');
  if (spec.alt) parts.push('Alt');
  if (spec.shift) parts.push('Shift');
  if (spec.meta) parts.push('Meta');
  parts.push(spec.key.length === 1 ? spec.key.toUpperCase() : spec.key);
  return parts.join('+');
}

export function matchesShortcut(event: KeyEventLike, combo: string): boolean {
  const spec = parseShortcut(combo);
  if (!spec) return false;
  return event.ctrlKey === spec.ctrl &&
    event.altKey === spec.alt &&
    event.shiftKey === spec.shift &&
    event.metaKey === spec.meta &&
    normalizeKey(event.key) === spec.key;
}

/** First matching action in binding order, or null when unbound. */
export function resolveAction(event: KeyEventLike): ShortcutAction | null {
  for (const [action, combos] of Object.entries(SHORTCUT_BINDINGS)) {
    if (combos.some((combo) => matchesShortcut(event, combo))) return action as ShortcutAction;
  }
  return null;
}
