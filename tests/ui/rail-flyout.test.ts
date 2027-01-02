import { afterEach, describe, expect, it } from 'vitest';
import {
  DRAWING_TOOLS, RAIL_GROUPS, createDrawingRail, type RailCallbacks, type RailState,
} from '../../src/ui/drawing-rail.js';
import { DRAWING_TOOLS as ENGINE_TOOLS } from '../../src/chart/drawings.js';

type Listener = (event?: unknown) => void;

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
    const existing = this.children.indexOf(child);
    if (existing >= 0) this.children.splice(existing, 1);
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

  dispatch(type: string, event: unknown = {}): void {
    for (const listener of this.listeners.get(type) ?? []) listener(event);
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
  if (attr) {
    const key = attr[1]!.startsWith('data-')
      ? attr[1]!.slice(5).replace(/-([a-z])/g, (_m, c: string) => c.toUpperCase())
      : '';
    return node.getAttribute(attr[1]!) === attr[2] || (key !== '' && node.dataset[key] === attr[2]);
  }
  return node.tagName === selector.toUpperCase();
}

function installDom(): FakeEl {
  const root = new FakeEl('div');
  Object.defineProperty(globalThis, 'document', {
    value: { createElement: (tag: string) => new FakeEl(tag) },
    configurable: true,
  });
  return root;
}

function findByAttr(root: FakeEl, name: string, value: string): FakeEl {
  const key = name.startsWith('data-')
    ? name.slice(5).replace(/-([a-z])/g, (_m, c: string) => c.toUpperCase())
    : '';
  const found = walk(root).find((node) => node.getAttribute(name) === value
    || (key !== '' && node.dataset[key] === value));
  if (!found) throw new Error(`Missing node with ${name}="${value}"`);
  return found;
}

function findByTitle(root: FakeEl, title: string): FakeEl {
  const found = walk(root).find((node) => node.title === title);
  if (!found) throw new Error(`Missing button titled "${title}"`);
  return found;
}

function asFake(node: HTMLElement): FakeEl {
  return node as unknown as FakeEl;
}

const baseState: RailState = {
  activeTool: null, magnet: 'off', locked: false, hidden: false, canUndo: false, canRedo: false,
  favorites: [], usage: {}, stayInDrawingMode: false,
};

function makeRail(overrides: Partial<RailCallbacks> = {}) {
  const calls = {
    tools: [] as Array<string | null>,
    used: [] as string[],
    favorites: [] as string[],
    magnets: [] as string[],
    stay: 0,
    lock: 0,
    hide: 0,
    undo: 0,
    redo: 0,
    properties: 0,
    deleted: 0,
  };
  const rail = createDrawingRail({
    onTool: (tool) => calls.tools.push(tool),
    onMagnet: (mode) => calls.magnets.push(mode),
    onLock: () => { calls.lock++; },
    onHide: () => { calls.hide++; },
    onUndo: () => { calls.undo++; },
    onRedo: () => { calls.redo++; },
    onDelete: () => { calls.deleted++; },
    onProperties: () => { calls.properties++; },
    onToggleFavorite: (id) => calls.favorites.push(id),
    onStayMode: () => { calls.stay++; },
    onToolUsed: (id) => calls.used.push(id),
    ...overrides,
  });
  return { rail, calls, root: asFake(rail.element) };
}

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'document');
});

describe('drawing rail flyouts and favourites', () => {
  it('renders cursor, four group split buttons, actions and hidden flyout panels covering all 24 tools', () => {
    installDom();
    const { root } = makeRail();
    // Every tool exists as a flyout row; the four group main buttons mirror the active primary.
    const toolNodes = walk(root).filter((node) => node.dataset.toolId !== undefined);
    expect(new Set(toolNodes.map((node) => node.dataset.toolId))).toEqual(new Set(DRAWING_TOOLS.map((tool) => tool.id)));
    expect(new Set(toolNodes.map((node) => node.dataset.toolId)).size).toBe(ENGINE_TOOLS.length + 1);
    expect(toolNodes.filter((node) => node.dataset.railFlyoutItem !== undefined).length).toBe(ENGINE_TOOLS.length);
    expect(toolNodes.length).toBe(ENGINE_TOOLS.length + 1 + 4);
    for (const group of RAIL_GROUPS) {
      const trigger = findByAttr(root, 'data-rail-flyout', group.id);
      expect(trigger.getAttribute('aria-expanded')).toBe('false');
      const panel = findByAttr(root, 'data-rail-flyout-panel', group.id);
      expect(panel.hidden).toBe(true);
      for (const toolId of group.tools) {
        expect(walk(panel).some((node) => node.dataset.toolId === toolId)).toBe(true);
      }
    }
    expect(findByAttr(root, 'data-rail-flyout', 'favourites')).toBeDefined();
    expect(findByTitle(root, 'Stay in drawing mode')).toBeDefined();
    expect(findByTitle(root, 'Edit pinned favourites')).toBeDefined();
    expect(findByTitle(root, 'More Trend lines tools')).toBeDefined();
    expect(root.querySelectorAll('.ochart-rail-flyout').length).toBe(5);
  });

  it('opens one flyout at a time, selects a tool, closes, and returns primary button state', () => {
    installDom();
    const { rail, calls, root } = makeRail();
    const trendTrigger = findByAttr(root, 'data-rail-flyout', 'trend');
    const trendPanel = findByAttr(root, 'data-rail-flyout-panel', 'trend');
    const shapesTrigger = findByAttr(root, 'data-rail-flyout', 'shapes');
    const shapesPanel = findByAttr(root, 'data-rail-flyout-panel', 'shapes');

    trendTrigger.dispatch('click');
    expect(trendPanel.hidden).toBe(false);
    expect(trendTrigger.getAttribute('aria-expanded')).toBe('true');

    shapesTrigger.dispatch('click');
    expect(trendPanel.hidden).toBe(true);
    expect(trendTrigger.getAttribute('aria-expanded')).toBe('false');
    expect(shapesPanel.hidden).toBe(false);

    shapesTrigger.dispatch('click');
    expect(shapesPanel.hidden).toBe(true);

    trendTrigger.dispatch('click');
    const rayRow = findByAttr(trendPanel, 'data-rail-flyout-item', 'ray');
    rayRow.dispatch('click');
    expect(calls.tools).toEqual(['ray']);
    expect(calls.used).toEqual(['ray']);
    expect(trendPanel.hidden).toBe(true);

    rail.update({ ...baseState, activeTool: 'ray' });
    const main = findByAttr(root, 'data-tool-id', 'ray');
    expect(main.getAttribute('aria-pressed')).toBe('true');
    expect(main.title).toBe('Ray (Alt+J)');
    expect(walk(root).filter((node) => node.dataset.railGroup === 'trend').map((node) => node.dataset.toolId))
      .toEqual(['ray']);

    rail.update({ ...baseState, activeTool: 'fib-extension' });
    const shapesMain = findByAttr(root, 'data-tool-id', 'fib-extension');
    expect(shapesMain.getAttribute('aria-pressed')).toBe('true');
    expect(shapesMain.title).toBe('Fib extension');
    expect(findByAttr(root, 'data-tool-id', 'cursor').getAttribute('aria-pressed')).toBe('false');

    rail.update({ ...baseState, activeTool: null });
    expect(findByAttr(root, 'data-tool-id', 'cursor').getAttribute('aria-pressed')).toBe('true');
    expect(findByAttr(root, 'data-tool-id', 'trendline').getAttribute('aria-pressed')).toBe('false');
  });

  it('shows most-used tools first and promotes them to the group primary button', () => {
    installDom();
    const { rail, root } = makeRail();
    rail.update({ ...baseState, usage: { ray: 4, 'parallel-channel': 2 } });
    expect(findByAttr(root, 'data-tool-id', 'ray').title).toBe('Ray (Alt+J)');
    const trendPanel = findByAttr(root, 'data-rail-flyout-panel', 'trend');
    const items = trendPanel.querySelectorAll('.ochart-rail-flyout-item').map((node) => node.dataset.toolId);
    expect(items).toEqual(['ray', 'parallel-channel', 'trendline', 'horizontal-ray', 'horizontal-line', 'vertical-line', 'crossline', 'regression-trend']);
    const shapesPanel = findByAttr(root, 'data-rail-flyout-panel', 'shapes');
    expect(shapesPanel.querySelectorAll('.ochart-rail-flyout-item').map((node) => node.dataset.toolId)[0]).toBe('rectangle');
  });

  it('opens the flyout from a flyout trigger with keyboard state attributes', () => {
    installDom();
    const { rail, root } = makeRail();
    rail.update(baseState);
    const trigger = findByAttr(root, 'data-rail-flyout', 'annotate');
    expect(trigger.getAttribute('aria-haspopup')).toBe('menu');
    trigger.dispatch('click');
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    const panel = findByAttr(root, 'data-rail-flyout-panel', 'annotate');
    expect(panel.getAttribute('role')).toBe('menu');
    expect(panel.hidden).toBe(false);
  });

  it('pins and unpins favourites through star buttons, renders pinned buttons and calls their actions', () => {
    installDom();
    const { rail, calls, root } = makeRail();
    const trendPanel = findByAttr(root, 'data-rail-flyout-panel', 'trend');
    const star = findByAttr(trendPanel, 'data-pin-id', 'ray');
    expect(star.getAttribute('aria-pressed')).toBe('false');
    expect(star.title).toBe('Pin Ray to favourites');
    star.dispatch('click');
    expect(calls.favorites).toEqual(['ray']);

    const pinnedSection = root.querySelector('.ochart-rail-pinned')!;
    expect(pinnedSection.hidden).toBe(true);

    rail.update({ ...baseState, favorites: ['ray', 'action:stay'], stayInDrawingMode: true });
    expect(pinnedSection.hidden).toBe(false);
    expect(findByAttr(trendPanel, 'data-pin-id', 'ray').getAttribute('aria-pressed')).toBe('true');
    expect(findByAttr(trendPanel, 'data-pin-id', 'ray').title).toBe('Unpin Ray');
    const pinnedRay = findByAttr(root, 'data-pinned-id', 'tool:ray');
    expect(pinnedRay.title).toBe('Ray (Alt+J) (pinned)');
    pinnedRay.dispatch('click');
    expect(calls.tools).toEqual(['ray']);
    expect(calls.used).toEqual(['ray']);
    const pinnedStay = findByAttr(root, 'data-pinned-id', 'action:stay');
    expect(pinnedStay.title).toBe('Stay in drawing mode (pinned)');
    expect(pinnedStay.getAttribute('aria-pressed')).toBe('true');
    pinnedStay.dispatch('click');
    expect(calls.stay).toBe(1);

    // Pinning an action from the favourites manager flyout.
    const favouritesPanel = findByAttr(root, 'data-rail-flyout-panel', 'favourites');
    findByAttr(favouritesPanel, 'data-pin-id', 'action:magnet').dispatch('click');
    expect(calls.favorites).toEqual(['ray', 'action:magnet']);

    // Cap: never render more than four pinned buttons.
    rail.update({ ...baseState, favorites: ['ray', 'brush', 'text', 'note', 'arrow', 'measure', 'action:lock'] });
    expect(pinnedSection.querySelectorAll('.ochart-rail-pinned-btn').length).toBe(4);
  });

  it('toggles stay mode and keeps action wiring intact', () => {
    installDom();
    const { rail, calls, root } = makeRail();
    findByTitle(root, 'Stay in drawing mode').dispatch('click');
    expect(calls.stay).toBe(1);
    rail.update({ ...baseState, stayInDrawingMode: true });
    expect(findByTitle(root, 'Stay in drawing mode').getAttribute('aria-pressed')).toBe('true');
    findByTitle(root, 'Lock all drawings (Ctrl+Alt+L)').dispatch('click');
    findByTitle(root, 'Hide all drawings (Ctrl+Alt+H)').dispatch('click');
    findByTitle(root, 'Undo (Ctrl+Z)').dispatch('click');
    findByTitle(root, 'Redo (Ctrl+Y)').dispatch('click');
    findByTitle(root, 'Drawing properties').dispatch('click');
    findByTitle(root, 'Delete selected drawing (Delete)').dispatch('click');
    expect([calls.lock, calls.hide, calls.undo, calls.redo, calls.properties, calls.deleted]).toEqual([1, 1, 1, 1, 1, 1]);
  });
});
