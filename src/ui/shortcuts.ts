/** Pure keyboard shortcut parsing and resolution. No DOM globals. */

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
  | 'tool-cursor'
  | 'tool-trendline'
  | 'tool-ray'
  | 'tool-hline'
  | 'tool-vline'
  | 'tool-crossline'
  | 'tool-rectangle'
  | 'tool-fib'
  | 'tool-text'
  | 'tool-measure'
  | 'tool-brush'
  | 'tool-long'
  | 'tool-short';

export const SHORTCUT_BINDINGS: Readonly<Record<ShortcutAction, readonly string[]>> = {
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
  'tool-cursor': ['Alt+Q'],
  'tool-trendline': ['Alt+T'],
  'tool-ray': ['Alt+J'],
  'tool-hline': ['Alt+H'],
  'tool-vline': ['Alt+V'],
  'tool-crossline': ['Alt+C'],
  'tool-rectangle': ['Alt+Shift+R'],
  'tool-fib': ['Alt+F'],
  'tool-text': ['Alt+E'],
  'tool-measure': ['Alt+M'],
  'tool-brush': ['Alt+B'],
  'tool-long': ['Alt+L'],
  'tool-short': ['Alt+S'],
};

export const SHORTCUT_TO_TOOL: Readonly<Record<string, string>> = {
  'tool-cursor': 'cursor',
  'tool-trendline': 'trendline',
  'tool-ray': 'ray',
  'tool-hline': 'hline',
  'tool-vline': 'vline',
  'tool-crossline': 'crossline',
  'tool-rectangle': 'rectangle',
  'tool-fib': 'fib',
  'tool-text': 'text',
  'tool-measure': 'measure',
  'tool-brush': 'brush',
  'tool-long': 'long',
  'tool-short': 'short',
};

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
  for (const [action, combos] of Object.entries(SHORTCUT_BINDINGS) as [ShortcutAction, readonly string[]][]) {
    if (combos.some((combo) => matchesShortcut(event, combo))) return action;
  }
  return null;
}
