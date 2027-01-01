import type { IconName } from './icon-names.js';
import { el, makeButton } from './dom.js';
import { SHORTCUT_BINDINGS, formatShortcut, parseShortcut } from './shortcuts.js';

/** Left vertical O-Chart drawing rail wired to ChartController.setActiveTool. */

export interface DrawingToolDef {
  readonly id: string;
  readonly label: string;
  readonly iconName: IconName;
  readonly group: 'cursor' | 'trend' | 'shapes' | 'annotate' | 'forecast';
  readonly action?: keyof typeof SHORTCUT_BINDINGS;
}

export const DRAWING_TOOLS: readonly DrawingToolDef[] = [
  { id: 'cursor', label: 'Cursor', iconName: 'cursor', group: 'cursor', action: 'tool-cursor' },
  { id: 'trendline', label: 'Trend line', iconName: 'trendline', group: 'trend', action: 'tool-trendline' },
  { id: 'ray', label: 'Horizontal ray', iconName: 'ray', group: 'trend', action: 'tool-ray' },
  { id: 'hline', label: 'Horizontal line', iconName: 'hline', group: 'trend', action: 'tool-hline' },
  { id: 'vline', label: 'Vertical line', iconName: 'vline', group: 'trend', action: 'tool-vline' },
  { id: 'crossline', label: 'Cross line', iconName: 'crossline', group: 'trend', action: 'tool-crossline' },
  { id: 'rectangle', label: 'Rectangle', iconName: 'rectangle', group: 'shapes', action: 'tool-rectangle' },
  { id: 'fib', label: 'Fib retracement', iconName: 'fib', group: 'shapes', action: 'tool-fib' },
  { id: 'text', label: 'Text', iconName: 'text', group: 'annotate', action: 'tool-text' },
  { id: 'measure', label: 'Measure', iconName: 'measure', group: 'annotate', action: 'tool-measure' },
  { id: 'brush', label: 'Brush', iconName: 'brush', group: 'annotate', action: 'tool-brush' },
  { id: 'long', label: 'Long position', iconName: 'long', group: 'forecast', action: 'tool-long' },
  { id: 'short', label: 'Short position', iconName: 'short', group: 'forecast', action: 'tool-short' },
];

export interface RailState {
  readonly activeTool: string | null;
  readonly magnet: boolean;
  readonly locked: boolean;
  readonly hidden: boolean;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
}

export interface RailCallbacks {
  readonly onTool: (tool: string | null) => void;
  readonly onMagnet: () => void;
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

export function createDrawingRail(callbacks: RailCallbacks): DrawingRailController {
  const element = el('aside', 'ochart-rail');
  element.setAttribute('aria-label', 'Drawing tools');
  const toolButtons = new Map<string, HTMLButtonElement>();
  let previousGroup: DrawingToolDef['group'] | null = null;

  for (const tool of DRAWING_TOOLS) {
    if (previousGroup !== null && previousGroup !== tool.group) {
      element.appendChild(el('div', 'ochart-rail-sep'));
    }
    previousGroup = tool.group;
    const button = makeButton({
      className: 'ochart-rail-btn',
      iconName: tool.iconName,
      title: `${tool.label}${shortcutHint(tool.action)}`,
      pressed: false,
      onClick: () => callbacks.onTool(tool.id),
    });
    toolButtons.set(tool.id, button);
    element.appendChild(button);
  }

  element.appendChild(el('div', 'ochart-rail-sep'));

  const magnetButton = makeButton({ className: 'ochart-rail-btn', iconName: 'magnet', title: 'Magnet to OHLC (Ctrl+Alt+M)', pressed: false, onClick: callbacks.onMagnet });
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
      for (const [id, button] of toolButtons) setPressed(button, state.activeTool === id);
      setPressed(magnetButton, state.magnet);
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
