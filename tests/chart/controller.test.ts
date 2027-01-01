import { afterEach, describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { createChartController } from '../../src/chart/index.js';
import { formatDisplayTime } from '../../src/chart/viewport.js';
import { MockDrawContext } from './mock-canvas.js';
import { makeBars } from './fixtures.js';

type Handler = (event: unknown) => void;

class FakeCanvas {
  readonly style: Record<string, string> = {};
  readonly context = new MockDrawContext();
  readonly handlers = new Map<string, Handler>();
  width = 0;
  height = 0;
  removed = false;
  captured = new Set<number>();

  getContext(_id: string): MockDrawContext { return this.context; }
  addEventListener(type: string, listener: Handler): void { this.handlers.set(type, listener); }
  removeEventListener(type: string): void { this.handlers.delete(type); }
  setPointerCapture(id: number): void { this.captured.add(id); }
  releasePointerCapture(id: number): void { this.captured.delete(id); }
  hasPointerCapture(id: number): boolean { return this.captured.has(id); }
  getBoundingClientRect(): { left: number; top: number; width: number; height: number } {
    return { left: 0, top: 0, width: this.width, height: this.height };
  }
  remove(): void { this.removed = true; }
}

class FakeContainer {
  readonly style: Record<string, string> = {};
  readonly children: FakeCanvas[] = [];
  readonly handlers = new Map<string, Handler>();
  clientWidth = 1000;
  clientHeight = 600;
  tabIndex = -1;

  appendChild(canvas: FakeCanvas): void {
    this.children.push(canvas);
    canvas.width = Math.round(this.clientWidth * 2);
    canvas.height = Math.round(this.clientHeight * 2);
  }
  addEventListener(type: string, listener: Handler): void { this.handlers.set(type, listener); }
  removeEventListener(type: string): void { this.handlers.delete(type); }
}

function installDom(cssVars: Record<string, string> = {}): FakeContainer {
  Object.defineProperty(globalThis, 'window', { value: { devicePixelRatio: 2 }, configurable: true });
  Object.defineProperty(globalThis, 'document', {
    value: { createElement: (tag: string) => {
      if (tag !== 'canvas') throw new Error(`Unexpected element ${tag}`);
      return new FakeCanvas();
    } },
    configurable: true,
  });
  Object.defineProperty(globalThis, 'getComputedStyle', {
    value: () => ({
      position: 'relative',
      getPropertyValue: (name: string) => cssVars[name] ?? '',
    }),
    configurable: true,
  });
  return new FakeContainer();
}

function fire(target: { readonly handlers: Map<string, Handler> }, type: string, event: unknown): void {
  const handler = target.handlers.get(type);
  if (!handler) throw new Error(`Missing ${type} handler`);
  handler(event);
}

const pointer = (x: number, y: number, extra: Record<string, unknown> = {}) => ({
  button: 0, pointerId: 1, clientX: x, clientY: y, ctrlKey: false, metaKey: false, shiftKey: false, ...extra,
});

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'window');
  Reflect.deleteProperty(globalThis, 'document');
  Reflect.deleteProperty(globalThis, 'getComputedStyle');
});

describe('ChartController interaction contract', () => {
  it('attaches HiDPI canvases, renders all series types, syncs crosshair and destroys cleanly', () => {
    const container = installDom();
    const controller = createChartController();
    const bars: readonly Bar[] = makeBars(400, { seed: 5 });
    controller.attach(container);
    expect(container.children.length).toBe(2);
    expect(container.children[0]!.width).toBe(2000);
    expect(container.children[0]!.height).toBe(1200);

    const sync: Array<{ time: number | null; price: number | null; source: string }> = [];
    controller.setCrosshairSync((time, price, sourceId) => sync.push({ time, price, source: sourceId }));
    controller.setBars(bars);
    controller.setVolume(true);
    for (const type of ['candles', 'bars', 'line', 'area', 'heikin-ashi'] as const) controller.setChartType(type);
    controller.setPriceScale({ mode: 'log', auto: true, invert: false });
    controller.resize(800, 500);
    expect(container.children[0]!.width).toBe(1600);

    const overlay = container.children[1]!;
    fire(overlay, 'pointermove', pointer(300, 200));
    expect(sync.length).toBeGreaterThan(0);
    const first = sync[sync.length - 1]!;
    expect(first.source).toMatch(/^chart-/);
    expect(bars.some((b) => b.time === first.time)).toBe(true);

    // Ctrl OHLC snap snaps price to one of the hovered bar's OHLC values.
    fire(overlay, 'pointermove', pointer(300, 210, { ctrlKey: true }));
    const snapped = sync[sync.length - 1]!;
    const bar = bars.find((b) => b.time === snapped.time)!;
    expect([bar.open, bar.high, bar.low, bar.close]).toContain(snapped.price);

    const syncedTimes: Array<number | null> = [];
    controller.syncCrosshair(bars[100]!.time, bars[100]!.close);
    expect(overlay.context.ops).toBeGreaterThan(0);
    expect(syncedTimes.length).toBe(0);
    controller.destroy();
    expect(overlay.removed).toBe(true);
    expect(container.children[0]!.removed).toBe(true);
  });

  it('supports drag pan, wheel zoom, keyboard pan/zoom, drawing and undo/redo', () => {
    const container = installDom();
    const controller = createChartController();
    controller.setPriceScale({ mode: 'regular', auto: true, invert: false });
    const bars = makeBars(1000, { seed: 6 });
    controller.attach(container);
    controller.setBars(bars);
    const overlay = container.children[1]!;
    const times: Array<number | null> = [];
    controller.setCrosshairSync((time) => times.push(time));

    fire(overlay, 'pointerdown', pointer(500, 200));
    fire(overlay, 'pointermove', pointer(400, 200));
    fire(overlay, 'pointerup', pointer(400, 200));
    fire(overlay, 'pointermove', pointer(400, 200));
    expect(times.length).toBeGreaterThan(1);

    const beforeZoomTime = times[times.length - 1]!;
    fire(overlay, 'wheel', { clientX: 400, clientY: 200, deltaY: -100, ctrlKey: false, shiftKey: false, preventDefault: () => {} });
    fire(overlay, 'pointermove', pointer(400, 200));
    expect(times[times.length - 1]).toBe(beforeZoomTime); // anchored at cursor

    fire(container, 'keydown', { key: 'ArrowLeft', ctrlKey: false, shiftKey: false, preventDefault: () => {} });
    fire(container, 'keydown', { key: 'ArrowUp', ctrlKey: true, shiftKey: false, preventDefault: () => {} });
    fire(overlay, 'wheel', { clientX: 400, clientY: 200, deltaY: 100, ctrlKey: true, shiftKey: false, preventDefault: () => {} });
    const impl = controller as typeof controller & { readonly priceScale: { readonly auto: boolean } };
    expect(impl.priceScale.auto).toBe(false);
    fire(overlay, 'wheel', { clientX: 400, clientY: 200, deltaY: 100, ctrlKey: false, shiftKey: true, preventDefault: () => {} });

    let changes = 0;
    const unsubscribe = controller.onDrawingsChanged(() => changes++);
    controller.setActiveTool('horizontal-line');
    fire(overlay, 'pointerdown', pointer(300, 250));
    fire(overlay, 'pointermove', pointer(340, 250));
    fire(overlay, 'pointerup', pointer(340, 250));
    expect(controller.getDrawings().length).toBe(1);
    expect(controller.getDrawings()[0]!.tool).toBe('horizontal-line');
    expect(changes).toBe(1);
    controller.undo();
    expect(controller.getDrawings().length).toBe(0);
    controller.redo();
    expect(controller.getDrawings().length).toBe(1);
    unsubscribe();
    controller.destroy();
  });

  it('drags price and time axes, resets on double-click and never creates drawings on axes', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    controller.setBars(makeBars(400, { seed: 17 }));
    const overlay = container.children[1]!;
    const sync: Array<{ time: number | null; price: number | null }> = [];
    controller.setCrosshairSync((time, price) => sync.push({ time, price }));
    controller.setActiveTool('trendline');

    fire(overlay, 'pointermove', pointer(300, 200));
    const beforePrice = sync[sync.length - 1]!.price;
    fire(overlay, 'pointerdown', pointer(950, 200));
    fire(overlay, 'pointermove', pointer(950, 140));
    fire(overlay, 'pointerup', pointer(950, 140));
    expect(controller.getDrawings().length).toBe(0);
    expect((controller as typeof controller & { readonly priceScale: { readonly auto: boolean } }).priceScale.auto).toBe(false);
    fire(overlay, 'pointermove', pointer(300, 200));
    expect(sync[sync.length - 1]!.price).not.toBe(beforePrice);

    fire(overlay, 'dblclick', { clientX: 950, clientY: 200, preventDefault: () => {} });
    fire(overlay, 'pointermove', pointer(300, 200));
    expect(sync[sync.length - 1]!.price).toBeCloseTo(beforePrice!, 6);

    fire(overlay, 'pointermove', pointer(300, 200));
    const beforeTime = sync[sync.length - 1]!.time;
    const impl = controller as typeof controller & { getBarSpacing(): number };
    expect(impl.getBarSpacing()).toBe(8);
    fire(overlay, 'pointerdown', pointer(300, 585));
    fire(overlay, 'pointermove', pointer(380, 585));
    fire(overlay, 'pointerup', pointer(380, 585));
    expect(controller.getDrawings().length).toBe(0);
    expect(impl.getBarSpacing()).toBeGreaterThan(8);
    fire(overlay, 'pointermove', pointer(300, 200));
    expect(sync[sync.length - 1]!.time).not.toBe(beforeTime);

    fire(overlay, 'dblclick', { clientX: 300, clientY: 585, preventDefault: () => {} });
    expect(impl.getBarSpacing()).toBe(8);
    controller.destroy();
  });

  it('consumes grid/magnet/timezone CSS vars, renders hollow candles and leaves document undo to the shell', () => {
    const container = installDom({
      '--grid-visible': '0',
      '--crosshair-magnet': '1',
      '--display-timezone': 'America/New_York',
      '--bar-spacing': '12',
    });
    const controller = createChartController();
    controller.attach(container);
    const impl = controller as typeof controller & { getBarSpacing(): number };
    expect(impl.getBarSpacing()).toBe(12);
    const bars = makeBars(40, { seed: 19, startMs: Date.UTC(2026, 0, 1, 19, 0, 0), stepMs: 3_600_000 });
    controller.setBars(bars);
    const overlay = container.children[1]!;
    const history = container.children[0]!;
    const sync: Array<{ time: number | null; price: number | null }> = [];
    controller.setCrosshairSync((time, price) => sync.push({ time, price }));

    const hiddenGridOps = history.context.ops;
    const expectedAxisLabel = formatDisplayTime(bars[9]!.time, 'America/New_York', true);
    expect(history.context.texts.some((text) => text.includes(expectedAxisLabel))).toBe(true);
    controller.setShowGrid(true);
    expect(history.context.ops).toBeGreaterThan(hiddenGridOps);

    // Magnet crosshair snaps to bar OHLC without holding Ctrl.
    fire(overlay, 'pointermove', pointer(300, 137));
    const snapped = sync[sync.length - 1]!;
    const hovered = bars.find((bar) => bar.time === snapped.time)!;
    expect([hovered.open, hovered.high, hovered.low, hovered.close]).toContain(snapped.price);
    const expectedCrosshairLabel = formatDisplayTime(snapped.time!, 'America/New_York', true);
    expect(overlay.context.texts).toContain(expectedCrosshairLabel);

    controller.setChartType('hollow-candles');
    expect(history.context.ops).toBeGreaterThan(0);

    controller.setActiveTool('horizontal-line');
    fire(overlay, 'pointerdown', pointer(300, 250));
    fire(overlay, 'pointermove', pointer(340, 250));
    fire(overlay, 'pointerup', pointer(340, 250));
    expect(controller.getDrawings().length).toBe(1);
    fire(container, 'keydown', { key: 'z', ctrlKey: true, shiftKey: false, preventDefault: () => {} });
    expect(controller.getDrawings().length).toBe(1); // shell handles Ctrl+Z once
    controller.undo();
    expect(controller.getDrawings().length).toBe(0);
    controller.destroy();
  });

  it('gates cross-pane sync while keeping local hover readout and clearing siblings on disable', () => {
    const container = installDom({ '--sync-crosshair': '1' });
    const controller = createChartController();
    controller.attach(container);
    controller.setBars(makeBars(100, { seed: 21 }));
    const overlay = container.children[1]!;
    const sync: Array<{ time: number | null; price: number | null }> = [];
    const local: Array<{ time: number | null; price: number | null }> = [];
    const impl = controller as typeof controller & {
      setSyncCrosshair(enabled: boolean): void;
      setLocalHoverListener(listener: (time: number | null, price: number | null, sourceId: string) => void): void;
    };
    controller.setCrosshairSync((time, price) => sync.push({ time, price }));
    impl.setLocalHoverListener((time, price) => local.push({ time, price }));

    fire(overlay, 'pointermove', pointer(300, 200));
    expect(sync.length).toBeGreaterThan(0);
    expect(sync[sync.length - 1]!.price).not.toBeNull();
    expect(local.length).toBe(sync.length);

    impl.setSyncCrosshair(false);
    expect(sync[sync.length - 1]).toEqual({ time: null, price: null });
    const afterDisable = sync.length;
    const localBefore = local.length;
    fire(overlay, 'pointermove', pointer(360, 240));
    expect(local.length).toBe(localBefore + 1); // status-bar hover readout keeps updating
    expect(local[local.length - 1]!.price).not.toBeNull();
    expect(sync.length).toBe(afterDisable); // cross-pane propagation suppressed
    fire(overlay, 'pointerleave', pointer(360, 240));
    expect(local[local.length - 1]).toEqual({ time: null, price: null });
    expect(sync.length).toBe(afterDisable);

    (controller as typeof controller & { setAppearance(next: { syncCrosshair?: boolean }): void })
      .setAppearance({ syncCrosshair: true });
    fire(overlay, 'pointermove', pointer(360, 240));
    expect(sync.length).toBeGreaterThan(afterDisable);
    expect(sync[sync.length - 1]!.price).not.toBeNull();
    controller.destroy();
  });

  it('rejects non-finite bar spacing and clears the appearance override on manual axis changes', () => {
    const container = installDom({ '--bar-spacing': '12' });
    const controller = createChartController();
    controller.attach(container);
    controller.setBars(makeBars(400, { seed: 23 }));
    const overlay = container.children[1]!;
    const impl = controller as typeof controller & {
      setAppearance(next: { barSpacing?: number }): void;
      setBarSpacing(spacing: number): void;
      getBarSpacing(): number;
    };
    expect(impl.getBarSpacing()).toBe(12);
    impl.setAppearance({ barSpacing: Number.NaN });
    expect(impl.getBarSpacing()).toBe(12);
    impl.setBarSpacing(Number.NaN);
    expect(impl.getBarSpacing()).toBe(12);
    impl.setBarSpacing(-5);
    expect(impl.getBarSpacing()).toBe(12);

    // Drag the time axis right (zoom in), then change price scale -> appearance sync must not clobber spacing.
    fire(overlay, 'pointerdown', pointer(300, 585));
    fire(overlay, 'pointermove', pointer(380, 585));
    fire(overlay, 'pointerup', pointer(380, 585));
    const dragged = impl.getBarSpacing();
    expect(dragged).toBeGreaterThan(12);
    controller.setPriceScale({ mode: 'regular', auto: true, invert: false });
    expect(impl.getBarSpacing()).toBeCloseTo(dragged, 8);
    controller.destroy();
  });

  it('clears stale crosshair on axis pointerdown and does not re-emit sync while over an axis', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    controller.setBars(makeBars(300, { seed: 29 }));
    const overlay = container.children[1]!;
    const sync: Array<{ time: number | null; price: number | null }> = [];
    controller.setCrosshairSync((time, price) => sync.push({ time, price }));

    fire(overlay, 'pointermove', pointer(300, 200));
    expect(sync[sync.length - 1]!.price).not.toBeNull();
    const beforeAxis = sync.length;
    fire(overlay, 'pointerdown', pointer(950, 200));
    expect(sync.length).toBe(beforeAxis + 1);
    expect(sync[sync.length - 1]).toEqual({ time: null, price: null });
    fire(overlay, 'pointermove', pointer(950, 160));
    expect(sync.length).toBe(beforeAxis + 1);
    fire(overlay, 'pointerup', pointer(950, 160));
    controller.destroy();
  });
});