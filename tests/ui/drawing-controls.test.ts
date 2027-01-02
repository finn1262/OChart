import { afterEach, describe, expect, it } from 'vitest';
import type { Drawing, DrawingStyle, StudyInstance, SymbolInfo, Watchlist } from '../../src/shared/types.js';
import { DRAWING_TOOLS as ENGINE_TOOLS } from '../../src/chart/drawings.js';
import {
  CURSOR_TOOL_ID, DRAWING_TOOLS, createDrawingRail, drawingToolGroup,
  normalizeMagnetMode, railToolToEngineTool, type RailState,
} from '../../src/ui/drawing-rail.js';
import { createRightPanel, type RightPanelCallbacks, type RightPanelState } from '../../src/ui/right-panel.js';
import {
  DialogLayer, openDrawingPropertiesDialog, type DrawingPropertiesPatch,
} from '../../src/ui/dialogs.js';

type Listener = (event?: unknown) => void;

/** Minimal DOM double covering the subset used by rail, object tree and dialogs. */
class FakeEl {
  readonly tagName: string;
  className = '';
  textContent = '';
  innerHTML = '';
  title = '';
  type = '';
  value = '';
  checked = false;
  disabled = false;
  hidden = false;
  min = '';
  max = '';
  step = '';
  placeholder = '';
  readonly dataset: Record<string, string> = {};
  readonly style: Record<string, string> = {};
  readonly attributes = new Map<string, string>();
  readonly children: FakeEl[] = [];
  parent: FakeEl | null = null;
  private readonly listeners = new Map<string, Listener[]>();

  readonly classList = {
    toggle: (name: string, force?: boolean): void => {
      const classes = new Set(this.className.split(' ').filter(Boolean));
      const on = force ?? !classes.has(name);
      if (on) classes.add(name);
      else classes.delete(name);
      this.className = [...classes].join(' ');
    },
    contains: (name: string): boolean => this.className.split(' ').includes(name),
  };

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  appendChild<T extends FakeEl>(child: T): T {
    child.parent = this;
    this.children.push(child);
    return child;
  }

  append(...nodes: FakeEl[]): void {
    for (const node of nodes) this.appendChild(node);
  }

  removeChild(child: FakeEl): void {
    const index = this.children.indexOf(child);
    if (index >= 0) this.children.splice(index, 1);
    child.parent = null;
  }

  remove(): void {
    this.parent?.removeChild(this);
  }

  get firstChild(): FakeEl | null {
    return this.children[0] ?? null;
  }

  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  getAttribute(name: string): string | undefined {
    return this.attributes.get(name);
  }

  addEventListener(type: string, listener: Listener): void {
    const existing = this.listeners.get(type) ?? [];
    existing.push(listener);
    this.listeners.set(type, existing);
  }

  dispatch(type: string): void {
    for (const listener of this.listeners.get(type) ?? []) listener();
  }

  querySelectorAll(selector: string): FakeEl[] {
    return walk(this).filter((node) => matchesSelector(node, selector));
  }

  querySelector(selector: string): FakeEl | null {
    return this.querySelectorAll(selector)[0] ?? null;
  }
}

function walk(root: FakeEl): FakeEl[] {
  const result: FakeEl[] = [];
  const visit = (node: FakeEl): void => {
    for (const child of node.children) {
      result.push(child);
      visit(child);
    }
  };
  visit(root);
  return result;
}

function matchesSelector(node: FakeEl, selector: string): boolean {
  if (selector.startsWith('.')) return node.classList.contains(selector.slice(1));
  const attr = /^\[([\w-]+)="([^"]+)"\]$/.exec(selector);
  if (attr) return node.getAttribute(attr[1]!) === attr[2];
  return node.tagName === selector.toUpperCase();
}

function installDom(): HTMLElement {
  const root = new FakeEl('div');
  Object.defineProperty(globalThis, 'document', {
    value: { createElement: (tag: string) => new FakeEl(tag) },
    configurable: true,
  });
  return root as unknown as HTMLElement;
}

function asFake(node: HTMLElement): FakeEl {
  return node as unknown as FakeEl;
}

function findByTitle(root: FakeEl, title: string): FakeEl {
  const found = walk(root).find((node) => node.title === title);
  if (!found) throw new Error(`Missing button titled "${title}"`);
  return found;
}

function findByAttr(root: FakeEl, name: string, value: string): FakeEl {
  const datasetKey = name.startsWith('data-')
    ? name.slice(5).replace(/-([a-z])/g, (_match, char: string) => char.toUpperCase())
    : '';
  const found = walk(root).find((node) => node.getAttribute(name) === value
    || (datasetKey !== '' && node.dataset[datasetKey] === value));
  if (!found) throw new Error(`Missing node with ${name}="${value}"`);
  return found;
}

function click(node: FakeEl): void {
  node.dispatch('click');
}

const symbol: SymbolInfo = { symbol: 'BTCUSDT', description: 'BTC / USDT', venue: 'BINANCE', market: 'spot' };
const watchlist: Watchlist = { id: 'wl', name: 'Watchlist', entries: [{ symbol, lastPrice: 100, changePercent: 1.2 }] };
const study: StudyInstance = { id: 's1', pluginId: 'sma', pane: 'overlay', inputs: {}, styles: {}, visible: true };
const style: DrawingStyle = { color: '#2962ff', lineWidth: 2, lineStyle: 'solid', opacity: 0.8 };
const drawing = (id: string, tool: string, extra: Partial<Drawing> = {}): Drawing => ({
  id, tool,
  anchors: [{ time: 1000, price: 100 }, { time: 2000, price: 120 }],
  style,
  ...extra,
});

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'document');
});

describe('drawing rail catalogue contract', () => {
  it('aligns every rail tool ID with the engine catalogue except cursor', () => {
    const railIds = DRAWING_TOOLS.map((tool) => tool.id);
    expect(new Set(railIds).size).toBe(railIds.length);
    expect(new Set(DRAWING_TOOLS.map((tool) => tool.iconName)).size).toBe(DRAWING_TOOLS.length);
    expect(railIds.filter((id) => id !== CURSOR_TOOL_ID).sort()).toEqual([...ENGINE_TOOLS].sort());
    expect(railToolToEngineTool(CURSOR_TOOL_ID)).toBeNull();
    expect(railToolToEngineTool(null)).toBeNull();
    for (const tool of ENGINE_TOOLS) expect(railToolToEngineTool(tool)).toBe(tool);
    expect(drawingToolGroup('fib-extension')).toBe('shapes');
  });

  it('emits null for cursor, exact IDs for tools and explicit magnet modes', () => {
    installDom();
    const tools: Array<string | null> = [];
    const magnets: string[] = [];
    const rail = createDrawingRail({
      onTool: (tool) => tools.push(tool),
      onMagnet: (mode) => magnets.push(mode),
      onLock: () => {}, onHide: () => {}, onUndo: () => {},
      onRedo: () => {}, onDelete: () => {}, onProperties: () => {},
    });
    const root = asFake(rail.element);
    click(findByTitle(root, 'Cursor (Alt+Q)'));
    expect(tools[0]).toBeNull();
    for (const tool of ENGINE_TOOLS) {
      click(findByAttr(root, 'data-tool-id', tool));
    }
    expect(tools.slice(1)).toEqual([...ENGINE_TOOLS]);

    click(findByAttr(root, 'data-magnet-mode', 'off'));
    expect(magnets[0]).toBe('weak');
    rail.update({ activeTool: null, magnet: 'weak', locked: false, hidden: false, canUndo: false, canRedo: false });
    click(findByAttr(root, 'data-magnet-mode', 'weak'));
    expect(magnets[1]).toBe('strong');
    rail.update({ activeTool: null, magnet: 'strong', locked: false, hidden: false, canUndo: false, canRedo: false });
    click(findByAttr(root, 'data-magnet-mode', 'strong'));
    expect(magnets[2]).toBe('off');

    const state: RailState = { activeTool: 'fib-extension', magnet: 'strong', locked: true, hidden: true, canUndo: true, canRedo: false };
    rail.update(state);
    expect(findByAttr(root, 'data-tool-id', 'fib-extension').getAttribute('aria-pressed')).toBe('true');
    expect(findByAttr(root, 'data-tool-id', 'cursor').getAttribute('aria-pressed')).toBe('false');
    expect(findByTitle(root, 'Magnet: strong (Ctrl+Alt+M)').getAttribute('aria-pressed')).toBe('true');
    expect(findByTitle(root, 'Lock all drawings (Ctrl+Alt+L)').getAttribute('aria-pressed')).toBe('true');
    expect(findByTitle(root, 'Hide all drawings (Ctrl+Alt+H)').getAttribute('aria-pressed')).toBe('true');
    expect(findByTitle(root, 'Redo (Ctrl+Y)').disabled).toBe(true);
    expect(normalizeMagnetMode(true)).toBe('weak');
    expect(normalizeMagnetMode(false)).toBe('off');
  });
});

describe('right panel object tree', () => {
  it('renders groups, flags and per-object actions wired to callbacks', () => {
    installDom();
    const events: string[] = [];
    const callbacks: RightPanelCallbacks = {
      onTab: (tab) => events.push(`tab:${tab}`),
      onSelectSymbol: (s) => events.push(`symbol:${s.symbol}`),
      onAddWatchlist: () => events.push('add-watchlist'),
      onRemoveWatchlist: (key) => events.push(`remove:${key}`),
      onSelectDrawing: (id) => events.push(`select:${id}`),
      onPropertiesDrawing: (id) => events.push(`properties:${id}`),
      onDeleteDrawing: (id) => events.push(`delete:${id}`),
      onToggleLockDrawing: (id) => events.push(`lock:${id}`),
      onToggleHiddenDrawing: (id) => events.push(`hide:${id}`),
      onCloneDrawing: (id) => events.push(`clone:${id}`),
      onReorderDrawing: (id, dir) => events.push(`reorder:${id}:${dir}`),
    };
    const panel = createRightPanel(callbacks);
    const state: RightPanelState = {
      activeTab: 'objects',
      watchlist,
      drawings: [
        drawing('d1', 'trendline', { locked: true, zIndex: 2 }),
        drawing('d2', 'note', { hidden: true, zIndex: 1 }),
        drawing('d3', 'ellipse', { zIndex: 0 }),
      ],
      studies: [study],
      selectedDrawingId: 'd1',
      prices: new Map(),
    };
    panel.update(state);
    const root = asFake(panel.element);
    expect(root.querySelectorAll('.ochart-object-group').length).toBeGreaterThan(1);
    expect(findByAttr(root, 'data-drawing-id', 'd1').classList.contains('is-selected')).toBe(true);
    expect(findByTitle(root, 'Unlock drawing').title).toBe('Unlock drawing');
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd1'), 'Unlock drawing'));
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd2'), 'Show drawing'));
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd2'), 'Bring drawing forward'));
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd3'), 'Send drawing backward'));
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd3'), 'Duplicate drawing'));
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd3'), 'Delete drawing'));
    click(findByTitle(findByAttr(root, 'data-drawing-id', 'd1'), 'Drawing properties'));
    expect(events).toContain('lock:d1');
    expect(events).toContain('hide:d2');
    expect(events).toContain('reorder:d2:forward');
    expect(events).toContain('reorder:d3:backward');
    expect(events).toContain('clone:d3');
    expect(events).toContain('delete:d3');
    expect(events).toContain('properties:d1');
    expect(walk(root).some((node) => node.textContent.includes('Objects (4)'))).toBe(true);
  });

  it('groups drawings by category once and keeps z-order sorting within each group', () => {
    installDom();
    const panel = createRightPanel({
      onTab: () => {}, onSelectSymbol: () => {}, onAddWatchlist: () => {},
      onRemoveWatchlist: () => {}, onSelectDrawing: () => {},
      onPropertiesDrawing: () => {}, onDeleteDrawing: () => {},
    });
    panel.update({
      activeTab: 'objects',
      watchlist,
      drawings: [
        drawing('t1', 'trendline', { zIndex: 0 }),
        drawing('n1', 'note', { zIndex: 1 }),
        drawing('t2', 'trendline', { zIndex: 3 }),
        drawing('e1', 'ellipse', { zIndex: 2 }),
      ],
      studies: [],
      selectedDrawingId: null,
      prices: new Map(),
    });
    const root = asFake(panel.element);
    expect(root.querySelectorAll('.ochart-object-group').map((node) => node.textContent))
      .toEqual(['Trend lines', 'Shapes & levels', 'Annotations']);
    expect(root.querySelectorAll('.ochart-object-row').map((node) => node.dataset.drawingId))
      .toEqual(['t2', 't1', 'e1', 'n1']);
  });
});

describe('drawing properties dialog', () => {
  it('preserves the legacy style-only contract', () => {
    installDom();
    const root = installDom();
    const layer = new DialogLayer(root);
    let applied: DrawingStyle | null = null;
    openDrawingPropertiesDialog(layer, 'trendline', style, (next) => { applied = next; }, () => {});
    const backdrop = root.children[0]!.children[0]!;
    // Text-only controls are hidden for geometric tools such as trend lines.
    expect(walk(backdrop).some((node) => node.getAttribute('aria-label') === 'Font size')).toBe(false);
    expect(walk(backdrop).some((node) => node.getAttribute('aria-label') === 'Label text')).toBe(false);
    click(findByTitle(backdrop, 'Apply drawing style'));
    expect(applied).toEqual(style);
    expect(layer.hasOpen).toBe(false);
  });

  it('edits coordinates, flags, font size and store-aware actions', () => {
    installDom();
    const root = installDom();
    const layer = new DialogLayer(root);
    let patch: DrawingPropertiesPatch | null = null;
    const actions: string[] = [];
    openDrawingPropertiesDialog(layer, 'measure', style, () => {}, () => actions.push('delete'), {
      anchors: [{ time: 1000, price: 100 }, { time: 2000, price: 120 }],
      locked: false,
      hidden: false,
      onApplyPatch: (next) => { patch = next; },
      onToggleLock: () => actions.push('lock'),
      onToggleHidden: () => actions.push('hide'),
      onClone: () => actions.push('clone'),
      onReorder: (dir) => actions.push(`reorder:${dir}`),
    });
    const backdrop = root.children[0]!;
    findByAttr(backdrop, 'aria-label', 'Font size').value = '16';
    findByAttr(backdrop, 'aria-label', 'Anchor 1 time').value = '1500';
    findByAttr(backdrop, 'aria-label', 'Anchor 1 price').value = '105';
    findByAttr(backdrop, 'aria-label', 'Locked').checked = true;
    findByAttr(backdrop, 'aria-label', 'Hidden').checked = true;
    click(findByTitle(backdrop, 'Apply drawing style'));
    expect(patch!.style.fontSize).toBe(16);
    expect(patch!.style.text).toBe('');
    expect(patch!.anchors).toEqual([{ time: 1500, price: 105 }, { time: 2000, price: 120 }]);
    expect(patch!.locked).toBe(true);
    expect(patch!.hidden).toBe(true);
    expect(layer.hasOpen).toBe(false);

    openDrawingPropertiesDialog(layer, 'note', style, () => {}, () => {}, {
      anchors: [{ time: 1000, price: 100 }],
      onApplyPatch: (next) => { patch = next; },
      onToggleLock: () => actions.push('lock'),
      onToggleHidden: () => actions.push('hide'),
      onClone: () => actions.push('clone'),
      onReorder: (dir) => actions.push(`reorder:${dir}`),
    });
    const second = root.children[0]!.children[0]!;
    click(findByTitle(second, 'Lock drawing'));
    click(findByTitle(second, 'Hide drawing'));
    click(findByTitle(second, 'Duplicate drawing'));
    click(findByTitle(second, 'Bring drawing forward'));
    expect(actions).toEqual(['lock', 'hide', 'clone', 'reorder:forward']);
  });

  it('shows label controls for text tools, clears labels and disables style edits when locked', () => {
    installDom();
    const root = installDom();
    const layer = new DialogLayer(root);
    let patch: DrawingPropertiesPatch | null = null;
    openDrawingPropertiesDialog(layer, 'note', style, () => {}, () => {}, {
      anchors: [{ time: 1000, price: 100 }],
      onApplyPatch: (next) => { patch = next; },
    });
    const noteBackdrop = root.children[0]!.children[0]!;
    const labelInput = findByAttr(noteBackdrop, 'aria-label', 'Label text');
    labelInput.value = '';
    findByAttr(noteBackdrop, 'aria-label', 'Font size').value = '14';
    click(findByTitle(noteBackdrop, 'Apply drawing style'));
    expect(patch!.style.text).toBe('');
    expect(patch!.style.fontSize).toBe(14);

    patch = null;
    openDrawingPropertiesDialog(layer, 'trendline', { ...style, text: 'kept', fontSize: 13 }, () => {}, () => {}, {
      anchors: [{ time: 1000, price: 100 }, { time: 2000, price: 120 }],
      locked: true,
      onApplyPatch: (next) => { patch = next; },
    });
    const lockedBackdrop = root.children[0]!.children[0]!;
    expect(findByAttr(lockedBackdrop, 'aria-label', 'Colour').disabled).toBe(true);
    expect(findByAttr(lockedBackdrop, 'aria-label', 'Anchor 1 time').disabled).toBe(true);
    expect(findByAttr(lockedBackdrop, 'aria-label', 'Locked').disabled).toBe(false);
    click(findByTitle(lockedBackdrop, 'Apply drawing style'));
    // Non-text tools preserve existing text fields untouched.
    expect(patch!.style.text).toBe('kept');
    expect(patch!.style.fontSize).toBe(13);
    expect(patch!.locked).toBe(true);
  });

  it('rejects invalid numeric coordinates and style values', () => {
    installDom();
    const root = installDom();
    const layer = new DialogLayer(root);
    let called = false;
    openDrawingPropertiesDialog(layer, 'text', style, () => { called = true; }, () => {}, {
      anchors: [{ time: 1000, price: 100 }],
      onApplyPatch: () => { called = true; },
    });
    const backdrop = root.children[0]!.children[0]!;
    const anchorTime = findByAttr(backdrop, 'aria-label', 'Anchor 1 time');
    anchorTime.value = 'NaN';
    click(findByTitle(backdrop, 'Apply drawing style'));
    expect(called).toBe(false);
    expect(backdrop.querySelector('.ochart-form-error')?.textContent).toContain('finite');
  });
});
