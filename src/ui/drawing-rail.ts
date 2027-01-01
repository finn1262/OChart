import type { IconName } from './icon-names.js';
import { el, makeButton } from './dom.js';
import { SHORTCUT_BINDINGS, formatShortcut, parseShortcut } from './shortcuts.js';
import type { MagnetMode } from '../chart/drawings.js';

export type { MagnetMode } from '../chart/drawings.js';

/**
 * Left vertical O-Chart drawing rail.
 *
 * Tool IDs match the engine catalogue in src/chart/drawings.ts exactly. 'cursor' is a
 * selection mode and maps to null for ChartController.setActiveTool; every other ID is
 * accepted verbatim by setActiveTool.
 */

export interface DrawingToolDef {
  readonly id: string;
  readonly label: string;
  readonly iconName: IconName;
  readonly group: 'cursor' | 'trend' | 'shapes' | 'annotate' | 'forecast';
  readonly action?: keyof typeof SHORTCUT_BINDINGS;
}

export const CURSOR_TOOL_ID = 'cursor' as const;

export const DRAWING_GROUP_LABELS: Readonly<Record<DrawingToolDef['group'], string>> = {
  cursor: 'Select',
  trend: 'Trend lines',
  shapes: 'Shapes & levels',
  annotate: 'Annotations',
  forecast: 'Price zones',
};

export const DRAWING_TOOLS: readonly DrawingToolDef[] = [
  { id: 'cursor', label: 'Cursor', iconName: 'cursor', group: 'cursor', action: 'tool-cursor' },
  { id: 'trendline', label: 'Trend line', iconName: 'trendline', group: 'trend', action: 'tool-trendline' },
  { id: 'ray', label: 'Ray', iconName: 'ray', group: 'trend', action: 'tool-ray' },
  { id: 'horizontal-ray', label: 'Horizontal ray', iconName: 'refresh', group: 'trend' },
  { id: 'horizontal-line', label: 'Horizontal line', iconName: 'hline', group: 'trend', action: 'tool-hline' },
  { id: 'vertical-line', label: 'Vertical line', iconName: 'vline', group: 'trend', action: 'tool-vline' },
  { id: 'crossline', label: 'Cross line', iconName: 'crossline', group: 'trend', action: 'tool-crossline' },
  { id: 'parallel-channel', label: 'Parallel channel', iconName: 'layout', group: 'trend' },
  { id: 'regression-trend', label: 'Regression trend', iconName: 'indicator', group: 'trend' },
  { id: 'rectangle', label: 'Rectangle', iconName: 'rectangle', group: 'shapes', action: 'tool-rectangle' },
  { id: 'ellipse', label: 'Ellipse', iconName: 'brand', group: 'shapes' },
  { id: 'triangle', label: 'Triangle', iconName: 'area', group: 'shapes' },
  { id: 'fib-retracement', label: 'Fib retracement', iconName: 'fib', group: 'shapes', action: 'tool-fib' },
  { id: 'fib-extension', label: 'Fib extension', iconName: 'chevronDown', group: 'shapes' },
  { id: 'pitchfork', label: 'Pitchfork', iconName: 'tree', group: 'shapes' },
  { id: 'text', label: 'Text', iconName: 'text', group: 'annotate', action: 'tool-text' },
  { id: 'note', label: 'Note', iconName: 'script', group: 'annotate' },
  { id: 'arrow', label: 'Arrow', iconName: 'chevronRight', group: 'annotate' },
  { id: 'info-line', label: 'Info line', iconName: 'clock', group: 'annotate' },
  { id: 'measure', label: 'Measure', iconName: 'measure', group: 'annotate', action: 'tool-measure' },
  { id: 'brush', label: 'Brush', iconName: 'brush', group: 'annotate', action: 'tool-brush' },
  { id: 'price-range', label: 'Price range', iconName: 'volume', group: 'forecast' },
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

export interface RailState {
  readonly activeTool: string | null;
  readonly magnet: MagnetMode | boolean;
  readonly locked: boolean;
  readonly hidden: boolean;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
}

export interface RailCallbacks {
  readonly onTool: (tool: string | null) => void;
  /** Receives the next explicit magnet mode; integrator maps it to controller.setMagnet. */
  readonly onMagnet: (mode: MagnetMode) => void;
  readonly onLock: () => void;
  readonly onHide: () => void;
  readonly onUndo: () => void;
  readonly onRedo: () => void;
  readonly onDelete: () => void;
  readonly onProperties: () => void;
}

export interface DrawingRailController {
  readonly element: HTMLElement;
  update(state: RailState): void;
}

function shortcutHint(action?: keyof typeof SHORTCUT_BINDINGS): string {
  if (!action) return '';
  const combo = SHORTCUT_BINDINGS[action][0];
  if (!combo) return '';
  const spec = parseShortcut(combo);
  return spec ? ` (${formatShortcut(spec)})` : '';
}

const MAGNET_CYCLE: readonly MagnetMode[] = ['off', 'weak', 'strong'];

export function createDrawingRail(callbacks: RailCallbacks): DrawingRailController {
  const element = el('aside', 'ochart-rail');
  element.setAttribute('aria-label', 'Drawing tools');
  const toolButtons = new Map<string, HTMLButtonElement>();
  let previousGroup: DrawingToolDef['group'] | null = null;
  let currentMagnet: MagnetMode = 'off';

  for (const tool of DRAWING_TOOLS) {
    if (previousGroup !== null && previousGroup !== tool.group) {
      element.appendChild(el('div', 'ochart-rail-sep'));
    }
    previousGroup = tool.group;
    const button = makeButton({
      className: 'ochart-rail-btn',
      iconName: tool.iconName,
      title: `${tool.label}${shortcutHint(tool.action)}`,
      pressed: tool.id === CURSOR_TOOL_ID,
      onClick: () => callbacks.onTool(railToolToEngineTool(tool.id)),
    });
    button.dataset.toolId = tool.id;
    toolButtons.set(tool.id, button);
    element.appendChild(button);
  }

  element.appendChild(el('div', 'ochart-rail-sep'));

  const magnetButton = makeButton({
    className: 'ochart-rail-btn',
    iconName: 'magnet',
    title: 'Magnet: off (Ctrl+Alt+M)',
    pressed: false,
    onClick: () => {
      const next = MAGNET_CYCLE[(MAGNET_CYCLE.indexOf(currentMagnet) + 1) % MAGNET_CYCLE.length] ?? 'off';
      currentMagnet = next;
      callbacks.onMagnet(next);
    },
  });
  magnetButton.dataset.magnetMode = 'off';
  const lockButton = makeButton({ className: 'ochart-rail-btn', iconName: 'lock', title: 'Lock all drawings (Ctrl+Alt+L)', pressed: false, onClick: callbacks.onLock });
  const hideButton = makeButton({ className: 'ochart-rail-btn', iconName: 'eye', title: 'Hide all drawings (Ctrl+Alt+H)', pressed: false, onClick: callbacks.onHide });
  const undoButton = makeButton({ className: 'ochart-rail-btn', iconName: 'undo', title: 'Undo (Ctrl+Z)', onClick: callbacks.onUndo });
  const redoButton = makeButton({ className: 'ochart-rail-btn', iconName: 'redo', title: 'Redo (Ctrl+Y)', onClick: callbacks.onRedo });
  const propertiesButton = makeButton({ className: 'ochart-rail-btn', iconName: 'sliders', title: 'Drawing properties', onClick: callbacks.onProperties });
  const deleteButton = makeButton({ className: 'ochart-rail-btn ochart-rail-danger', iconName: 'trash', title: 'Delete selected drawing (Delete)', onClick: callbacks.onDelete });
  element.append(magnetButton, lockButton, hideButton, undoButton, redoButton, propertiesButton, deleteButton);

  function setPressed(button: HTMLButtonElement, pressed: boolean): void {
    button.classList.toggle('is-active', pressed);
    button.setAttribute('aria-pressed', String(pressed));
  }

  return {
    element,
    update(state) {
      const active = state.activeTool === null ? CURSOR_TOOL_ID : state.activeTool;
      for (const [id, button] of toolButtons) setPressed(button, id === active);
      const magnet = normalizeMagnetMode(state.magnet);
      currentMagnet = magnet;
      magnetButton.dataset.magnetMode = magnet;
      magnetButton.title = `Magnet: ${magnet} (Ctrl+Alt+M)`;
      setPressed(magnetButton, magnet !== 'off');
      setPressed(lockButton, state.locked);
      setPressed(hideButton, state.hidden);
      undoButton.disabled = !state.canUndo;
      redoButton.disabled = !state.canRedo;
    },
  };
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
