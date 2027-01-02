import { afterEach, describe, expect, it } from 'vitest';
import {
  PopoverLayer, buildContextMenu, contextMenuTargetAt, createChartContextMenu,
  dispatchContextMenuAction, openBarSpacingMenu, openChartTypeMenu, openDisplayTimezoneMenu,
  openMoreMenu, openTimeframeMenu,
  type ChartContextMenuCallbacks, type ChartContextMenuState,
} from '../../src/ui/popovers.js';
import { appearanceToCssVars, DEFAULT_APPEARANCE, readAppearanceVars, validateAppearance } from '../../src/ui/settings.js';
import { createStatusBar } from '../../src/ui/status-bar.js';

type Handler = (event: unknown) => void;

class FakeElement {
  readonly tagName: string;
  readonly children: FakeElement[] = [];
  readonly dataset: Record<string, string> = {};
  readonly style: Record<string, string> & { setProperty(name: string, value: string): void };
  readonly attributes = new Map<string, string>();
  readonly handlers = new Map<string, Handler[]>();
  className = '';
  private _text = '';
  get textContent(): string {
    return this.children.length > 0 ? this.children.map((child) => child.textContent).join('') : this._text;
  }
  set textContent(value: string) {
    this._text = value;
    this.children.length = 0;
  }
  innerHTML = '';
  title = '';
  type = '';
  value = '';
  placeholder = '';
  hidden = false;
  disabled = false;
  tabIndex = -1;
  clientWidth = 1000;
  clientHeight = 600;
  offsetWidth = 250;
  offsetHeight = 300;
  focused = false;
  detached = false;

  constructor(tag: string) {
    this.tagName = tag.toUpperCase();
    this.style = {
      setProperty(name: string, cssValue: string) { this[name] = cssValue; },
    };
  }

  get firstChild(): FakeElement | null { return this.children[0] ?? null; }
  appendChild(child: FakeElement): FakeElement {
    this.children.push(child);
    child.parent = this;
    child.detached = false;
    return child;
  }
  append(...nodes: FakeElement[]): void { for (const node of nodes) this.appendChild(node); }
  removeChild(child: FakeElement): void {
    const index = this.children.indexOf(child);
    if (index >= 0) this.children.splice(index, 1);
    child.parent = null;
    child.detached = true;
  }
  remove(): void { this.parent?.removeChild(this); }
  parent: FakeElement | null = null;
  setAttribute(name: string, value: string): void { this.attributes.set(name, value); }
  getAttribute(name: string): string | undefined { return this.attributes.get(name); }
  addEventListener(type: string, listener: Handler): void {
    const list = this.handlers.get(type) ?? [];
    list.push(listener);
    this.handlers.set(type, list);
  }
  removeEventListener(type: string, listener: Handler): void {
    const list = this.handlers.get(type);
    if (!list) return;
    const index = list.indexOf(listener);
    if (index >= 0) list.splice(index, 1);
  }
  dispatch(type: string, event: Record<string, unknown> = {}): void {
    const payload = { preventDefault: () => {}, stopPropagation: () => {}, ...event };
    for (const listener of [...(this.handlers.get(type) ?? [])]) listener(payload);
  }
  focus(): void { this.focused = true; }
  getBoundingClientRect(): { left: number; top: number; width: number; height: number } {
    // Real browsers report an all-zero rect once an element is detached from the DOM.
    if (this.detached) return { left: 0, top: 0, width: 0, height: 0 };
    return { left: 0, top: 0, width: this.clientWidth, height: this.clientHeight };
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()]);
  }
}

function installDom(vars: Record<string, string> = {}): FakeElement {
  const root = new FakeElement('div');
  Object.defineProperty(globalThis, 'document', {
    value: {
      createElement: (tag: string) => {
        const node = new FakeElement(tag);
        node.parent = root; // PopoverLayer and DialogLayer append to root; remove should work.
        return node;
      },
    },
    configurable: true,
  });
  Object.defineProperty(globalThis, 'getComputedStyle', {
    value: () => ({ getPropertyValue: (name: string) => vars[name] ?? '' }),
    configurable: true,
  });
  return root;
}

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'document');
  Reflect.deleteProperty(globalThis, 'getComputedStyle');
});

const baseState: ChartContextMenuState = {
  chartType: 'candles',
  showGrid: true,
  crosshairMode: 'normal',
  syncCrosshair: true,
  displayTimezone: 'UTC',
  barSpacing: 8,
  magnetStrength: 'weak',
  volume: true,
};

function makeCallbacks(state: ChartContextMenuState = baseState): ChartContextMenuCallbacks & {
  readonly calls: Array<{ action: string; value?: number | string }>;
} {
  const calls: Array<{ action: string; value?: number | string }> = [];
  const record = (action: string, value?: number | string): void => {
    calls.push(value === undefined ? { action } : { action, value });
  };
  return {
    calls,
    getState: () => state,
    onChartType: (type) => record('chartType', type),
    onToggleGrid: () => record('toggleGrid'),
    onToggleCrosshairMagnet: () => record('toggleCrosshairMagnet'),
    onMagnetStrength: (mode) => record('magnetStrength', mode),
    onToggleSyncCrosshair: () => record('toggleSyncCrosshair'),
    onToggleVolume: () => record('toggleVolume'),
    onDisplayTimezone: (zone) => record('displayTimezone', zone),
    onBarSpacing: (spacing) => record('barSpacing', spacing),
    onAutoScale: () => record('autoScale'),
    onResetPriceScale: () => record('resetPriceScale'),
    onResetTimeScale: () => record('resetTimeScale'),
    onAddDrawing: () => record('addDrawing'),
    onDrawingProperties: (id) => record('drawingProperties', id),
    onDuplicateDrawing: (id) => record('duplicateDrawing', id),
    onToggleDrawingLock: (id) => record('toggleDrawingLock', id),
    onToggleDrawingHidden: (id) => record('toggleDrawingHidden', id),
    onDeleteDrawing: (id) => record('deleteDrawing', id),
    onAddStudy: () => record('addStudy'),
    onEditStudy: (id) => record('editStudy', id),
    onToggleStudy: (id) => record('toggleStudy', id),
    onRemoveStudy: (id) => record('removeStudy', id),
  };
}

describe('chart context menus', () => {
  it('maps canvas coordinates to the right target', () => {
    expect(contextMenuTargetAt(300, 200, 1000, 600)).toEqual({ target: 'chart', id: null });
    expect(contextMenuTargetAt(950, 200, 1000, 600)).toEqual({ target: 'price-axis', id: null });
    expect(contextMenuTargetAt(300, 585, 1000, 600)).toEqual({ target: 'time-axis', id: null });
    const hitTest = (x: number, y: number) =>
      x > 100 && y > 100 ? { kind: 'drawing' as const, id: 'd-1' } : null;
    expect(contextMenuTargetAt(200, 200, 1000, 600, hitTest)).toEqual({ target: 'drawing', id: 'd-1' });
    expect(contextMenuTargetAt(50, 50, 1000, 600, hitTest)).toEqual({ target: 'chart', id: null });
  });

  it('builds target-specific actions for chart, axes, drawings and studies', () => {
    const chart = buildContextMenu(baseState, 'chart');
    expect(chart.map((item) => item.action)).toContain('hollow-candles');
    expect(chart.map((item) => item.action)).toContain('toggle-sync-crosshair');
    expect(chart.find((item) => item.action === 'toggle-grid')?.checked).toBe(true);
    expect(buildContextMenu(baseState, 'price-axis').map((item) => item.action)).toContain('magnet-strong');
    expect(buildContextMenu(baseState, 'time-axis').map((item) => item.action)).toContain('display-timezone');
    expect(buildContextMenu(baseState, 'drawing', 'd-7').map((item) => item.targetId)).toEqual(['d-7', 'd-7', 'd-7', 'd-7', 'd-7']);
    expect(buildContextMenu(baseState, 'study', 's-3').map((item) => item.action)).toContain('remove-study');
  });

  it('dispatches menu items to their callbacks', () => {
    const state: ChartContextMenuState = { ...baseState, drawingLocked: true, studyVisible: false };
    const callbacks = makeCallbacks(state);
    expect(dispatchContextMenuAction({ id: 'candles', label: '', action: 'hollow-candles' }, callbacks, state)).toBe(true);
    expect(dispatchContextMenuAction({ id: 'tz', label: '', action: 'display-timezone', value: 'Asia/Tokyo' }, callbacks, state)).toBe(true);
    expect(dispatchContextMenuAction({ id: 'sp', label: '', action: 'bar-spacing', value: 14 }, callbacks, state)).toBe(true);
    expect(dispatchContextMenuAction({ id: 'del', label: '', action: 'delete-drawing', targetId: 'd-9' }, callbacks, state)).toBe(true);
    expect(dispatchContextMenuAction({ id: 'mag', label: '', action: 'magnet-strong' }, callbacks, state)).toBe(true);
    expect(callbacks.calls).toEqual([
      { action: 'chartType', value: 'hollow-candles' },
      { action: 'displayTimezone', value: 'Asia/Tokyo' },
      { action: 'barSpacing', value: 14 },
      { action: 'deleteDrawing', value: 'd-9' },
      { action: 'magnetStrength', value: 'strong' },
    ]);
  });

  it('opens a right-click menu, runs actions and supports keyboard navigation', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const target = new FakeElement('div');
    const callbacks = makeCallbacks();
    const menu = createChartContextMenu(layer, target as unknown as HTMLElement, callbacks);

    target.dispatch('contextmenu', { clientX: 950, clientY: 200 });
    expect(layer.hasOpen).toBe(true);
    const priceMenu = layer.element.children[0]!.descendants().find((node) => node.getAttribute('role') === 'menu');
    expect(priceMenu?.getAttribute('aria-label')).toBe('price-axis context menu');
    const resetRow = layer.element.descendants().find((node) => node.dataset.action === 'reset-price-scale');
    resetRow?.dispatch('click');
    expect(callbacks.calls).toContainEqual({ action: 'resetPriceScale' });
    expect(layer.hasOpen).toBe(false);

    target.dispatch('contextmenu', { clientX: 300, clientY: 585 });
    const timeMenu = layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'time-axis context menu');
    expect(timeMenu).toBeDefined();
    timeMenu!.dispatch('keydown', { key: 'ArrowDown' });
    timeMenu!.dispatch('keydown', { key: 'Enter' });
    expect(callbacks.calls.some((call) => call.action === 'toggleSyncCrosshair')).toBe(true);
    expect(layer.hasOpen).toBe(false);

    target.dispatch('contextmenu', { clientX: 300, clientY: 200 });
    const chartMenu = layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'chart context menu');
    chartMenu!.dispatch('keydown', { key: 'Escape' });
    expect(layer.hasOpen).toBe(false);
    menu.destroy();
  });

  it('selects drawing actions via hitTest', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const target = new FakeElement('div');
    const base = makeCallbacks();
    const callbacks: ChartContextMenuCallbacks = {
      ...base,
      hitTest: () => ({ kind: 'drawing', id: 'd-42' }),
    };
    const menu = createChartContextMenu(layer, target as unknown as HTMLElement, callbacks);
    target.dispatch('contextmenu', { clientX: 300, clientY: 200 });
    expect(layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'drawing context menu')).toBeDefined();
    layer.element.descendants().find((node) => node.dataset.action === 'delete-drawing')?.dispatch('click');
    expect(base.calls).toContainEqual({ action: 'deleteDrawing', value: 'd-42' });
    menu.destroy();
  });

  it('uses canvas hitTest results for locked drawings, studies and empty chart areas', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const target = new FakeElement('div');
    const base = makeCallbacks({ ...baseState, drawingLocked: false });
    const callbacks: ChartContextMenuCallbacks = {
      ...base,
      hitTest: (x, y) => {
        if (x > 200 && x < 260) return { kind: 'drawing', id: 'd-lock', locked: true };
        if (y > 450) return { kind: 'study', id: 'rsi-1' };
        return null;
      },
    };
    const menu = createChartContextMenu(layer, target as unknown as HTMLElement, callbacks);

    expect(contextMenuTargetAt(230, 200, 1000, 600, callbacks.hitTest)).toEqual({ target: 'drawing', id: 'd-lock' });
    expect(contextMenuTargetAt(300, 500, 1000, 600, callbacks.hitTest)).toEqual({ target: 'study', id: 'rsi-1' });
    expect(contextMenuTargetAt(300, 200, 1000, 600, callbacks.hitTest)).toEqual({ target: 'chart', id: null });

    target.dispatch('contextmenu', { clientX: 230, clientY: 200 });
    expect(layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'drawing context menu')).toBeDefined();
    const unlock = layer.element.descendants().find((node) => node.dataset.action === 'toggle-drawing-lock');
    expect(unlock?.textContent).toBe('Unlock');
    unlock?.dispatch('click');
    expect(base.calls).toContainEqual({ action: 'toggleDrawingLock', value: 'd-lock' });

    target.dispatch('contextmenu', { clientX: 300, clientY: 500 });
    expect(layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'study context menu')).toBeDefined();
    layer.element.descendants().find((node) => node.dataset.action === 'remove-study')?.dispatch('click');
    expect(base.calls).toContainEqual({ action: 'removeStudy', value: 'rsi-1' });

    target.dispatch('contextmenu', { clientX: 300, clientY: 200 });
    expect(layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'chart context menu')).toBeDefined();
    menu.destroy();
  });

  it('keeps the timezone submenu rendered at the right-click origin after parent detach', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const target = new FakeElement('div');
    const callbacks = makeCallbacks();
    const menu = createChartContextMenu(layer, target as unknown as HTMLElement, callbacks);

    const clickX = 420;
    const clickY = 250;
    target.dispatch('contextmenu', { clientX: clickX, clientY: clickY });
    const parentWrapper = layer.element.children[0]!;
    expect(parentWrapper.style.left).toBe(`${clickX}px`);
    expect(parentWrapper.style.top).toBe(`${clickY}px`);
    const tzRow = layer.element.descendants().find((node) => node.dataset.action === 'display-timezone');
    expect(tzRow).toBeDefined();
    tzRow!.dispatch('click');
    // The parent menu is detached so its getBoundingClientRect() is all zeros.
    expect(parentWrapper.detached).toBe(true);
    expect(parentWrapper.getBoundingClientRect().width).toBe(0);
    expect(layer.hasOpen).toBe(true);
    const submenuWrapper = layer.element.children[0]!;
    expect(submenuWrapper.style.left).toBe(`${clickX}px`);
    expect(submenuWrapper.style.top).toBe(`${clickY}px`);
    const submenu = submenuWrapper.descendants().find((node) => node.textContent.includes('Display time zone (view only)'));
    expect(submenu).toBeDefined();
    expect(submenu!.descendants().some((node) => node.textContent === 'Asia/Tokyo')).toBe(true);
    submenu!.descendants().find((node) => node.textContent === 'Asia/Tokyo')?.dispatch('click');
    expect(callbacks.calls).toContainEqual({ action: 'displayTimezone', value: 'Asia/Tokyo' });
    expect(layer.hasOpen).toBe(false);
    menu.destroy();
  });

  it('offers hollow candles, display timezone and bar spacing in popover menus', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const anchor = new FakeElement('button');

    const selectedTypes: string[] = [];
    openChartTypeMenu(layer, anchor as unknown as HTMLElement, 'candles', (type) => selectedTypes.push(type));
    layer.element.descendants().find((node) => node.textContent === 'Hollow candles')?.dispatch('click');
    expect(selectedTypes).toEqual(['hollow-candles']);

    const selectedZones: string[] = [];
    openDisplayTimezoneMenu(layer, anchor as unknown as HTMLElement, 'UTC', (zone) => selectedZones.push(zone));
    layer.element.descendants().find((node) => node.textContent === 'Asia/Tokyo')?.dispatch('click');
    expect(selectedZones).toEqual(['Asia/Tokyo']);

    const selectedSpacing: number[] = [];
    openBarSpacingMenu(layer, anchor as unknown as HTMLElement, 8, (spacing) => selectedSpacing.push(spacing));
    layer.element.descendants().find((node) => node.textContent === '14px')?.dispatch('click');
    expect(selectedSpacing).toEqual([14]);
  });

  it('validates and round-trips appearance vars including showGrid, magnet and timezone', () => {
    installDom({
      '--grid-visible': '0',
      '--crosshair-magnet': '1',
      '--sync-crosshair': '0',
      '--magnet-strength': 'strong',
      '--display-timezone': 'Europe/Berlin',
      '--bar-spacing': '11',
    });
    const valid = validateAppearance({
      ...DEFAULT_APPEARANCE,
      showGrid: false,
      crosshairMode: 'magnet',
      syncCrosshair: false,
      magnetStrength: 'strong',
      displayTimezone: 'Europe/Berlin',
      barSpacing: 11,
    });
    expect(valid).not.toBeNull();
    const vars = appearanceToCssVars(valid!);
    expect(vars['--grid-visible']).toBe('0');
    expect(vars['--crosshair-magnet']).toBe('1');
    expect(vars['--sync-crosshair']).toBe('0');
    expect(vars['--magnet-strength']).toBe('strong');
    expect(readAppearanceVars(new FakeElement('div') as unknown as HTMLElement)).toEqual({
      showGrid: false,
      crosshairMode: 'magnet',
      syncCrosshair: false,
      magnetStrength: 'strong',
      displayTimezone: 'Europe/Berlin',
      barSpacing: 11,
    });
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, displayTimezone: 'Invalid/Zone' })).toBeNull();
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, magnetStrength: 'medium' })).toBeNull();

    const status = createStatusBar();
    status.update({
      feed: 'LIVE',
      ohlc: 'O 1 H 2 L 0 C 1',
      clock: '19:00 UTC',
      platform: 'win32',
      version: '0.2.0',
      displayTimezone: 'Europe/Berlin',
    });
    expect(status.element.textContent).toContain('Europe/Berlin');
  });

  it('accepts range timeframes like 10R in the custom interval box (#247)', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const picked: Array<{ value: number; unit: string }> = [];
    openTimeframeMenu(layer, null, { id: '1m', value: 1, unit: 'minutes' }, (tf) => picked.push({ value: tf.value, unit: tf.unit }));
    const input = layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'Custom interval');
    const form = layer.element.descendants().find((node) => node.tagName === 'FORM');
    expect(input).toBeDefined();
    expect(form).toBeDefined();
    input!.value = '10R';
    form!.dispatch('submit');
    expect(picked).toEqual([{ value: 10, unit: 'ranges' }]);

    layer.closeAll();
    const invalid: string[] = [];
    openTimeframeMenu(layer, null, { id: '1m', value: 1, unit: 'minutes' }, (tf) => invalid.push(tf.id));
    const input2 = layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'Custom interval');
    const form2 = layer.element.descendants().find((node) => node.tagName === 'FORM');
    input2!.value = 'abc';
    form2!.dispatch('submit');
    expect(invalid).toEqual([]);
    const error = layer.element.descendants().find((node) => node.textContent.includes('range bars'));
    expect(error).toBeDefined();
    input2!.value = '4H';
    form2!.dispatch('submit');
    expect(invalid).toEqual(['4H']);
  });

  it('exposes stay-in-drawing-mode in the More menu and countdown in the status bar', () => {
    installDom();
    const root = new FakeElement('div');
    const layer = new PopoverLayer(root as unknown as HTMLElement);
    const anchor = new FakeElement('button');
    let toggled = 0;
    openMoreMenu(layer, anchor as unknown as HTMLElement, {
      onFavourites: () => {}, onRange: () => {}, onImportExport: () => {}, onAlerts: () => {},
      onReplay: () => {}, onToggleRightPanel: () => {}, onToggleBottomPanel: () => {},
      replayActive: false, showRightPanel: true, showBottomPanel: false,
      stayInDrawingMode: true, onToggleStayMode: () => { toggled++; },
    });
    const stayRow = layer.element.descendants().find((node) => node.getAttribute('aria-label') === 'Stay in drawing mode');
    expect(stayRow?.getAttribute('aria-checked')).toBe('true');
    stayRow?.dispatch('click');
    expect(toggled).toBe(1);
    expect(layer.hasOpen).toBe(false);

    const status = createStatusBar();
    status.update({
      feed: 'LIVE', ohlc: 'O 1', clock: '19:00 UTC', platform: 'win32', version: '0.4.0',
      countdown: '02:31', countdownActive: true,
    });
    const label = status.element.descendants().find((node) => node.className === 'ochart-status-countdown');
    expect(label?.textContent).toBe('CLOSE 02:31');
    expect(label?.dataset.state).toBe('running');
    expect(label?.hidden).toBe(false);
    status.update({
      feed: 'LIVE', ohlc: 'O 1', clock: '19:00 UTC', platform: 'win32', version: '0.4.0',
      countdown: '—', countdownActive: false,
    });
    expect(label?.textContent).toBe('CLOSE —');
    expect(label?.dataset.state).toBe('inactive');
  });
});
