import { afterEach, describe, expect, it } from 'vitest';
import { createChartController } from '../../src/chart/index.js';
import { priceRect, RIGHT_AXIS_WIDTH, TIME_AXIS_HEIGHT, type ViewportState } from '../../src/chart/viewport.js';
import { computeStudyPanes, studyPaneRects, type StudyPaneLayout } from '../../src/indicators/panes.js';
import { builtinPlugins } from '../../src/indicators/builtins.js';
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

  getContext(_id: string): MockDrawContext { return this.context; }
  addEventListener(type: string, listener: Handler): void { this.handlers.set(type, listener); }
  removeEventListener(type: string): void { this.handlers.delete(type); }
  remove(): void { this.removed = true; }
  getBoundingClientRect(): { left: number; top: number; width: number; height: number } {
    return { left: 0, top: 0, width: this.width, height: this.height };
  }
}

class FakeContainer {
  readonly style: Record<string, string> = {};
  readonly children: FakeCanvas[] = [];
  readonly handlers = new Map<string, Handler>();
  clientWidth = 900;
  clientHeight = 600;
  tabIndex = -1;

  appendChild(canvas: FakeCanvas): void {
    this.children.push(canvas);
    canvas.width = this.clientWidth;
    canvas.height = this.clientHeight;
  }
  addEventListener(type: string, listener: Handler): void { this.handlers.set(type, listener); }
  removeEventListener(type: string): void { this.handlers.delete(type); }
}

function installDom(): FakeContainer {
  Object.defineProperty(globalThis, 'window', { value: { devicePixelRatio: 1 }, configurable: true });
  Object.defineProperty(globalThis, 'document', {
    value: { createElement: () => new FakeCanvas() },
    configurable: true,
  });
  Object.defineProperty(globalThis, 'getComputedStyle', {
    value: () => ({ position: 'relative', getPropertyValue: () => '' }),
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

function viewportOf(controller: ReturnType<typeof createChartController>): ViewportState {
  return (controller as unknown as { readonly viewport: ViewportState }).viewport;
}

function drawHorizontalLine(controller: ReturnType<typeof createChartController>, canvas: FakeCanvas, y: number): string {
  controller.setActiveTool('horizontal-line');
  fire(canvas, 'pointerdown', pointer(200, y));
  fire(canvas, 'pointermove', pointer(340, y));
  fire(canvas, 'pointerup', pointer(340, y));
  const drawing = controller.getDrawings().at(-1);
  if (!drawing) throw new Error('Expected a new drawing');
  return drawing.id;
}

function makeStudyLayout(barCount: number): StudyPaneLayout {
  const studies = [
    { id: 'rsi-1', pluginId: 'rsi', pane: 1 as const, inputs: { period: 14 }, styles: {}, visible: true },
    { id: 'macd-1', pluginId: 'macd', pane: 2 as const, inputs: {}, styles: {}, visible: true },
  ];
  return computeStudyPanes(studies, {
    plugins: builtinPlugins(),
    plotsByStudy: {
      'rsi-1': [{ id: 'rsi', name: 'RSI', kind: 'line', color: '#4dd0c1', values: Array(barCount).fill(50) }],
      'macd-1': [{ id: 'macd', name: 'MACD', kind: 'line', color: '#4dd0c1', values: Array(barCount).fill(0) }],
    },
  });
}

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'window');
  Reflect.deleteProperty(globalThis, 'document');
  Reflect.deleteProperty(globalThis, 'getComputedStyle');
});

describe('ChartController.hitTestAt', () => {
  it('hit-tests visible drawings by canvas-local coordinates and respects z-order, hidden and locked flags', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    controller.setPriceScale({ mode: 'regular', auto: true, invert: false });
    controller.setBars(makeBars(150, { seed: 31 }));
    const canvas = container.children[1]!;
    const sync: Array<{ time: number | null; price: number | null }> = [];
    controller.setCrosshairSync((time, price) => sync.push({ time, price }));

    expect(controller.hitTestAt(300, 200)).toBeNull();
    expect(controller.hitTestAt(Number.NaN, 200)).toBeNull();
    expect(controller.hitTestAt(890, 200)).toBeNull(); // price axis
    expect(controller.hitTestAt(300, 590)).toBeNull(); // time axis

    const first = drawHorizontalLine(controller, canvas, 250);
    expect(controller.hitTestAt(300, 250)).toEqual({ kind: 'drawing', id: first });
    expect(controller.hitTestAt(400, 250)).toEqual({ kind: 'drawing', id: first });
    expect(controller.hitTestAt(400, 260)).toBeNull();

    // Higher z-index drawing wins where both geometries overlap.
    controller.mutateDrawing(first, { zIndex: 0 });
    const second = drawHorizontalLine(controller, canvas, 250);
    controller.mutateDrawing(second, { zIndex: 5 });
    expect(controller.hitTestAt(400, 250)).toEqual({ kind: 'drawing', id: second });

    // Hidden drawings are invisible to hit-testing; locking keeps them selectable but immutable.
    expect(controller.toggleDrawingHidden(second)).toBe(true);
    expect(controller.hitTestAt(400, 250)).toEqual({ kind: 'drawing', id: first });
    expect(controller.toggleDrawingLock(first)).toBe(true);
    expect(controller.hitTestAt(400, 250)).toEqual({ kind: 'drawing', id: first, locked: true });

    // Selection, Ctrl OHLC snap, locked delete rejection and undo remain intact.
    fire(canvas, 'pointerdown', pointer(400, 250));
    fire(canvas, 'pointermove', pointer(470, 250, { ctrlKey: true }));
    const snapped = sync.at(-1)!;
    const bar = makeBars(150, { seed: 31 }).find((item) => item.time === snapped.time)!;
    expect([bar.open, bar.high, bar.low, bar.close]).toContain(snapped.price);
    expect(controller.removeDrawing(first)).toBe(false);
    expect(controller.toggleDrawingLock(first)).toBe(true);
    expect(controller.removeDrawing(first)).toBe(true);
    expect(controller.hitTestAt(400, 250)).toBeNull();
    controller.undo();
    expect(controller.hitTestAt(400, 250)).toEqual({ kind: 'drawing', id: first });
    controller.destroy();
  });

  it('hit-tests study panes by their rendered rect with the correct study id, after drawings', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    const bars = makeBars(120, { seed: 37 });
    controller.setBars(bars);
    const canvas = container.children[1]!;
    const layout = makeStudyLayout(bars.length);
    controller.setStudyPanes(layout);

    const area = priceRect(viewportOf(controller));
    expect(area.left).toBe(0);
    expect(area.top).toBe(0);
    expect(area.width).toBe(900 - RIGHT_AXIS_WIDTH);
    expect(area.height).toBe(600 - TIME_AXIS_HEIGHT);
    const { panes } = studyPaneRects(area, layout);
    expect(panes).toHaveLength(2);
    const firstRect = panes[0]!.rect;
    const secondRect = panes[1]!.rect;
    const firstY = Math.floor(firstRect.top + firstRect.height / 2);
    const secondY = Math.floor(secondRect.top + secondRect.height / 2);

    expect(controller.hitTestAt(300, 100)).toBeNull(); // empty price area
    expect(controller.hitTestAt(300, firstY)).toEqual({ kind: 'study', id: 'rsi-1' });
    expect(controller.hitTestAt(300, secondY)).toEqual({ kind: 'study', id: 'macd-1' });
    expect(controller.hitTestAt(890, firstY)).toBeNull(); // price axis
    expect(controller.hitTestAt(300, 590)).toBeNull(); // time axis

    // A drawing over a study pane takes precedence; hiding it reveals the study again.
    const id = drawHorizontalLine(controller, canvas, firstY);
    expect(controller.hitTestAt(300, firstY)).toEqual({ kind: 'drawing', id });
    controller.toggleDrawingHidden(id);
    expect(controller.hitTestAt(300, firstY)).toEqual({ kind: 'study', id: 'rsi-1' });

    controller.setStudyPanes(null);
    expect(controller.hitTestAt(300, firstY)).toBeNull();
    controller.destroy();
  });
});
