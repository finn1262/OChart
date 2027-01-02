import type { IconName } from './icon-names.js';
import type { MagnetMode } from '../chart/drawings.js';

export type { MagnetMode } from '../chart/drawings.js';

/**
 * Pure rail catalogue and personalisation model (no DOM). Shared by the drawing rail
 * component, settings validation and the shell persistence code.
 */

export interface DrawingToolDef {
  readonly id: string;
  readonly label: string;
  readonly iconName: IconName;
  readonly group: 'cursor' | 'trend' | 'shapes' | 'annotate' | 'forecast';
  readonly action?: string;
}

export const CURSOR_TOOL_ID = 'cursor' as const;

export const DRAWING_GROUP_LABELS: Readonly<Record<DrawingToolDef['group'], string>> = {
  cursor: 'Select',
  trend: 'Trend lines',
  shapes: 'Shapes & levels',
  annotate: 'Annotations',
  forecast: 'Price zones',
};

/** Every drawing tool in the rail, aligned 1:1 with the engine catalogue in src/chart/drawings.ts. */
export const DRAWING_TOOLS: readonly DrawingToolDef[] = [
  { id: 'cursor', label: 'Cursor', iconName: 'cursor', group: 'cursor', action: 'tool-cursor' },
  { id: 'trendline', label: 'Trend line', iconName: 'trendline', group: 'trend', action: 'tool-trendline' },
  { id: 'ray', label: 'Ray', iconName: 'ray', group: 'trend', action: 'tool-ray' },
  { id: 'horizontal-ray', label: 'Horizontal ray', iconName: 'horizontalRay', group: 'trend' },
  { id: 'horizontal-line', label: 'Horizontal line', iconName: 'hline', group: 'trend', action: 'tool-hline' },
  { id: 'vertical-line', label: 'Vertical line', iconName: 'vline', group: 'trend', action: 'tool-vline' },
  { id: 'crossline', label: 'Cross line', iconName: 'crossline', group: 'trend', action: 'tool-crossline' },
  { id: 'parallel-channel', label: 'Parallel channel', iconName: 'channel', group: 'trend' },
  { id: 'regression-trend', label: 'Regression trend', iconName: 'regression', group: 'trend' },
  { id: 'rectangle', label: 'Rectangle', iconName: 'rectangle', group: 'shapes', action: 'tool-rectangle' },
  { id: 'ellipse', label: 'Ellipse', iconName: 'ellipse', group: 'shapes' },
  { id: 'triangle', label: 'Triangle', iconName: 'triangle', group: 'shapes' },
  { id: 'fib-retracement', label: 'Fib retracement', iconName: 'fib', group: 'shapes', action: 'tool-fib' },
  { id: 'fib-extension', label: 'Fib extension', iconName: 'fibExt', group: 'shapes' },
  { id: 'pitchfork', label: 'Pitchfork', iconName: 'pitchfork', group: 'shapes' },
  { id: 'text', label: 'Text', iconName: 'text', group: 'annotate', action: 'tool-text' },
  { id: 'note', label: 'Note', iconName: 'note', group: 'annotate' },
  { id: 'arrow', label: 'Arrow', iconName: 'arrow', group: 'annotate' },
  { id: 'info-line', label: 'Info line', iconName: 'info', group: 'annotate' },
  { id: 'measure', label: 'Measure', iconName: 'measure', group: 'annotate', action: 'tool-measure' },
  { id: 'brush', label: 'Brush', iconName: 'brush', group: 'annotate', action: 'tool-brush' },
  { id: 'price-range', label: 'Price range', iconName: 'priceRange', group: 'forecast' },
  { id: 'long-position', label: 'Long position', iconName: 'long', group: 'forecast', action: 'tool-long' },
  { id: 'short-position', label: 'Short position', iconName: 'short', group: 'forecast', action: 'tool-short' },
];

/** Translates a rail tool ID into the ChartController.setActiveTool argument. */
export function railToolToEngineTool(id: string | null): string | null {
  return id === null || id === CURSOR_TOOL_ID ? null : id;
}

/** Normalizes the rail magnet state; legacy boolean shells map true -> weak. */
export function normalizeMagnetMode(state: MagnetMode | boolean): MagnetMode {
  if (typeof state === 'boolean') return state ? 'weak' : 'off';
  return state;
}

export function drawingToolLabel(id: string): string {
  return DRAWING_TOOLS.find((tool) => tool.id === id)?.label ?? id;
}

export function drawingToolIcon(id: string): IconName {
  return DRAWING_TOOLS.find((tool) => tool.id === id)?.iconName ?? 'trendline';
}

export function drawingToolGroup(id: string): DrawingToolDef['group'] | null {
  return DRAWING_TOOLS.find((tool) => tool.id === id)?.group ?? null;
}

export type RailGroupId = Exclude<DrawingToolDef['group'], 'cursor'>;

export interface RailGroupDef {
  readonly id: RailGroupId;
  readonly label: string;
  /** Accessible name for the flyout trigger, e.g. "More Trend lines tools". */
  readonly title: string;
  readonly defaultTool: string;
  readonly tools: readonly string[];
}

const GROUP_ORDER: readonly RailGroupId[] = ['trend', 'shapes', 'annotate', 'forecast'];
const GROUP_DEFAULT: Readonly<Record<RailGroupId, string>> = {
  trend: 'trendline',
  shapes: 'rectangle',
  annotate: 'text',
  forecast: 'long-position',
};
const GROUP_TITLE: Readonly<Record<RailGroupId, string>> = {
  trend: 'Trend lines',
  shapes: 'Shapes & levels',
  annotate: 'Annotations',
  forecast: 'Price zones',
};

/** Four flyout groups cover every non-cursor tool exactly once, default tool first. */
export const RAIL_GROUPS: readonly RailGroupDef[] = GROUP_ORDER.map((id) => {
  const defaultTool = GROUP_DEFAULT[id];
  const members = DRAWING_TOOLS.filter((tool) => tool.group === id).map((tool) => tool.id);
  return Object.freeze({
    id,
    label: DRAWING_GROUP_LABELS[id],
    title: GROUP_TITLE[id],
    defaultTool,
    tools: Object.freeze([defaultTool, ...members.filter((toolId) => toolId !== defaultTool)]),
  });
});

export type RailActionId = 'magnet' | 'lock' | 'hide' | 'undo' | 'redo' | 'properties' | 'delete' | 'stay';

export interface RailActionDef {
  readonly id: RailActionId;
  readonly label: string;
  readonly iconName: IconName;
}

export const RAIL_ACTIONS: readonly RailActionDef[] = [
  { id: 'magnet', label: 'Magnet', iconName: 'magnet' },
  { id: 'lock', label: 'Lock all drawings', iconName: 'lock' },
  { id: 'hide', label: 'Hide all drawings', iconName: 'eye' },
  { id: 'undo', label: 'Undo', iconName: 'undo' },
  { id: 'redo', label: 'Redo', iconName: 'redo' },
  { id: 'properties', label: 'Drawing properties', iconName: 'sliders' },
  { id: 'delete', label: 'Delete selected drawing', iconName: 'trash' },
  { id: 'stay', label: 'Stay in drawing mode', iconName: 'stay' },
];

/** Maximum pinned rail entries that fit at 1280x720 without scrolling (even with the bottom panel open). */
export const RAIL_MAX_FAVORITES = 4;
export const RAIL_ACTION_PREFIX = 'action:' as const;
export const RAIL_USAGE_CAP = 9999;

export type RailFavoriteKind =
  | { readonly kind: 'tool'; readonly toolId: string }
  | { readonly kind: 'action'; readonly actionId: RailActionId };

/** Pinnable tool ids: every drawing tool except the always-visible cursor. */
export const PINNABLE_TOOL_IDS: readonly string[] = DRAWING_TOOLS
  .filter((tool) => tool.id !== CURSOR_TOOL_ID)
  .map((tool) => tool.id);

const PINNABLE_ACTIONS = new Set<string>(RAIL_ACTIONS.map((action) => action.id));
const PINNABLE_TOOLS = new Set<string>(PINNABLE_TOOL_IDS);

export function railFavoriteKind(id: string): RailFavoriteKind | null {
  if (id.startsWith(RAIL_ACTION_PREFIX)) {
    const actionId = id.slice(RAIL_ACTION_PREFIX.length);
    return PINNABLE_ACTIONS.has(actionId) ? { kind: 'action', actionId: actionId as RailActionId } : null;
  }
  return PINNABLE_TOOLS.has(id) ? { kind: 'tool', toolId: id } : null;
}

export function railFavoriteId(kind: RailFavoriteKind): string {
  return kind.kind === 'tool' ? kind.toolId : `${RAIL_ACTION_PREFIX}${kind.actionId}`;
}

/** Validates persisted pinned ids: drops unknown/duplicate entries, caps at the rail budget. */
export function normalizeRailFavorites(raw: unknown, max = RAIL_MAX_FAVORITES): string[] {
  if (!Array.isArray(raw)) return [];
  const cap = Number.isFinite(max) ? Math.max(0, Math.min(RAIL_MAX_FAVORITES, Math.floor(max))) : RAIL_MAX_FAVORITES;
  const out: string[] = [];
  for (const entry of raw) {
    if (typeof entry !== 'string') continue;
    const kind = railFavoriteKind(entry.trim());
    if (!kind) continue;
    const canonical = railFavoriteId(kind);
    if (!out.includes(canonical)) out.push(canonical);
    if (out.length >= cap) break;
  }
  return out;
}

/** Adds or removes a pinned id; adding beyond the cap leaves the list unchanged. */
export function toggleRailFavorite(favorites: readonly string[], id: string, max = RAIL_MAX_FAVORITES): string[] {
  const current = normalizeRailFavorites(favorites, max);
  const kind = railFavoriteKind(id.trim());
  if (!kind) return current;
  const canonical = railFavoriteId(kind);
  if (current.includes(canonical)) return current.filter((item) => item !== canonical);
  const cap = Math.max(0, Math.min(RAIL_MAX_FAVORITES, Math.floor(max)));
  if (current.length >= cap) return current;
  return [...current, canonical];
}

/** Validates persisted usage counters; unknown ids are dropped and counts clamped to integers. */
export function normalizeRailUsage(raw: unknown): Record<string, number> {
  const out: Record<string, number> = {};
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return out;
  for (const [id, value] of Object.entries(raw as Record<string, unknown>)) {
    if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) continue;
    const known = id === CURSOR_TOOL_ID || railFavoriteKind(id) !== null;
    if (!known) continue;
    out[id] = Math.min(RAIL_USAGE_CAP, Math.floor(value));
  }
  return out;
}

/** Increments one usage counter (bounded) and returns a new record. */
export function recordRailUsage(usage: Readonly<Record<string, number>>, id: string): Record<string, number> {
  const known = id === CURSOR_TOOL_ID || railFavoriteKind(id) !== null;
  const current = normalizeRailUsage(usage);
  if (!known) return current;
  current[id] = Math.min(RAIL_USAGE_CAP, (current[id] ?? 0) + 1);
  return current;
}

/** Stable sort: most-used first, ties keep their catalogue order. */
export function sortIdsByUsage<T extends string>(ids: readonly T[], usage: Readonly<Record<string, number>>): T[] {
  return ids
    .map((id, index) => ({ id, index, count: usage[id] ?? 0 }))
    .sort((a, b) => b.count - a.count || a.index - b.index)
    .map((entry) => entry.id);
}

/** The tool shown on a group's primary rail button: most-used, or the group default on ties. */
export function primaryToolForGroup(group: RailGroupDef, usage: Readonly<Record<string, number>>): string {
  return sortIdsByUsage(group.tools, usage)[0] ?? group.defaultTool;
}

export function groupForTool(toolId: string): RailGroupDef | null {
  return RAIL_GROUPS.find((group) => group.tools.includes(toolId)) ?? null;
}
