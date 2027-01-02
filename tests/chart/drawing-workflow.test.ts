import { afterEach, describe, expect, it } from 'vitest';
import type { Bar, Drawing } from '../../src/shared/types.js';
import { createChartController } from '../../src/chart/index.js';
import { PriceMapper } from '../../src/chart/scales.js';
import {
  nearestBarIndex, priceRect, TimeMapper, type ViewportState,
} from '../../src/chart/viewport.js';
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
  removeEventListener(type: string, _listener: Handler): void { this.handlers.delete(type); }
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
  removeEventListener(type: string, _listener: Handler): void { this.handlers.delete(type); }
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

interface Harness {
  readonly container: FakeContainer;
  readonly controller: ReturnType<typeof createChartController>;
  readonly overlay: FakeCanvas;
  readonly history: FakeCanvas;
  readonly bars: Bar[];
}

function setup(count = 80, seed = 231): Harness {
  const container = installDom();
  const controller = createChartController();
  controller.attach(container);
  controller.setPriceScale({ mode: 'regular', auto: true, invert: false });
  controller.setMagnet('off');
  const bars = makeBars(count, { seed });
  controller.setBars(bars);
  return {
    container, controller, overlay: container.children[1]!, history: container.children[0]!, bars,
  };
}

function viewGeometry(harness: Harness): { readonly rect: ReturnType<typeof priceRect>; readonly time: TimeMapper; readonly price: PriceMapper; readonly vp: ViewportState } {
  const vp = viewportOf(harness.controller);
  const rect = priceRect(vp);
  return {
    vp,
    rect,
    time: new TimeMapper(vp.firstVisibleIndex, vp.barSpacing, rect.left, harness.bars),
    price: new PriceMapper(rect, vp.priceRange, vp.priceScale),
  };
}

function timeAtX(harness: Harness, x: number): number {
  const { vp, time } = viewGeometry(harness);
  const bars = vp.bars;
  const fractional = time.indexAtX(x);
  const i0 = Math.max(0, Math.min(bars.length - 1, Math.floor(fractional)));
  const i1 = Math.max(0, Math.min(bars.length - 1, i0 + 1));
  const b0 = bars[i0]!;
  const b1 = bars[i1]!;
  if (i0 === i1) return b0.time;
  const t = Math.max(0, Math.min(1, fractional - i0));
  return b0.time + (b1.time - b0.time) * t;
}

function nearestOhlcPrice(bar: Bar, y: number, priceMapper: PriceMapper): number {
  let best = bar.open;
  let bestDist = Infinity;
  for (const candidate of [bar.open, bar.high, bar.low, bar.close]) {
    const dist = Math.abs(priceMapper.map(candidate) - y);
    if (dist < bestDist) {
      bestDist = dist;
      best = candidate;
    }
  }
  return best;
}

function drawTrendline(harness: Harness, x1: number, y1: number, x2: number, y2: number, extra: Record<string, unknown> = {}): Drawing {
  harness.controller.setActiveTool('trendline');
  fire(harness.overlay, 'pointerdown', pointer(x1, y1, extra));
  fire(harness.overlay, 'pointermove', pointer(x2, y2, extra));
  fire(harness.overlay, 'pointerup', pointer(x2, y2, extra));
  const drawing = harness.controller.getDrawings().at(-1);
  if (!drawing) throw new Error('Expected a drawing');
  return drawing;
}

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'window');
  Reflect.deleteProperty(globalThis, 'document');
  Reflect.deleteProperty(globalThis, 'getComputedStyle');
});

describe('Drawing workflow controller contract (#231)', () => {
  it('one-shot tools clear after a drawing and notify tool completion; stay mode keeps the tool', () => {
    const harness = setup();
    const { controller, overlay } = harness;
    const completed: number[] = [];
    const toolChanges: Array<string | null> = [];
    const selections: Array<string | null> = [];
    controller.onToolComplete?.(() => completed.push(completed.length + 1));
    controller.onActiveToolChange?.((tool) => toolChanges.push(tool));
    controller.onSelectionChange?.((id) => selections.push(id));

    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(160, 150));
    fire(overlay, 'pointermove', pointer(320, 220));
    fire(overlay, 'pointerup', pointer(320, 220));
    expect(controller.getDrawings()).toHaveLength(1);
    expect(completed).toEqual([1]);
    expect(toolChanges).toEqual([null]);
    expect(selections.at(-1)).toBe(controller.getDrawings()[0]!.id);

    // One-shot cleared the tool: the next drag pans instead of creating another drawing.
    fire(overlay, 'pointerdown', pointer(500, 300));
    fire(overlay, 'pointermove', pointer(450, 300));
    fire(overlay, 'pointerup', pointer(450, 300));
    expect(controller.getDrawings()).toHaveLength(1);

    controller.setStayInDrawingMode?.(true);
    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(120, 160));
    fire(overlay, 'pointermove', pointer(220, 210));
    fire(overlay, 'pointerup', pointer(220, 210));
    expect(controller.getDrawings()).toHaveLength(2);
    expect(completed).toEqual([1, 2]);
    // Stay mode keeps the tool active for the next drag.
    fire(overlay, 'pointerdown', pointer(260, 120));
    fire(overlay, 'pointermove', pointer(360, 180));
    fire(overlay, 'pointerup', pointer(360, 180));
    expect(controller.getDrawings()).toHaveLength(3);
    expect(completed).toEqual([1, 2, 3]);
    expect(toolChanges).toEqual([null]);

    controller.setStayInDrawingMode?.(false);
    fire(overlay, 'pointerdown', pointer(100, 260));
    fire(overlay, 'pointermove', pointer(200, 300));
    fire(overlay, 'pointerup', pointer(200, 300));
    expect(controller.getDrawings()).toHaveLength(4);
    expect(toolChanges).toEqual([null, null]);
    controller.destroy();
  });

  it('creates single-anchor tools with exactly one finite anchor', () => {
    const harness = setup();
    const { controller, overlay } = harness;
    for (const tool of ['horizontal-line', 'vertical-line', 'text'] as const) {
      controller.setActiveTool(tool);
      fire(overlay, 'pointerdown', pointer(200, 180));
      fire(overlay, 'pointermove', pointer(260, 210));
      fire(overlay, 'pointerup', pointer(260, 210));
      const drawing = controller.getDrawings().at(-1)!;
      expect(drawing.tool).toBe(tool);
      expect(drawing.anchors).toHaveLength(1);
      expect(Number.isFinite(drawing.anchors[0]!.time)).toBe(true);
      expect(Number.isFinite(drawing.anchors[0]!.price)).toBe(true);
    }
    expect(controller.getDrawings()).toHaveLength(3);
    controller.destroy();
  });

  it('syncs selection both from canvas clicks and from the shell, drawing handles on demand', () => {
    const harness = setup();
    const { controller, overlay, bars } = harness;
    const selections: Array<string | null> = [];
    controller.onSelectionChange?.((id) => selections.push(id));
    const { time, price } = viewGeometry(harness);
    const id = drawTrendline(harness, time.xOfIndex(10), 150, time.xOfIndex(30), 240).id;
    expect(selections.at(-1)).toBe(id);

    // Clear via empty canvas click; then select from the Objects panel equivalent.
    fire(overlay, 'pointerdown', pointer(700, 400));
    fire(overlay, 'pointerup', pointer(700, 400));
    expect(selections.at(-1)).toBeNull();
    const beforeOps = overlay.context.ops;
    controller.setSelectedDrawing?.(id);
    expect(selections.at(-1)).toBe(id);
    expect(overlay.context.ops).toBeGreaterThan(beforeOps);

    controller.setSelectedDrawing?.(null);
    expect(selections.at(-1)).toBeNull();
    controller.setSelectedDrawing?.('missing-id');
    expect(selections.at(-1)).toBeNull();

    // Clicking the line on the canvas selects it again (midpoint away from handles).
    const midX = (time.xOfIndex(10) + time.xOfIndex(30)) / 2;
    const midY = (150 + 240) / 2;
    void price;
    fire(overlay, 'pointerdown', pointer(midX, midY));
    fire(overlay, 'pointerup', pointer(midX, midY));
    expect(selections.at(-1)).toBe(id);
    expect(bars.length).toBe(80);

    // Removing the selected drawing clears selection.
    expect(controller.removeDrawing(id)).toBe(true);
    expect(selections.at(-1)).toBeNull();
    controller.destroy();
  });

  it('Esc cancels an in-progress draft first, then exits the active tool and notifies the shell', () => {
    const harness = setup();
    const { controller, overlay, container } = harness;
    const toolChanges: Array<string | null> = [];
    const selections: Array<string | null> = [];
    controller.onActiveToolChange?.((tool) => toolChanges.push(tool));
    controller.onSelectionChange?.((id) => selections.push(id));

    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(120, 140));
    fire(overlay, 'pointermove', pointer(260, 220));
    let prevented = 0;
    let stopped = 0;
    fire(container, 'keydown', {
      key: 'Escape', ctrlKey: false, altKey: false, shiftKey: false, metaKey: false,
      preventDefault: () => { prevented++; }, stopPropagation: () => { stopped++; },
    });
    expect(prevented).toBe(1);
    expect(stopped).toBe(1);
    // Draft cancelled only: pointerup creates nothing and the tool remains active.
    fire(overlay, 'pointerup', pointer(260, 220));
    expect(controller.getDrawings()).toHaveLength(0);
    fire(overlay, 'pointerdown', pointer(140, 160));
    fire(overlay, 'pointermove', pointer(240, 210));
    fire(overlay, 'pointerup', pointer(240, 210));
    expect(controller.getDrawings()).toHaveLength(1);
    expect(toolChanges).toEqual([null]); // one-shot completion cleared the tool
    const selectedId = controller.getDrawings()[0]!.id;
    expect(selections.at(-1)).toBe(selectedId);

    // Esc with no tool clears selection.
    fire(container, 'keydown', {
      key: 'Escape', ctrlKey: false, altKey: false, shiftKey: false, metaKey: false,
      preventDefault: () => {}, stopPropagation: () => {},
    });
    expect(selections.at(-1)).toBeNull();

    // Esc with an active tool but no draft exits the tool and notifies listeners.
    controller.setActiveTool('rectangle');
    const beforeExit = toolChanges.length;
    fire(container, 'keydown', {
      key: 'Escape', ctrlKey: false, altKey: false, shiftKey: false, metaKey: false,
      preventDefault: () => {}, stopPropagation: () => {},
    });
    expect(toolChanges.length).toBe(beforeExit + 1);
    expect(toolChanges.at(-1)).toBeNull();
    fire(overlay, 'pointerdown', pointer(300, 180));
    fire(overlay, 'pointermove', pointer(400, 260));
    fire(overlay, 'pointerup', pointer(400, 260));
    expect(controller.getDrawings()).toHaveLength(1);
    controller.destroy();
  });

  it('Ctrl/Meta snap snaps both placed anchors to bar OHLC independently of magnet mode', () => {
    const harness = setup();
    const { controller, overlay, bars } = harness;
    const { time, price } = viewGeometry(harness);
    const x1 = time.xOfIndex(10) + 2;
    const y1 = price.map(bars[10]!.high - 0.11);
    const x2 = time.xOfIndex(30) - 2;
    const y2 = price.map(bars[30]!.low + 0.17);

    controller.setMagnet('off');
    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(x1, y1, { ctrlKey: true }));
    fire(overlay, 'pointermove', pointer(x2, y2, { ctrlKey: true }));
    fire(overlay, 'pointerup', pointer(x2, y2, { ctrlKey: true }));
    const drawing = controller.getDrawings()[0]!;
    expect(drawing.anchors[0]!.price).toBe(nearestOhlcPrice(bars[10]!, y1, price));
    expect(drawing.anchors[1]!.price).toBe(nearestOhlcPrice(bars[30]!, y2, price));
    // Time stays at the pointer column; only price snaps.
    expect(drawing.anchors[0]!.time).toBeCloseTo(timeAtX(harness, x1), 6);
    expect(drawing.anchors[1]!.time).toBeCloseTo(timeAtX(harness, x2), 6);

    // Pointerup-only placement (no pointermove) still snaps the second endpoint with Meta.
    controller.setActiveTool('trendline');
    const x3 = time.xOfIndex(20);
    const x4 = time.xOfIndex(40);
    const y3 = price.map(bars[20]!.open + 0.05);
    const y4 = price.map(bars[40]!.close + 0.09);
    fire(overlay, 'pointerdown', pointer(x3, y3, { metaKey: true }));
    fire(overlay, 'pointerup', pointer(x4, y4, { metaKey: true }));
    const second = controller.getDrawings()[1]!;
    expect(second.anchors[0]!.price).toBe(nearestOhlcPrice(bars[20]!, y3, price));
    expect(second.anchors[1]!.price).toBe(nearestOhlcPrice(bars[40]!, y4, price));

    // Without Ctrl the price is the interpolated pointer price, not constrained to OHLC.
    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(x1, y1));
    fire(overlay, 'pointermove', pointer(x2, y2));
    fire(overlay, 'pointerup', pointer(x2, y2));
    const free = controller.getDrawings()[2]!;
    expect(free.anchors[0]!.price).not.toBe(nearestOhlcPrice(bars[10]!, y1, price));
    controller.destroy();
  });

  it('Ctrl snap works for handle resize and body moves; each gesture is one undo step', () => {
    const harness = setup();
    const { controller, overlay, bars } = harness;
    const { time, price } = viewGeometry(harness);
    const x1 = time.xOfIndex(10);
    const x2 = time.xOfIndex(30);
    const y1 = 150;
    const y2 = 260;
    const original = drawTrendline(harness, x1, y1, x2, y2);
    const originalAnchors = original.anchors.map((a) => ({ ...a }));

    // Resize handle 1 with Ctrl to bar 50 column.
    const targetX = time.xOfIndex(50);
    const targetY = price.map(bars[50]!.high - 0.3);
    fire(overlay, 'pointerdown', pointer(x2, y2));
    fire(overlay, 'pointermove', pointer(targetX, targetY, { ctrlKey: true }));
    fire(overlay, 'pointerup', pointer(targetX, targetY, { ctrlKey: true }));
    const resized = controller.getDrawings()[0]!;
    expect(resized.anchors[1]!.price).toBe(nearestOhlcPrice(bars[50]!, targetY, price));
    expect(resized.anchors[1]!.time).toBeCloseTo(timeAtX(harness, targetX), 6);
    expect(resized.anchors[0]).toEqual(originalAnchors[0]);

    // One undo restores the pre-resize anchors (no intermediate move commits).
    controller.undo();
    expect(controller.getDrawings()[0]!.anchors).toEqual(originalAnchors);
    controller.redo();
    expect(controller.getDrawings()[0]!.anchors[1]!.price).toBe(nearestOhlcPrice(bars[50]!, targetY, price));
    controller.undo();

    // Move the whole body with Ctrl: both endpoints snap to OHLC of the bar nearest their new time.
    const current = controller.getDrawings()[0]!;
    const p0 = { x: time.xOfTime(current.anchors[0]!.time), y: price.map(current.anchors[0]!.price) };
    const p1 = { x: time.xOfTime(current.anchors[1]!.time), y: price.map(current.anchors[1]!.price) };
    const grabX = (p0.x + p1.x) / 2;
    const grabY = (p0.y + p1.y) / 2;
    fire(overlay, 'pointerdown', pointer(grabX, grabY));
    fire(overlay, 'pointermove', pointer(grabX + 40, grabY - 35, { ctrlKey: true }));
    fire(overlay, 'pointermove', pointer(grabX + 80, grabY - 50, { ctrlKey: true }));
    fire(overlay, 'pointerup', pointer(grabX + 80, grabY - 50, { ctrlKey: true }));
    const moved = controller.getDrawings()[0]!;
    expect(moved.anchors[0]!.time).not.toBe(originalAnchors[0]!.time);
    for (const anchor of moved.anchors) {
      const bar = bars[nearestBarIndex(bars, anchor.time)]!;
      expect([bar.open, bar.high, bar.low, bar.close]).toContain(anchor.price);
    }
    const t0 = moved.anchors[0]!.time - originalAnchors[0]!.time;
    const t1 = moved.anchors[1]!.time - originalAnchors[1]!.time;
    expect(t0).toBeCloseTo(t1, 3);

    // Single undo restores the pre-move anchors; a second undo removes the add.
    const movedAnchors = moved.anchors.map((a) => ({ ...a }));
    controller.undo();
    expect(controller.getDrawings()[0]!.anchors).toEqual(originalAnchors);
    controller.undo();
    expect(controller.getDrawings()).toHaveLength(0);
    controller.redo();
    expect(controller.getDrawings()[0]!.anchors).toEqual(originalAnchors);
    controller.redo();
    expect(controller.getDrawings()[0]!.anchors).toEqual(movedAnchors);
    controller.destroy();
  });

  it('moves drawings by local TimeMapper time across non-uniform bars instead of the average interval', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    controller.setPriceScale({ mode: 'regular', auto: true, invert: false });
    controller.setMagnet('off');
    const start = Date.UTC(2026, 0, 1);
    const bars: Bar[] = makeBars(240, { seed: 77 }).map((bar, i) => ({
      ...bar,
      time: start + (i < 120 ? i * 60_000 : 120 * 60_000 + (i - 120) * 300_000),
    }));
    controller.setBars(bars);
    const harness: Harness = { container, controller, overlay: container.children[1]!, history: container.children[0]!, bars };
    const vp = viewportOf(controller);
    const rect = priceRect(vp);
    const time = new TimeMapper(vp.firstVisibleIndex, vp.barSpacing, rect.left, bars);
    const price = new PriceMapper(rect, vp.priceRange, vp.priceScale);
    // Panned to the latest bars, which live in the sparse 5-minute region.
    expect(vp.firstVisibleIndex).toBeGreaterThanOrEqual(120);

    const x1 = 120;
    const x2 = 300;
    const line = drawTrendline(harness, x1, 150, x2, 260);
    const before = line.anchors.map((a) => ({ ...a }));
    // Anchors project back to the exact placement pixels even between non-uniform bars.
    expect(time.xOfTime(before[0]!.time)).toBeCloseTo(x1, 6);
    expect(time.xOfTime(before[1]!.time)).toBeCloseTo(x2, 6);
    const grabX = (x1 + x2) / 2;
    const grabY = (150 + 260) / 2;
    const dx = 40;
    fire(harness.overlay, 'pointerdown', pointer(grabX, grabY));
    fire(harness.overlay, 'pointermove', pointer(grabX + dx, grabY));
    fire(harness.overlay, 'pointerup', pointer(grabX + dx, grabY));
    const moved = controller.getDrawings()[0]!;
    const expectedDelta = timeAtX(harness, grabX + dx) - timeAtX(harness, grabX);
    const localStepMs = 300_000; // sparse bars are 5 minutes apart
    const averageStepMs = (bars[bars.length - 1]!.time - bars[0]!.time) / (bars.length - 1);
    expect(expectedDelta).toBeCloseTo((dx / vp.barSpacing) * localStepMs, 0);
    expect(Math.abs(expectedDelta)).toBeGreaterThan((dx / vp.barSpacing) * averageStepMs * 1.4);
    expect(moved.anchors[0]!.time - before[0]!.time).toBeCloseTo(expectedDelta, 3);
    expect(moved.anchors[1]!.time - before[1]!.time).toBeCloseTo(expectedDelta, 3);
    expect(time.xOfTime(moved.anchors[0]!.time)).toBeCloseTo(x1 + dx, 4);
    expect(time.xOfTime(moved.anchors[1]!.time)).toBeCloseTo(x2 + dx, 4);
    expect(price.map(moved.anchors[0]!.price)).toBeCloseTo(price.map(before[0]!.price), 6);
    controller.destroy();
  });

  it('covers add/style/lock/hide/delete with single-step undo/redo and locked protection', () => {
    const harness = setup(80, 232);
    const { controller } = harness;
    const selections: Array<string | null> = [];
    controller.onSelectionChange?.((id) => selections.push(id));
    const drawing = drawTrendline(harness, 140, 150, 320, 230);
    const id = drawing.id;
    const originalColor = drawing.style.color;

    // History states: 1 add, 2 style, 3 lock, 4 hide, 5 unlock, 6 delete.
    expect(controller.mutateDrawing(id, { style: { color: '#112233', lineStyle: 'dashed', opacity: 0.5, lineWidth: 3 } })).toBe(true);
    expect(controller.toggleDrawingLock(id)).toBe(true);
    expect(controller.toggleDrawingHidden(id)).toBe(true);
    expect(controller.removeDrawing(id)).toBe(false); // locked drawings are protected
    expect(controller.toggleDrawingLock(id)).toBe(true); // unlock
    expect(controller.removeDrawing(id)).toBe(true);
    expect(controller.getDrawings()).toHaveLength(0);
    expect(selections.at(-1)).toBeNull();

    // Undo one step at a time (no double undo, no skipped states).
    controller.undo(); // 6 -> 5
    let item = controller.getDrawings()[0]!;
    expect(item.locked).toBe(false);
    expect(item.hidden).toBe(true);
    expect(item.style.color).toBe('#112233');
    controller.undo(); // 5 -> 4
    item = controller.getDrawings()[0]!;
    expect(item.locked).toBe(true);
    expect(item.hidden).toBe(true);
    controller.undo(); // 4 -> 3
    item = controller.getDrawings()[0]!;
    expect(item.locked).toBe(true);
    expect(item.hidden).toBeUndefined();
    controller.undo(); // 3 -> 2
    item = controller.getDrawings()[0]!;
    expect(item.locked).toBeUndefined();
    expect(item.style.color).toBe('#112233');
    expect(item.style.lineStyle).toBe('dashed');
    controller.undo(); // 2 -> 1
    item = controller.getDrawings()[0]!;
    expect(item.style.color).toBe(originalColor);
    expect(item.style.lineStyle).toBe('solid');
    controller.undo(); // 1 -> 0
    expect(controller.getDrawings()).toHaveLength(0);
    controller.undo(); // no-op at bottom of stack
    expect(controller.getDrawings()).toHaveLength(0);

    // Redo walks forward one state per call and re-populates delete state.
    for (let step = 0; step < 5; step++) controller.redo();
    item = controller.getDrawings()[0]!;
    expect(item.style.color).toBe('#112233');
    expect(item.locked).toBe(false);
    expect(item.hidden).toBe(true);
    controller.redo();
    expect(controller.getDrawings()).toHaveLength(0);
    controller.redo();
    expect(controller.getDrawings()).toHaveLength(0);
    controller.destroy();
  });

  it('keeps anchors unchanged across timeframe/bars replacement and uses finite non-zero anchors before data loads', () => {
    const harness = setup(80, 233);
    const { controller, overlay, bars } = harness;
    const drawing = drawTrendline(harness, 160, 150, 320, 230);
    const anchors = drawing.anchors.map((a) => ({ ...a }));
    const fiveMinuteBars: Bar[] = makeBars(40, { seed: 909, stepMs: 300_000, startMs: bars[0]!.time - 20 * 300_000 });
    controller.setBars(fiveMinuteBars);
    expect(controller.getDrawings()).toHaveLength(1);
    expect(controller.getDrawings()[0]!.anchors).toEqual(anchors);
    controller.setBars(bars);
    expect(controller.getDrawings()[0]!.anchors).toEqual(anchors);

    // Empty series (fresh profile before history arrives): drawing still works and never
    // creates NaN/zero anchors — wall-clock time keeps them near the live bars.
    const empty = installDom();
    const bare = createChartController();
    bare.attach(empty);
    const emptyOverlay = empty.children[1]!;
    bare.setMagnet('off');
    bare.setActiveTool('trendline');
    const before = Date.now();
    fire(emptyOverlay, 'pointerdown', pointer(120, 140));
    fire(emptyOverlay, 'pointermove', pointer(260, 220));
    fire(emptyOverlay, 'pointerup', pointer(260, 220));
    expect(bare.getDrawings()).toHaveLength(1);
    const fallback = bare.getDrawings()[0]!;
    for (const anchor of fallback.anchors) {
      expect(Number.isFinite(anchor.time)).toBe(true);
      expect(anchor.time).toBeGreaterThanOrEqual(before - 1000);
      expect(Number.isFinite(anchor.price)).toBe(true);
      expect(anchor.price).not.toBe(0);
    }
    bare.destroy();

    // Extreme pointer positions clamp anchor time inside the loaded bar range and keep prices finite.
    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(2, 2));
    fire(overlay, 'pointermove', pointer(820, 560));
    fire(overlay, 'pointerup', pointer(820, 560));
    const edge = controller.getDrawings().at(-1)!;
    for (const anchor of edge.anchors) {
      expect(Number.isFinite(anchor.time)).toBe(true);
      expect(Number.isFinite(anchor.price)).toBe(true);
      expect(anchor.time).toBeGreaterThanOrEqual(bars[0]!.time);
      expect(anchor.time).toBeLessThanOrEqual(bars[bars.length - 1]!.time);
    }
    controller.destroy();
  });

  it('keeps Shift-constrained drawing anchors finite and non-zero before history loads', () => {
    const empty = installDom();
    const bare = createChartController();
    bare.attach(empty);
    bare.setMagnet('off');
    const overlay = empty.children[1]!;
    const before = Date.now();
    bare.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(120, 140, { shiftKey: true }));
    fire(overlay, 'pointermove', pointer(260, 220, { shiftKey: true }));
    fire(overlay, 'pointerup', pointer(260, 220, { shiftKey: true }));
    expect(bare.getDrawings()).toHaveLength(1);
    const drawing = bare.getDrawings()[0]!;
    expect(drawing.anchors).toHaveLength(2);
    for (const anchor of drawing.anchors) {
      expect(Number.isFinite(anchor.time)).toBe(true);
      expect(anchor.time).toBeGreaterThan(before - 1000);
      expect(Number.isFinite(anchor.price)).toBe(true);
    }
    // Horizontal drag keeps its shape through the nominal fallback interval instead of
    // collapsing both anchors onto the same wall-clock instant.
    expect(drawing.anchors[1]!.time - drawing.anchors[0]!.time).toBeGreaterThan(60_000);
    bare.destroy();
  });

  it('pointercancel aborts a draft or drag preview instead of committing it', () => {
    const harness = setup();
    const { controller, overlay } = harness;
    controller.setActiveTool('trendline');
    fire(overlay, 'pointerdown', pointer(140, 150));
    fire(overlay, 'pointermove', pointer(300, 240));
    fire(overlay, 'pointercancel', pointer(300, 240));
    expect(controller.getDrawings()).toHaveLength(0);
    // Tool remains armed, and a later pointerup cannot revive the cancelled draft.
    fire(overlay, 'pointerup', pointer(300, 240));
    expect(controller.getDrawings()).toHaveLength(0);
    fire(overlay, 'pointerdown', pointer(140, 160));
    fire(overlay, 'pointermove', pointer(240, 210));
    fire(overlay, 'pointerup', pointer(240, 210));
    expect(controller.getDrawings()).toHaveLength(1);
    const anchors = controller.getDrawings()[0]!.anchors.map((a) => ({ ...a }));

    // A cancelled body-move preview leaves the drawing untouched and adds no undo step.
    fire(overlay, 'pointerdown', pointer(190, 185));
    fire(overlay, 'pointermove', pointer(230, 205));
    fire(overlay, 'pointercancel', pointer(230, 205));
    expect(controller.getDrawings()[0]!.anchors).toEqual(anchors);
    controller.undo();
    expect(controller.getDrawings()).toHaveLength(0);
    controller.destroy();
  });
});
