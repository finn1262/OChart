import { describe, expect, it } from 'vitest';
import type { Plot } from '../../src/shared/types.js';
import type { RenderSurface } from '../../src/chart/canvas.js';
import { EnvelopeCache, virtualColumnAt } from '../../src/chart/envelope.js';
import { ChartRenderer, type RenderState } from '../../src/chart/renderer.js';
import { DEFAULT_CHART_THEME } from '../../src/chart/theme.js';
import {
  priceRect, refitPrice, TimeMapper, timeRect, volumeRect, type ExtendedChartType, type ViewportState,
} from '../../src/chart/viewport.js';
import { makeBars } from './fixtures.js';
import { MockDrawContext } from './mock-canvas.js';

interface RectOp {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
  readonly style: string;
}

interface PathOp {
  readonly x: number;
  readonly y: number;
  readonly style: string;
}

interface LabelOp {
  readonly text: string;
  readonly x: number;
  readonly y: number;
  readonly baseline: CanvasTextBaseline;
  readonly font: string;
}

class RecordingContext extends MockDrawContext {
  readonly fills: RectOp[] = [];
  readonly strokes: RectOp[] = [];
  readonly paths: PathOp[] = [];
  readonly labels: LabelOp[] = [];

  override fillRect(x: number, y: number, w: number, h: number): void {
    super.fillRect(x, y, w, h);
    this.fills.push({ x, y, w, h, style: this.fillStyle });
  }
  override strokeRect(x: number, y: number, w: number, h: number): void {
    super.strokeRect(x, y, w, h);
    this.strokes.push({ x, y, w, h, style: this.strokeStyle });
  }
  override moveTo(x: number, y: number): void {
    super.moveTo(x, y);
    this.paths.push({ x, y, style: this.strokeStyle });
  }
  override lineTo(x: number, y: number): void {
    super.lineTo(x, y);
    this.paths.push({ x, y, style: this.strokeStyle });
  }
  override fillText(text: string, x: number, y: number): void {
    super.fillText(text, x, y);
    this.labels.push({ text, x, y, baseline: this.textBaseline, font: this.font });
  }
}

type BarSeries = ReturnType<typeof makeBars>;

function makeViewport(bars: BarSeries, overrides: Partial<ViewportState> = {}): ViewportState {
  return {
    bars,
    chartType: 'candles',
    volume: false,
    priceScale: { mode: 'regular', auto: true, invert: false },
    firstVisibleIndex: 0,
    barSpacing: 8,
    priceRange: { low: 90, high: 110, reference: 100 },
    autoPrice: true,
    barsVersion: 0,
    envelopeCache: new EnvelopeCache(),
    haBars: null,
    haBarsVersion: -1,
    width: 600,
    height: 320,
    ...overrides,
  };
}

function renderState(viewport: ViewportState, overrides: Partial<RenderState> = {}): RenderState {
  return {
    viewport,
    plots: [],
    drawings: [],
    crosshair: null,
    syncedCrosshair: null,
    selectedDrawingId: null,
    previewDrawing: null,
    ...overrides,
  };
}

function renderView(state: RenderState, width: number, height: number): {
  readonly history: RecordingContext;
  readonly overlay: RecordingContext;
} {
  const history = new RecordingContext();
  const overlay = new RecordingContext();
  const surface = (context: RecordingContext): RenderSurface => ({
    context,
    cssWidth: width,
    cssHeight: height,
    resize: () => undefined,
  });
  new ChartRenderer(surface(history), surface(overlay)).render(state);
  return { history, overlay };
}

/** Column indexes where the aggregated envelope should paint, derived from bar data only. */
function expectedColumns(env: ReturnType<EnvelopeCache['getVirtual']>, firstVisibleIndex: number, plotWidth: number): number[] {
  const phase = firstVisibleIndex * env.barSpacing;
  const columns: number[] = [];
  for (let v = 0; v < env.columns; v++) {
    if (env.filled[v] !== 1) continue;
    const col = Math.ceil(v - phase - 0.5) + 0;
    if (col >= 0 && col < plotWidth) columns.push(col);
  }
  return columns.sort((a, b) => a - b);
}

function uniqueSorted(values: readonly number[]): number[] {
  return [...new Set(values)].sort((a, b) => a - b);
}

/** Same viewport without the shared envelope cache (forces the direct fitPriceRange path). */
function withoutEnvelopeCache(vp: ViewportState): ViewportState {
  return {
    bars: vp.bars,
    chartType: vp.chartType,
    volume: vp.volume,
    priceScale: vp.priceScale,
    firstVisibleIndex: vp.firstVisibleIndex,
    barSpacing: vp.barSpacing,
    priceRange: vp.priceRange,
    autoPrice: vp.autoPrice,
    barsVersion: vp.barsVersion,
    haBars: vp.haBars,
    haBarsVersion: vp.haBarsVersion,
    width: vp.width,
    height: vp.height,
  };
}

function priceFillColumns(history: RecordingContext, plotLeft: number): number[] {
  return uniqueSorted(history.fills
    .filter((op) => op.w === 1 && (op.style === DEFAULT_CHART_THEME.up || op.style === DEFAULT_CHART_THEME.down))
    .map((op) => Math.round(op.x - plotLeft)));
}

function volumeFillColumns(history: RecordingContext, plotLeft: number): number[] {
  return uniqueSorted(history.fills
    .filter((op) => op.w === 1 && (op.style === DEFAULT_CHART_THEME.volumeUp || op.style === DEFAULT_CHART_THEME.volumeDown))
    .map((op) => Math.round(op.x - plotLeft)));
}

const SPACINGS = [0.002, 0.011, 0.05, 0.2, 0.37, 0.5, 0.73, 0.9] as const;
const FIRSTS = [0, 3.7, 25, 60.4] as const;
const SERIES_TYPES: readonly ExtendedChartType[] = ['candles', 'hollow-candles', 'bars', 'line', 'area'];

describe('Aggregated envelope rendering alignment (#230)', () => {
  it.each(SPACINGS)('candle, hollow, bars, line and area columns match TimeMapper at barSpacing %s', (barSpacing) => {
    const bars = makeBars(400, { seed: 230 });
    for (const firstVisibleIndex of FIRSTS) {
      for (const chartType of SERIES_TYPES) {
        const vp = makeViewport(bars, { barSpacing, firstVisibleIndex, chartType, volume: false });
        refitPrice(vp, []);
        const rect = priceRect(vp);
        const env = new EnvelopeCache().getVirtual(bars, barSpacing, vp.barsVersion, chartType);
        const expected = expectedColumns(env, firstVisibleIndex, rect.width);
        expect(expected.length).toBeGreaterThan(0);

        // Bar-level aggregation and alignment against TimeMapper (independent of the envelope cache).
        const mapper = new TimeMapper(firstVisibleIndex, barSpacing, rect.left, bars);
        for (const col of expected) {
          const v = virtualColumnAt(env, col, firstVisibleIndex);
          expect(v).toBeGreaterThanOrEqual(0);
          expect(col).toBe(Math.ceil(v - firstVisibleIndex * barSpacing - 0.5) + 0);
          let lo = Infinity;
          let hi = -Infinity;
          let volume = 0;
          let open = 0;
          let close = 0;
          let count = 0;
          let sumX = 0;
          for (let i = 0; i < bars.length; i++) {
            if (Math.floor(i * barSpacing) !== v) continue;
            const bar = bars[i]!;
            if (count === 0) {
              lo = bar.low;
              hi = bar.high;
              open = bar.open;
            } else {
              if (bar.low < lo) lo = bar.low;
              if (bar.high > hi) hi = bar.high;
            }
            close = bar.close;
            volume += bar.volume;
            count++;
            sumX += mapper.xOfIndex(i) - rect.left;
          }
          expect(count).toBeGreaterThan(0);
          expect(env.low[v]).toBeCloseTo(lo, 10);
          expect(env.high[v]).toBeCloseTo(hi, 10);
          expect(env.open[v]).toBeCloseTo(open, 10);
          expect(env.close[v]).toBeCloseTo(close, 10);
          expect(env.volume[v]).toBeCloseTo(volume, 6);
          // Every bar in the column sits within one pixel of the drawn column centre.
          expect(Math.abs(sumX / count - (col + 0.5))).toBeLessThanOrEqual(1);
        }

        const { history } = renderView(renderState(vp), vp.width, vp.height);
        let drawn: number[];
        if (chartType === 'line' || chartType === 'area') {
          drawn = uniqueSorted(history.paths
            .filter((op) => op.style === DEFAULT_CHART_THEME.up)
            .map((op) => Math.round(op.x - rect.left - 0.5)));
        } else {
          const fills = history.fills
            .filter((op) => op.w === 1 && (op.style === DEFAULT_CHART_THEME.up || op.style === DEFAULT_CHART_THEME.down))
            .map((op) => Math.round(op.x - rect.left));
          const strokes = history.strokes
            .filter((op) => op.w === 1 && (op.style === DEFAULT_CHART_THEME.up || op.style === DEFAULT_CHART_THEME.down))
            .map((op) => Math.round(op.x - rect.left));
          drawn = uniqueSorted([...fills, ...strokes]);
        }
        expect(drawn).toEqual(expected);
      }
    }
  });

  it('aggregated volume columns align with the aggregated price columns', () => {
    const bars = makeBars(400, { seed: 2301 });
    for (const barSpacing of [0.002, 0.011, 0.2, 0.5, 0.9]) {
      for (const firstVisibleIndex of FIRSTS) {
        const vp = makeViewport(bars, { barSpacing, firstVisibleIndex, volume: true });
        refitPrice(vp, []);
        const rect = priceRect(vp);
        const vol = volumeRect(vp);
        const env = new EnvelopeCache().getVirtual(bars, barSpacing, vp.barsVersion, vp.chartType);
        const expected = expectedColumns(env, firstVisibleIndex, rect.width);
        const { history } = renderView(renderState(vp), vp.width, vp.height);
        expect(priceFillColumns(history, rect.left)).toEqual(expected);
        expect(volumeFillColumns(history, vol.left)).toEqual(expected);
      }
    }
  });

  it.each([0.002, 0.01, 0.1, 0.5, 0.7])('500 bars zoomed out in ~1100px at spacing %s paints nothing right of the data', (barSpacing) => {
    const bars = makeBars(500, { seed: 2302 });
    const width = 1168; // 1100 px plot + 68 px price axis
    const height = 700;
    for (const firstVisibleIndex of [-20, 0, 15]) {
      const vp = makeViewport(bars, { barSpacing, firstVisibleIndex, volume: true, width, height });
      refitPrice(vp, []);
      const rect = priceRect(vp);
      const vol = volumeRect(vp);
      const env = new EnvelopeCache().getVirtual(bars, barSpacing, vp.barsVersion, vp.chartType);
      const expected = expectedColumns(env, firstVisibleIndex, rect.width);
      const lastExpected = expected[expected.length - 1]!;
      const { history } = renderView(renderState(vp), width, height);
      const priceCols = priceFillColumns(history, rect.left);
      const volumeCols = volumeFillColumns(history, vol.left);
      expect(priceCols).toEqual(expected);
      expect(volumeCols).toEqual(expected);
      expect(priceCols.length).toBeLessThanOrEqual(env.columns);
      // No trailing full-width block: the last painted column is the data's last column.
      expect(Math.max(...priceCols)).toBe(lastExpected);
      expect(Math.max(...volumeCols)).toBe(lastExpected);
      expect(lastExpected).toBeLessThan(rect.width / 2);
    }
  });

  it('envelope-mode autoscale equals direct fit for the same visible slice', () => {
    const bars = makeBars(800, { seed: 2303 });
    for (const mode of ['regular', 'log', 'percent', 'indexed'] as const) {
      for (const barSpacing of [0.011, 0.2, 0.5, 0.9]) {
        for (const firstVisibleIndex of [0, 17.3, 250.6, 520]) {
          for (const chartType of ['candles', 'heikin-ashi'] as const) {
            const base = makeViewport(bars, {
              barSpacing, firstVisibleIndex, chartType, width: 900, height: 600,
              priceScale: { mode, auto: true, invert: false },
            });
            const direct: ViewportState = withoutEnvelopeCache(base);
            const cached: ViewportState = { ...direct, envelopeCache: new EnvelopeCache() };
            refitPrice(direct, []);
            refitPrice(cached, []);
            expect(cached.priceRange.reference).toBe(direct.priceRange.reference);
            expect(cached.priceRange.low).toBe(direct.priceRange.low);
            expect(cached.priceRange.high).toBe(direct.priceRange.high);
          }
        }
      }
    }
  });

  it('envelope-mode autoscale includes overlay and band plots identically', () => {
    const bars = makeBars(400, { seed: 2304 });
    const plots: Plot[] = [
      { id: 'high', name: 'high', kind: 'line', color: '#fff', values: bars.map(() => 500) },
      { id: 'band', name: 'band', kind: 'band', color: '#fff', values: bars.map(() => 50), values2: bars.map(() => 40) },
    ];
    for (const barSpacing of [0.011, 0.5]) {
      const base = makeViewport(bars, { barSpacing, firstVisibleIndex: 120.5, width: 900, height: 600 });
      const direct: ViewportState = withoutEnvelopeCache(base);
      const cached: ViewportState = { ...direct, envelopeCache: new EnvelopeCache() };
      refitPrice(direct, plots);
      refitPrice(cached, plots);
      expect(cached.priceRange).toEqual(direct.priceRange);
    }
  });

  it('keeps the top and bottom price axis tick labels inside the plot rect', () => {
    const bars = makeBars(50, { seed: 2305 });
    const vp = makeViewport(bars, { barSpacing: 8, firstVisibleIndex: 0, volume: true, width: 400, height: 300 });
    refitPrice(vp, []);
    const rect = priceRect(vp);
    const { history } = renderView(renderState(vp), vp.width, vp.height);
    const axisX = rect.left + rect.width + 6;
    const priceLabels = history.labels.filter((label) => Math.abs(label.x - axisX) < 1e-9);
    expect(priceLabels).toHaveLength(6);
    const size = Number(/(\d+)px/.exec(priceLabels[0]!.font)?.[1] ?? 11);
    expect(size).toBeGreaterThan(0);
    for (const label of priceLabels) {
      const top = label.baseline === 'top' ? label.y : label.baseline === 'bottom' ? label.y - size : label.y - size / 2;
      const bottom = label.baseline === 'top' ? label.y + size : label.baseline === 'bottom' ? label.y : label.y + size / 2;
      expect(top).toBeGreaterThanOrEqual(rect.top);
      expect(bottom).toBeLessThanOrEqual(rect.bottom);
    }
    expect(priceLabels[0]!.baseline).toBe('top');
    expect(priceLabels[5]!.baseline).toBe('bottom');
  });

  it('clamps crosshair labels at the plot edges', () => {
    const bars = makeBars(20, { seed: 2306 });
    const vp = makeViewport(bars, { barSpacing: 10, firstVisibleIndex: 0, volume: true, width: 400, height: 300 });
    refitPrice(vp, []);
    const rect = priceRect(vp);
    const time = timeRect(vp);
    const { overlay } = renderView(
      renderState(vp, {
        crosshair: { x: rect.left + 0.5, y: rect.top + 0.5, barIndex: 0, time: bars[0]!.time, price: bars[0]!.close },
      }),
      vp.width,
      vp.height,
    );
    const priceBox = overlay.fills.find((op) => op.w === 64);
    expect(priceBox).toBeDefined();
    expect(priceBox!.y).toBeGreaterThanOrEqual(rect.top);
    expect(priceBox!.y + priceBox!.h).toBeLessThanOrEqual(rect.bottom);
    const timeBox = overlay.fills.find((op) => op.h === time.height - 4);
    expect(timeBox).toBeDefined();
    expect(timeBox!.x).toBeGreaterThanOrEqual(0);
    expect(timeBox!.x + timeBox!.w).toBeLessThanOrEqual(time.width);
  });
});
