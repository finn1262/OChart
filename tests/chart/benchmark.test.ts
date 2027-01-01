import { describe, expect, it } from 'vitest';
import type { ChartType, Plot } from '../../src/shared/types.js';
import { createDrawing } from '../../src/chart/drawings.js';
import { EnvelopeCache } from '../../src/chart/envelope.js';
import { ChartRenderer, type RenderState } from '../../src/chart/renderer.js';
import { makeRect, panHorizontal, refitPrice, TimeMapper, zoomHorizontal, type ViewportState } from '../../src/chart/viewport.js';
import { MockRenderSurface } from './mock-canvas.js';
import { makeBars } from './fixtures.js';

function p95(samples: readonly number[]): number {
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1)] ?? Infinity;
}

function makeViewport(bars: ReturnType<typeof makeBars>, barSpacing: number): ViewportState {
  return {
    bars,
    chartType: 'candles',
    volume: true,
    priceScale: { mode: 'regular', auto: true, invert: false },
    firstVisibleIndex: Math.max(0, bars.length - 1200 / barSpacing),
    barSpacing,
    priceRange: { low: 0, high: 100, reference: 100 },
    autoPrice: true,
    barsVersion: 0,
    envelopeCache: new EnvelopeCache(),
    width: 1200,
    height: 800,
  };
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
        const viewport = makeViewport(bars, 8);
        viewport.chartType = chartType;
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

  it('p95 pan/zoom frame <= 16.7 ms with 100,000 bars (envelope aggregation)', () => {
    const bars = makeBars(100_000, { seed: 100000 });
    const viewport = makeViewport(bars, 0.011); // > 1 bar per pixel
    const history = new MockRenderSurface(viewport.width, viewport.height);
    const overlay = new MockRenderSurface(viewport.width, viewport.height);
    const renderer = new ChartRenderer(history, overlay);
    const step = Math.max(1, Math.ceil(bars.length / 500));
    const plot: Plot = {
      id: 'ma', name: 'MA', kind: 'line', color: '#f0b90b',
      values: bars.map((_, i) => i % step === 0 ? bars[i]!.close : null),
    };
    const drawings = [
      createDrawing('trendline', [{ time: bars[40_000]!.time, price: bars[40_000]!.close }, { time: bars[60_000]!.time, price: bars[60_000]!.close }]),
      createDrawing('horizontal-line', [{ time: bars[50_000]!.time, price: bars[50_000]!.high }]),
    ];

    const renderFrame = (frame: number): void => {
      if (frame % 5 === 0) zoomHorizontal(viewport, frame % 10 === 0 ? 1.05 : 1 / 1.05, 600);
      else panHorizontal(viewport, 120);
      refitPrice(viewport, [plot]);
      const mapper = new TimeMapper(viewport.firstVisibleIndex, viewport.barSpacing, 0, bars);
      const barIndex = Math.max(0, Math.min(bars.length - 1, Math.floor(viewport.firstVisibleIndex + 400 / viewport.barSpacing)));
      const bar = bars[barIndex]!;
      const rect = makeRect(0, 0, viewport.width - 68, viewport.height - 26);
      const state: RenderState = {
        viewport, plots: [plot], drawings,
        crosshair: { x: mapper.xOfIndex(barIndex), y: rect.height / 2, barIndex, time: bar.time, price: bar.close },
        syncedCrosshair: null, selectedDrawingId: drawings[0]!.id, previewDrawing: null,
      };
      renderer.render(state);
    };

    for (let i = 0; i < 3; i++) renderFrame(i);
    history.context.ops = 0;
    overlay.context.ops = 0;
    const durations: number[] = [];
    for (let i = 0; i < 60; i++) {
      const start = performance.now();
      renderFrame(i + 3);
      durations.push(performance.now() - start);
    }
    const p95Frame = p95(durations);
    // Envelope path: draw calls are bounded by pixel columns, not by 100,000 bars.
    expect(history.context.ops / 60).toBeLessThan(12_000);
    expect(p95Frame).toBeLessThanOrEqual(16.7);
    console.log(`100k-bar render benchmark: p95=${p95Frame.toFixed(3)} ms, max=${Math.max(...durations).toFixed(3)} ms, history ops/frame=${(history.context.ops / 60).toFixed(0)}`);
  });
});