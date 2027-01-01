import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Bar, Plot } from '../../src/shared/types.js';
import { ChartControllerImpl, createChartController, toHeikinAshi } from '../../src/chart/index.js';
import { EnvelopeCache } from '../../src/chart/envelope.js';
import { ChartRenderer, type RenderState } from '../../src/chart/renderer.js';
import { applyFormingBarToViewport, displayBars, formingTailDirtyX, refitPrice, type ViewportState } from '../../src/chart/viewport.js';
import { createDrawing } from '../../src/chart/drawings.js';
import { MockDrawContext, MockRenderSurface } from './mock-canvas.js';
import { makeBars } from './fixtures.js';

type Handler = (event: unknown) => void;

/** Records arc geometry so indicator dot plots can be compared between full and dirty renders. */
class ArcRecordingContext extends MockDrawContext {
  readonly arcs: Array<{ readonly x: number; readonly y: number }> = [];

  override arc(x: number, y: number, radius: number, a0: number, a1: number): void {
    super.arc(x, y, radius, a0, a1);
    this.arcs.push({ x, y });
  }
}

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
    canvas.width = this.clientWidth;
    canvas.height = this.clientHeight;
  }
  addEventListener(type: string, listener: Handler): void { this.handlers.set(type, listener); }
  removeEventListener(type: string): void { this.handlers.delete(type); }
}

function installDom(): FakeContainer {
  Object.defineProperty(globalThis, 'window', { value: { devicePixelRatio: 1 }, configurable: true });
  Object.defineProperty(globalThis, 'document', {
    value: { createElement: () => new FakeCanvas() }, configurable: true,
  });
  Object.defineProperty(globalThis, 'getComputedStyle', {
    value: () => ({ position: 'relative' }), configurable: true,
  });
  return new FakeContainer();
}

function viewportOf(controller: ChartControllerImpl): ViewportState {
  return (controller as unknown as { readonly viewport: ViewportState }).viewport;
}

function formingBar(bars: readonly Bar[], closeDelta: number): Bar {
  const last = bars[bars.length - 1]!;
  return {
    time: last.time,
    open: last.open,
    high: Math.max(last.high, last.close + closeDelta),
    low: Math.min(last.low, last.close - Math.abs(closeDelta)),
    close: last.close + closeDelta,
    volume: last.volume + 10,
    forming: true,
  };
}

function percentile(samples: readonly number[], p: number): number {
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil(sorted.length * p) - 1))] ?? Infinity;
}

afterEach(() => {
  vi.restoreAllMocks();
  Reflect.deleteProperty(globalThis, 'window');
  Reflect.deleteProperty(globalThis, 'document');
  Reflect.deleteProperty(globalThis, 'getComputedStyle');
});

describe('Incremental forming-bar commit', () => {
  it('mutates only the tail bar slot without full array copies or cache wipes', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    const bars = makeBars(10_000, { seed: 182 });
    controller.setBars(bars);
    const vp = viewportOf(controller);
    const cachedBars = vp.bars;
    const cache = vp.envelopeCache!;
    const env = cache.getVirtual(displayBars(vp), vp.barSpacing, vp.barsVersion, vp.chartType);
    const envLow = env.low;
    const versionBefore = vp.barsVersion;
    const envelopeClear = vi.spyOn(EnvelopeCache.prototype, 'clear');
    const invalidateCache = vi.spyOn(ChartRenderer.prototype, 'invalidateCache');
    let largeCopies = 0;
    const slice = Array.prototype.slice;
    vi.spyOn(Array.prototype, 'slice').mockImplementation(function (this: unknown[], ...args: [number?, number?]) {
      if (this.length > 1000) largeCopies++;
      return slice.apply(this, args);
    });

    const next = formingBar(cachedBars, 0.25);
    controller.updateFormingBar(next);

    expect(envelopeClear).not.toHaveBeenCalled();
    expect(invalidateCache).not.toHaveBeenCalled();
    expect(largeCopies).toBe(0);
    expect(vp.bars).toBe(cachedBars);
    expect(vp.bars.length).toBe(bars.length);
    expect(cache.getVirtual(displayBars(vp), vp.barSpacing, vp.barsVersion, vp.chartType)).toBe(env);
    expect(cache.getVirtual(displayBars(vp), vp.barSpacing, vp.barsVersion, vp.chartType).low).toBe(envLow);
    expect(cachedBars[cachedBars.length - 1]).toEqual(next);
    expect(cachedBars[cachedBars.length - 2]).toEqual(bars[bars.length - 2]);
    expect(vp.barsVersion).toBe(versionBefore);
    controller.destroy();
  });

  it('repaints only the dirty tail band while keeping overlay and drawings intact', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    const bars = makeBars(1000, { seed: 183 });
    controller.setBars(bars);
    const drawings = [createDrawing('horizontal-line', [{ time: bars[100]!.time, price: bars[100]!.close }])];
    controller.setDrawings(drawings);
    const history = container.children[0]!.context;
    const overlay = container.children[1]!.context;
    const beforeHistoryOps = history.ops;
    const beforeOverlayOps = overlay.ops;

    controller.updateFormingBar(formingBar(viewportOf(controller).bars, 0.1));

    const tailOps = history.ops - beforeHistoryOps;
    console.log(`dirty tail ops=${tailOps}, full static ops=${beforeHistoryOps}`);
    expect(tailOps).toBeGreaterThan(10);
    expect(tailOps).toBeLessThan(beforeHistoryOps / 4);
    expect(overlay.ops - beforeOverlayOps).toBeGreaterThan(0);
    expect(controller.getDrawings().length).toBe(1);

    const vp = viewportOf(controller);
    const state: RenderState = {
      viewport: vp, plots: [], drawings: controller.getDrawings(),
      crosshair: null, syncedCrosshair: null, selectedDrawingId: null, previewDrawing: null,
    };
    // A full-width dirty band reproduces the full static draw sequence (plus clip setup).
    const fullSurface = new MockRenderSurface(vp.width, vp.height);
    const fullOverlay = new MockRenderSurface(vp.width, vp.height);
    const fullRenderer = new ChartRenderer(fullSurface, fullOverlay);
    fullRenderer.render(state);
    const wideSurface = new MockRenderSurface(vp.width, vp.height);
    new ChartRenderer(wideSurface, new MockRenderSurface(vp.width, vp.height)).renderFormingTail(state, 0);
    expect(wideSurface.context.ops - fullSurface.context.ops).toBe(5);
    expect(Number.isFinite(vp.priceRange.low)).toBe(true);
    expect(Number.isFinite(vp.priceRange.high)).toBe(true);
    controller.destroy();
  });

  for (const count of [1_000, 10_000, 100_000]) {
    for (const chartType of ['candles', 'heikin-ashi'] as const) {
      it(`matches full setBars state for ${count} bars (${chartType}, aggregated spacing)`, () => {
        const base = makeBars(count, { seed: 1000 + count });
        const forming: Bar = {
          time: base[count - 1]!.time,
          open: base[count - 1]!.open,
          high: base[count - 1]!.high + 5,
          low: base[count - 1]!.low - 5,
          close: base[count - 1]!.close + 2,
          volume: base[count - 1]!.volume + 123,
          forming: true,
        };
        const expected = [...base.slice(0, -1), forming];
        const containerA = installDom();
        const incremental = createChartController();
        incremental.attach(containerA);
        incremental.setChartType(chartType);
        incremental.setVolume(true);
        incremental.setBars(base);
        const cacheA = viewportOf(incremental).envelopeCache!;
        incremental.updateFormingBar(forming);

        const containerB = installDom();
        const full = createChartController();
        full.attach(containerB);
        full.setChartType(chartType);
        full.setVolume(true);
        full.setBars(expected);

        const vpA = viewportOf(incremental);
        const vpB = viewportOf(full);
        expect(vpA.bars).toEqual(vpB.bars);
        expect(vpA.firstVisibleIndex).toBe(vpB.firstVisibleIndex);
        expect(vpA.priceRange.low).toBeCloseTo(vpB.priceRange.low, 10);
        expect(vpA.priceRange.high).toBeCloseTo(vpB.priceRange.high, 10);
        const envA = cacheA.getVirtual(displayBars(vpA), vpA.barSpacing, vpA.barsVersion, chartType);
        const envB = vpB.envelopeCache!.getVirtual(displayBars(vpB), vpB.barSpacing, vpB.barsVersion, chartType);
        expect(envA.columns).toBe(envB.columns);
        expect(Array.from(envA.low.slice(0, envA.columns))).toEqual(Array.from(envB.low.slice(0, envB.columns)));
        expect(Array.from(envA.high.slice(0, envA.columns))).toEqual(Array.from(envB.high.slice(0, envB.columns)));
        expect(Array.from(envA.volume.slice(0, envA.columns))).toEqual(Array.from(envB.volume.slice(0, envB.columns)));
        if (chartType === 'heikin-ashi') {
          expect(vpA.haBars).toEqual(toHeikinAshi(expected));
          expect(vpB.haBars).toEqual(toHeikinAshi(expected));
        }

        incremental.destroy();
        full.destroy();
      });
    }
  }

  it('finalizes closed history on a new bucket and keeps ascending unique times', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    const base = makeBars(2000, { seed: 400 });
    const firstForming: Bar = { ...base[1999]!, close: base[1999]!.close + 1, forming: true };
    controller.setBars([...base.slice(0, -1), firstForming]);
    const closedTime = firstForming.time;
    const nextBucket: Bar = {
      time: closedTime + 60_000,
      open: firstForming.close,
      high: firstForming.close + 3,
      low: firstForming.close - 1,
      close: firstForming.close + 2,
      volume: 50,
      forming: true,
    };
    controller.updateFormingBar(nextBucket);

    const bars = viewportOf(controller).bars;
    expect(bars.length).toBe(2001);
    expect(bars[bars.length - 2]).toEqual({ ...firstForming, forming: undefined });
    expect(bars[bars.length - 2]?.forming).toBeUndefined();
    expect(bars[bars.length - 1]).toEqual(nextBucket);
    for (let i = 1; i < bars.length; i++) {
      expect(bars[i]!.time).toBeGreaterThan(bars[i - 1]!.time);
    }
    // Stale or non-finite bars are ignored.
    controller.updateFormingBar({ ...nextBucket, close: Number.NaN });
    controller.updateFormingBar({ ...nextBucket, time: closedTime });
    expect(viewportOf(controller).bars.length).toBe(2001);
    expect(viewportOf(controller).bars[bars.length - 1]).toEqual(nextBucket);
    controller.destroy();
  });

  it('preserves Heikin Ashi and plots through many forming revisions and a bucket rollover', () => {
    const base = makeBars(3000, { seed: 500 });
    const cache = new EnvelopeCache();
    const vp: ViewportState = {
      bars: [...base], chartType: 'heikin-ashi', volume: true,
      priceScale: { mode: 'regular', auto: true, invert: false },
      firstVisibleIndex: Math.max(0, base.length - 1200 / 0.011),
      barSpacing: 0.011, priceRange: { low: 0, high: 100, reference: 100 },
      autoPrice: true, barsVersion: 0, envelopeCache: cache, haBars: null, haBarsVersion: -1,
      width: 1200, height: 800,
    };
    refitPrice(vp);
    const plot: Plot = {
      id: 'ma', name: 'MA', kind: 'line', color: '#2962ff',
      values: base.map((b) => b.close),
    };
    for (let tick = 1; tick <= 20; tick++) {
      const last = vp.bars[vp.bars.length - 1]!;
      const revised: Bar = { ...last, close: last.close + tick * 0.01, high: last.high + tick * 0.01, forming: true };
      expect(applyFormingBarToViewport(vp, revised)).toBe('replaced');
      refitPrice(vp, [plot]);
      expect(vp.haBars).toEqual(toHeikinAshi(vp.bars));
      const envNow = cache.getVirtual(displayBars(vp), vp.barSpacing, vp.barsVersion, vp.chartType);
      const exact = new EnvelopeCache().getVirtual(toHeikinAshi(vp.bars), vp.barSpacing, vp.barsVersion, vp.chartType);
      expect(Array.from(envNow.close.slice(0, envNow.columns))).toEqual(Array.from(exact.close.slice(0, exact.columns)));
    }
    const env = cache.getVirtual(displayBars(vp), vp.barSpacing, vp.barsVersion, vp.chartType);
    const full = new EnvelopeCache().getVirtual(toHeikinAshi(vp.bars), vp.barSpacing, vp.barsVersion, vp.chartType);
    expect(Array.from(env.low.slice(0, env.columns))).toEqual(Array.from(full.low.slice(0, full.columns)));
    expect(Array.from(env.close.slice(0, env.columns))).toEqual(Array.from(full.close.slice(0, full.columns)));
  });

  it('invalidates only the tail envelope levels on closed-bar append at 100k bars', () => {
    const bars = makeBars(100_000, { seed: 182000 }).map((b) => ({ ...b, forming: true }));
    const cache = new EnvelopeCache();
    const spacing = 0.011;
    const env = cache.getVirtual(bars, spacing, 0, 'candles');
    const last = bars[bars.length - 1]!;
    bars[bars.length - 1] = { ...last, forming: undefined };
    const appended: Bar = {
      time: last.time + 60_000,
      open: last.close,
      high: last.close + 4,
      low: last.close - 2,
      close: last.close + 3,
      volume: 777,
      forming: true,
    };
    bars.push(appended);
    expect(cache.updateTail(bars, spacing, 0, 'candles')).toBe(true);
    const updated = cache.getVirtual(bars, spacing, 0, 'candles');
    const exact = new EnvelopeCache().getVirtual(bars, spacing, 0, 'candles');
    expect(updated).toBe(env);
    expect(Array.from(updated.low.slice(0, updated.columns))).toEqual(Array.from(exact.low.slice(0, exact.columns)));
    expect(Array.from(updated.high.slice(0, updated.columns))).toEqual(Array.from(exact.high.slice(0, exact.columns)));
    expect(Array.from(updated.volume.slice(0, updated.columns))).toEqual(Array.from(exact.volume.slice(0, exact.columns)));
    expect(updated.columns).toBe(exact.columns);
  });

  it('bounds the dirty region to the forming bar column and adjacent axis labels', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    controller.setBars(makeBars(100_000, { seed: 182001 }));
    const vp = viewportOf(controller);
    const dirtyX = formingTailDirtyX(vp);
    const tailX = (vp.bars.length - 1 - vp.firstVisibleIndex) * vp.barSpacing;
    expect(dirtyX).toBeGreaterThan(vp.width * 0.8);
    expect(dirtyX).toBeLessThanOrEqual(tailX);
    expect(tailX - dirtyX).toBeLessThanOrEqual(50);
    controller.destroy();
  });

  it('falls back to a full repaint when only the price scale reference changes', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    const bars = makeBars(30, { seed: 182100 });
    // Exact percent-scale values so scaling all OHLC by 1.05 leaves low/high bitwise
    // identical (-8 / 108) while changing the reference from 100 to 105.
    bars[bars.length - 1] = { ...bars[bars.length - 1]!, open: 100, high: 200, low: 100, close: 100, volume: 10 };
    controller.setBars(bars);
    const vp = viewportOf(controller);
    vp.firstVisibleIndex = bars.length; // visible range contains only the last (forming) bar
    controller.setPriceScale({ mode: 'percent', auto: true, invert: false });
    const beforeLow = vp.priceRange.low;
    const beforeHigh = vp.priceRange.high;
    const beforeReference = vp.priceRange.reference;
    expect(beforeReference).toBe(100);
    const last = vp.bars[vp.bars.length - 1]!;
    const fullRender = vi.spyOn(ChartRenderer.prototype, 'render');
    const tailRender = vi.spyOn(ChartRenderer.prototype, 'renderFormingTail');

    controller.updateFormingBar({
      ...last, open: 105, high: 210, low: 105, close: 105, volume: 20, forming: true,
    });

    expect(vp.priceRange.low).toBe(beforeLow);
    expect(vp.priceRange.high).toBe(beforeHigh);
    expect(vp.priceRange.reference).toBe(beforeReference * 1.05);
    expect(fullRender).toHaveBeenCalledTimes(1);
    expect(tailRender).not.toHaveBeenCalled();
    controller.destroy();
  });

  it('keeps indicator plot phase aligned with full render when barSpacing < 1', () => {
    const bars = makeBars(100_000, { seed: 182101 });
    const vp: ViewportState = {
      bars: [...bars], chartType: 'candles', volume: true,
      priceScale: { mode: 'regular', auto: true, invert: false },
      firstVisibleIndex: 50_000, // positive: range.start = 49_999, phase 40 mod 91
      barSpacing: 0.011, // step = ceil(1 / 0.011) = 91
      priceRange: { low: 0, high: 100, reference: 100 },
      autoPrice: true, barsVersion: 0, envelopeCache: new EnvelopeCache(),
      haBars: null, haBarsVersion: -1, width: 1200, height: 800,
    };
    refitPrice(vp);
    const step = Math.ceil(1 / vp.barSpacing);
    const rangeStart = Math.max(0, Math.floor(vp.firstVisibleIndex) - 1);
    expect(rangeStart % step).not.toBe(0); // phase differs from Math.floor(firstPlot / step) * step
    const lastIndex = vp.bars.length - 1;
    const plot: Plot = {
      id: 'dots', name: 'dots', kind: 'dots', color: '#2962ff',
      values: vp.bars.map((_, i) => i >= lastIndex - 1000 ? i : null),
    };
    const state: RenderState = {
      viewport: vp, plots: [plot], drawings: [],
      crosshair: null, syncedCrosshair: null, selectedDrawingId: null, previewDrawing: null,
    };
    const fullCtx = new ArcRecordingContext();
    // Render with recording contexts via the renderer's RenderSurface contract.
    const surfaceOf = (ctx: ArcRecordingContext) => ({
      context: ctx, cssWidth: 1200, cssHeight: 800, resize: () => {},
    });
    new ChartRenderer(surfaceOf(fullCtx), surfaceOf(new ArcRecordingContext())).render(state);
    const rangeEnd = Math.min(lastIndex, plot.values.length - 1);
    const expectedIndices: number[] = [];
    for (let i = rangeStart; i <= rangeEnd; i += step) {
      if (plot.values[i] !== null) expectedIndices.push(i);
    }
    expect(fullCtx.arcs.map((a) => Math.round(a.x / vp.barSpacing + vp.firstVisibleIndex)))
      .toEqual(expectedIndices);

    const dirtyCtx = new ArcRecordingContext();
    const dirtyX = formingTailDirtyX(vp);
    new ChartRenderer(surfaceOf(dirtyCtx), surfaceOf(new ArcRecordingContext())).renderFormingTail(state, dirtyX);
    const dirtyIndices = dirtyCtx.arcs.map((a) => Math.round(a.x / vp.barSpacing + vp.firstVisibleIndex));
    const expectedInBand = expectedIndices.filter((i) => vp.barSpacing * (i - vp.firstVisibleIndex) >= dirtyX);
    expect(dirtyIndices.length).toBeGreaterThan(0);
    expect(dirtyIndices).toEqual(expectedIndices.slice(expectedIndices.length - dirtyIndices.length));
    expect(expectedInBand.every((i) => dirtyIndices.includes(i))).toBe(true);
  });

  it('ignores non-finite forming bars in the exported viewport helper', () => {
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    const bars = makeBars(100, { seed: 182102 });
    controller.setBars(bars);
    const vp = viewportOf(controller);
    const before = [...vp.bars];
    expect(applyFormingBarToViewport(vp, { ...bars[99]!, close: Number.NaN })).toBe('ignored');
    expect(applyFormingBarToViewport(vp, { ...bars[99]!, high: Number.POSITIVE_INFINITY })).toBe('ignored');
    expect(vp.bars).toEqual(before);
    controller.destroy();
  });

  it('benchmarks 100k-bar forming-tick commit: full setBars (before) vs updateFormingBar (after)', () => {
    const bars = makeBars(100_000, { seed: 100182 });
    const container = installDom();
    const controller = createChartController();
    controller.attach(container);
    controller.setChartType('candles');
    controller.setVolume(true);
    controller.setBars(bars);
    const vp = viewportOf(controller);
    // Pre-warm cached envelope and HA paths so both measurements use warm caches.
    controller.updateFormingBar(formingBar(vp.bars, 0.01));
    // A single shell buffer mutated in place: the only per-iteration copy in the
    // baseline is setBars' own full-array copy, matching the real pre-fix commit path.
    const shellBars: Bar[] = [...vp.bars];
    // Measure three independent rounds so one GC/scheduling spike cannot fail the gate;
    // report median-of-rounds p95 and require both median p50 and median p95 to stay under budget.
    const beforeP50s: number[] = [];
    const beforeP95s: number[] = [];
    const afterP50s: number[] = [];
    const afterP95s: number[] = [];
    const rounds = 3;
    const iterations = 40;
    for (let round = 0; round < rounds; round++) {
      const samplesBefore: number[] = [];
      const samplesAfter: number[] = [];
      for (let i = 0; i < iterations; i++) {
        const next = formingBar(shellBars, (i % 2 === 0 ? 1 : -1) * (0.01 + i * 0.001));
        shellBars[shellBars.length - 1] = next;
        const startBefore = performance.now();
        controller.setBars(shellBars);
        samplesBefore.push(performance.now() - startBefore);

        const startAfter = performance.now();
        controller.updateFormingBar(next);
        samplesAfter.push(performance.now() - startAfter);
      }
      beforeP50s.push(percentile(samplesBefore, 0.5));
      beforeP95s.push(percentile(samplesBefore, 0.95));
      afterP50s.push(percentile(samplesAfter, 0.5));
      afterP95s.push(percentile(samplesAfter, 0.95));
    }
    const median = (xs: number[]): number => percentile([...xs].sort((a, b) => a - b), 0.5);
    const beforeP50 = median(beforeP50s);
    const beforeP95 = median(beforeP95s);
    const afterP50 = median(afterP50s);
    const afterP95 = median(afterP95s);
    console.log(
      `100k forming-tick commit p50/p95 (median of ${rounds} rounds): before(setBars)=${beforeP50.toFixed(3)}/${beforeP95.toFixed(3)} ms, ` +
      `after(updateFormingBar)=${afterP50.toFixed(3)}/${afterP95.toFixed(3)} ms`,
    );
    expect(afterP50).toBeLessThan(0.5);
    expect(afterP95).toBeLessThan(2);
    expect(afterP95).toBeLessThan(beforeP95);
    controller.destroy();
  });
});
