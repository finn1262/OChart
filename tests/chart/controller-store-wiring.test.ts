import { afterEach, describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { createChartController } from '../../src/chart/index.js';
import { computeStudyPanes } from '../../src/indicators/panes.js';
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

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'window');
  Reflect.deleteProperty(globalThis, 'document');
  Reflect.deleteProperty(globalThis, 'getComputedStyle');
});

describe('Phase 2E shell-to-chart controller wiring', () => {
  it('exposes store-aware drawing mutations that preserve undo history', () => {
    installDom();
    const controller = createChartController();
    const container = new FakeContainer();
    controller.attach(container);
    controller.setBars(makeBars(80, { seed: 3 }));
    const canvas = container.children[1] as FakeCanvas;

    // Draw one trendline through pointer events.
    controller.setActiveTool('trendline');
    fire(canvas, 'pointerdown', pointer(200, 150));
    fire(canvas, 'pointermove', pointer(320, 220));
    fire(canvas, 'pointerup', pointer(320, 220));
    expect(controller.getDrawings()).toHaveLength(1);
    const id = controller.getDrawings()[0]!.id;

    controller.toggleDrawingLock(id);
    expect(controller.getDrawings()[0]!.locked).toBe(true);
    // Content edits of a locked drawing are rejected.
    expect(controller.mutateDrawing(id, { style: { color: '#123456' } })).toBe(false);
    controller.toggleDrawingLock(id);
    expect(controller.toggleDrawingHidden(id)).toBe(true);
    expect(controller.getDrawings()[0]!.hidden).toBe(true);
    const cloned = controller.cloneDrawing(id);
    expect(cloned?.id).not.toBe(id);
    expect(controller.getDrawings()).toHaveLength(2);
    expect(controller.reorderDrawing(id, 'forward')).toBe(true);
    expect(controller.removeDrawing(id)).toBe(true);
    expect(controller.getDrawings()).toHaveLength(1);
    controller.undo();
    expect(controller.getDrawings()).toHaveLength(2);
    controller.redo();
    expect(controller.getDrawings()).toHaveLength(1);
    controller.destroy();
  });

  it('applies magnet modes, shift constraints, local hover, appearance and scale reset', () => {
    installDom();
    const controller = createChartController();
    const container = new FakeContainer();
    controller.attach(container);
    const bars: readonly Bar[] = makeBars(80, { seed: 7 });
    controller.setBars(bars);
    const canvas = container.children[1] as FakeCanvas;

    const hover: Array<number | null> = [];
    controller.setLocalHoverListener((time) => hover.push(time));
    fire(canvas, 'pointermove', pointer(400, 200));
    expect(hover.length).toBeGreaterThan(0);

    controller.setMagnet('strong');
    controller.setAppearance({ showGrid: false, crosshairMode: 'magnet', syncCrosshair: false });
    controller.setMagnet('off');
    controller.setActiveTool('trendline');
    fire(canvas, 'pointerdown', pointer(200, 200));
    fire(canvas, 'pointermove', pointer(320, 260, { shiftKey: true }));
    fire(canvas, 'pointerup', pointer(320, 260, { shiftKey: true }));
    const drawing = controller.getDrawings()[0];
    expect(drawing).toBeDefined();
    expect(drawing!.anchors).toHaveLength(2);

    controller.resetScales();
    expect(controller.getBarSpacing()).toBeGreaterThan(0);
    controller.destroy();
  });

  it('renders separate scaled oscillator panes via computeStudyPanes without throwing', () => {
    installDom();
    const controller = createChartController();
    const container = new FakeContainer();
    controller.attach(container);
    controller.setBars(makeBars(120, { seed: 9 }));
    const study = { id: 'rsi-1', pluginId: 'rsi', pane: 1 as const, inputs: { period: 14 }, styles: {}, visible: true };
    const layout = computeStudyPanes([study], {
      plugins: builtinPlugins(),
      plotsByStudy: { 'rsi-1': [{ id: 'rsi', name: 'RSI', kind: 'line', color: '#4dd0c1', values: Array(120).fill(50) }] },
    });
    expect(layout.panes).toHaveLength(1);
    const before = container.children[0]!.context.texts.length;
    controller.setStudyPanes(layout);
    expect(container.children[0]!.context.texts.length).toBeGreaterThan(before);
    expect(container.children[0]!.context.texts.some((text) => text.includes('Relative Strengt'))).toBe(true);
    expect(container.children[0]!.context.texts).toContain('50.05');
    controller.setStudyPanes(null);
    controller.destroy();
  });
});