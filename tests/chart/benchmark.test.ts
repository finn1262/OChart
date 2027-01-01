import { describe, expect, it } from 'vitest';
import type { ChartType, Plot } from '../../src/shared/types.js';
import { createDrawing } from '../../src/chart/drawings.js';
import { EnvelopeCache } from '../../src/chart/envelope.js';
import { ChartRenderer, type RenderState } from '../../src/chart/renderer.js';
import { makeRect, panHorizontal, refitPrice, TimeMapper, zoomHorizontal, type ViewportState } from '../../src/chart/viewport.js';
import { MockRenderSurface } from './mock-canvas.js';
import { makeBars } from './fixtures.js';

type BarSeries = ReturnType<typeof makeBars>;

function percentile(samples: readonly number[], p: number): number {
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil(sorted.length * p) - 1))] ?? Infinity;
}

function makeViewport(bars: BarSeries, barSpacing: number, chartType: ChartType): ViewportState {
  return {
    bars,
    chartType,
    volume: true,
    priceScale: { mode: 'regular', auto: true, invert: false },
    firstVisibleIndex: Math.max(0, bars.length - 1200 / barSpacing),
    barSpacing,
    priceRange: { low: 0, high: 100, reference: 100 },
    autoPrice: true,
    barsVersion: 0,
    envelopeCache: new EnvelopeCache(),
    haBars: null,
    haBarsVersion: -1,
    width: 1200,
    height: 800,
  };
}

function makePlot(bars: BarSeries): Plot {
  const step = Math.max(1, Math.ceil(bars.length / 500));
  return {
    id: 'ma', name: 'MA', kind: 'line', color: '#f0b90b',
    values: bars.map((_, i) => i % step === 0 ? bars[i]!.close : null),
  };
}

interface RunResult {
  readonly p95: number;
  readonly max: number;
  readonly opsPerFrame: number;
}

function measureRun(bars: BarSeries, chartType: ChartType, plot: Plot, frames = 60): RunResult {
  const viewport = makeViewport(bars, 0.011, chartType); // > 1 bar per pixel
  const history = new MockRenderSurface(viewport.width, viewport.height);
  const overlay = new MockRenderSurface(viewport.width, viewport.height);
  const renderer = new ChartRenderer(history, overlay);
  const drawings = [
    createDrawing('trendline', [{ time: bars[40_000]!.time, price: bars[40_000]!.close }, { time: bars[60_000]!.time, price: bars[60_000]!.close }]),
    createDrawing('horizontal-line', [{ time: bars[50_000]!.time, price: bars[50_000]!.high }]),
  ];
  const rect = makeRect(0, 0, viewport.width - 68, viewport.height - 26);
  const durations: number[] = [];
  for (let frame = 0; frame < frames; frame++) {
    const start = performance.now();
    if (frame % 5 === 0) zoomHorizontal(viewport, frame % 10 === 0 ? 1.05 : 1 / 1.05, 600);
    else panHorizontal(viewport, 120);
    refitPrice(viewport, [plot]);
    const mapper = new TimeMapper(viewport.firstVisibleIndex, viewport.barSpacing, 0, bars);
    const barIndex = Math.max(0, Math.min(bars.length - 1, Math.floor(viewport.firstVisibleIndex + 400 / viewport.barSpacing)));
    const bar = bars[barIndex]!;
    const state: RenderState = {
      viewport, plots: [plot], drawings,
      crosshair: { x: mapper.xOfIndex(barIndex), y: rect.height / 2, barIndex, time: bar.time, price: bar.close },
      syncedCrosshair: null, selectedDrawingId: drawings[0]!.id, previewDrawing: null,
    };
    renderer.render(state);
    durations.push(performance.now() - start);
  }
  return {
    p95: percentile(durations, 0.95),
    max: Math.max(...durations),
    opsPerFrame: history.context.ops / frames,
  };
}

function benchmarkScenario(bars: BarSeries, chartType: ChartType, plot: Plot): void {
  // Warm up JIT with full runs before collecting measurements.
  for (let i = 0; i < 2; i++) measureRun(bars, chartType, plot);
  const runs: RunResult[] = [];
  for (let i = 0; i < 7; i++) runs.push(measureRun(bars, chartType, plot));
  const p95s = runs.map((r) => r.p95);
  const medianP95 = percentile(p95s, 0.5);
  const opsPerFrame = runs.reduce((sum, r) => sum + r.opsPerFrame, 0) / runs.length;
  // Median-of-runs p95 removes isolated GC pauses while keeping a real <=16.7 ms p95 gate.
  expect(medianP95).toBeLessThanOrEqual(16.7);
  // Envelope path: draw calls are bounded by pixel columns, not by 100,000 bars.
  expect(opsPerFrame).toBeLessThan(12_000);
  console.log(
    `100k-bar ${chartType} benchmark: run p95=[${p95s.map((v) => v.toFixed(2)).join(', ')}] ms, `
    + `median p95=${medianP95.toFixed(3)} ms, max=${Math.max(...runs.map((r) => r.max)).toFixed(2)} ms, `
    + `history ops/frame=${opsPerFrame.toFixed(0)}`,
  );
}

describe('Renderer series coverage and 100,000-bar benchmark', () => {
  it('renders all five series chart types plus the volume lane on synthetic fixtures', () => {
    const bars = makeBars(300, { seed: 151 });
    const plot: Plot = {
      id: 'sma', name: 'SMA', kind: 'line', color: '#2962ff',
      values: bars.map((_, i) => i < 10 ? null : bars[i]!.close),
    };
    const types: readonly ChartType[] = ['candles', 'bars', 'line', 'area', 'heikin-ashi'];
    for (const chartType of types) {
      for (const volume of [false, true]) {
        const history = new MockRenderSurface(1200, 800);
        const overlay = new MockRenderSurface(1200, 800);
        const renderer = new ChartRenderer(history, overlay);
        const viewport = makeViewport(bars, 8, chartType);
        viewport.volume = volume;
        refitPrice(viewport, [plot]);
        const state: RenderState = {
          viewport, plots: [plot], drawings: [createDrawing('horizontal-line', [{ time: bars[100]!.time, price: bars[100]!.close }])],
          crosshair: { x: 400, y: 300, barIndex: 100, time: bars[100]!.time, price: bars[100]!.close },
          syncedCrosshair: null, selectedDrawingId: null, previewDrawing: null,
        };
        renderer.render(state);
        expect(history.context.ops).toBeGreaterThan(50);
        expect(overlay.context.ops).toBeGreaterThan(10);
        expect(history.context.texts.length).toBeGreaterThan(5);
      }
    }
  });

  it('p95 pan/zoom frame <= 16.7 ms with 100,000 candles (envelope aggregation)', () => {
    const bars = makeBars(100_000, { seed: 100000 });
    benchmarkScenario(bars, 'candles', makePlot(bars));
  });

  it('p95 pan/zoom frame <= 16.7 ms with 100,000 Heikin Ashi bars (cached HA + envelope)', () => {
    const bars = makeBars(100_000, { seed: 100001 });
    const viewport = makeViewport(bars, 0.011, 'heikin-ashi');
    const renderer = new ChartRenderer(new MockRenderSurface(1200, 800), new MockRenderSurface(1200, 800));
    refitPrice(viewport, [makePlot(bars)]);
    const first = viewport.haBars;
    expect(first).not.toBeNull();
    for (let i = 0; i < 3; i++) {
      renderer.render({
        viewport, plots: [], drawings: [], crosshair: null, syncedCrosshair: null,
        selectedDrawingId: null, previewDrawing: null,
      });
      expect(viewport.haBars).toBe(first); // Heikin Ashi computed once, not per frame
    }
    benchmarkScenario(bars, 'heikin-ashi', makePlot(bars));
  });
});