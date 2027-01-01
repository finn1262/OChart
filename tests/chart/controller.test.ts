import { afterEach, describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { createChartController } from '../../src/chart/index.js';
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

function installDom(): FakeContainer {
  Object.defineProperty(globalThis, 'window', { value: { devicePixelRatio: 2 }, configurable: true });
  Object.defineProperty(globalThis, 'document', {
    value: { createElement: (tag: string) => {
      if (tag !== 'canvas') throw new Error(`Unexpected element ${tag}`);
      return new FakeCanvas();
    } },
    configurable: true,
  });
  Object.defineProperty(globalThis, 'getComputedStyle', {
    value: () => ({ position: 'relative' }), configurable: true,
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
});