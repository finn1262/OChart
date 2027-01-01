import { describe, expect, it } from 'vitest';
import type { RenderSurface } from '../../src/chart/canvas.js';
import { ChartRenderer, type RenderState } from '../../src/chart/renderer.js';
import {
  formatDisplayTime, isValidDisplayTimezone, TimeMapper, type ViewportState,
} from '../../src/chart/viewport.js';
import { makeBars } from './fixtures.js';
import { MockDrawContext } from './mock-canvas.js';

class RecordingContext extends MockDrawContext {
  readonly strokeRects: Array<readonly [number, number, number, number]> = [];
  readonly fillRects: Array<readonly [number, number, number, number]> = [];

  override strokeRect(x: number, y: number, w: number, h: number): void {
    super.strokeRect(x, y, w, h);
    this.strokeRects.push([x, y, w, h]);
  }
  override fillRect(x: number, y: number, w: number, h: number): void {
    super.fillRect(x, y, w, h);
    this.fillRects.push([x, y, w, h]);
  }
}

function makeState(bars: ReturnType<typeof makeBars>, overrides: Partial<ViewportState> = {}): ViewportState {
  return {
    bars,
    chartType: 'candles',
    volume: false,
    priceScale: { mode: 'regular', auto: true, invert: false },
    firstVisibleIndex: 0,
    barSpacing: 10,
    priceRange: { low: 90, high: 110, reference: 100 },
    autoPrice: true,
    barsVersion: 0,
    haBars: null,
    haBarsVersion: -1,
    width: 400,
    height: 300,
    ...overrides,
  };
}

function rendererPair(): { readonly history: RecordingContext; readonly overlay: RecordingContext; readonly renderer: ChartRenderer } {
  const history = new RecordingContext();
  const overlay = new RecordingContext();
  const surface = (context: RecordingContext): RenderSurface => ({
    context, cssWidth: 400, cssHeight: 300, resize: () => undefined,
  });
  return { history, overlay, renderer: new ChartRenderer(surface(history), surface(overlay)) };
}

function renderState(viewport: ViewportState, extra: Partial<RenderState> = {}): RenderState {
  return {
    viewport,
    plots: [],
    drawings: [],
    crosshair: null,
    syncedCrosshair: null,
    selectedDrawingId: null,
    previewDrawing: null,
    ...extra,
  };
}

describe('renderer appearance wiring', () => {
  it('honours showGrid while keeping axis labels', () => {
    const bars = makeBars(20, { startMs: Date.UTC(2026, 0, 1, 19, 0, 0) });
    const state = makeState(bars, { barSpacing: 20 });
    const withGrid = rendererPair();
    withGrid.renderer.render(renderState(state, { showGrid: true }));
    const withoutGrid = rendererPair();
    withoutGrid.renderer.render(renderState(state, { showGrid: false }));
    expect(withoutGrid.history.ops).toBeLessThan(withGrid.history.ops);
    expect(withoutGrid.history.texts.length).toBe(withGrid.history.texts.length);
    expect(withoutGrid.history.texts.length).toBeGreaterThan(0);
  });

  it('draws up-candles hollow and down-candles filled for hollow-candles style', () => {
    const bars: readonly [
      { time: number; open: number; high: number; low: number; close: number; volume: number },
      { time: number; open: number; high: number; low: number; close: number; volume: number },
    ] = [
      { time: Date.UTC(2026, 0, 1), open: 95, high: 105, low: 94, close: 102, volume: 10 },
      { time: Date.UTC(2026, 0, 1, 1), open: 102, high: 104, low: 93, close: 96, volume: 10 },
    ];
    const filled = rendererPair();
    filled.renderer.render(renderState(makeState(bars, { chartType: 'candles', firstVisibleIndex: 0 })));
    expect(filled.history.strokeRects).toHaveLength(0);

    const hollow = rendererPair();
    hollow.renderer.render(renderState(makeState(bars, { chartType: 'hollow-candles', firstVisibleIndex: 0 })));
    expect(hollow.history.strokeRects).toHaveLength(1);
    // One up body stroked instead of filled; down body still filled.
    expect(hollow.history.fillRects.length).toBe(filled.history.fillRects.length - 1);
  });

  it('formats view-only time axis and crosshair labels in the selected time zone', () => {
    const time = Date.UTC(2026, 0, 1, 19, 0, 0);
    const bars = makeBars(4, { startMs: time, stepMs: 3_600_000 });
    const state = makeState(bars, { barSpacing: 100 });
    const utc = rendererPair();
    utc.renderer.render(renderState(state, { displayTimezone: 'UTC' }));
    const ny = rendererPair();
    ny.renderer.render(renderState(state, { displayTimezone: 'America/New_York' }));
    // Bar 0 at x=0 is clipped by the axis margin, so bar 1 (20:00 UTC / 15:00 ET) is the first label.
    expect(utc.history.texts.some((text) => text.includes('20:00'))).toBe(true);
    expect(ny.history.texts.some((text) => text.includes('15:00'))).toBe(true);
    expect(bars[0]!.time).toBe(time); // stored UTC timestamps are unchanged

    const crosshair = rendererPair();
    crosshair.renderer.render(renderState(state, {
      displayTimezone: 'America/New_York',
      crosshair: { x: 50, y: 100, barIndex: 0, time, price: 100 },
    }));
    expect(crosshair.overlay.texts.some((text) => text.includes('14:00'))).toBe(true);
  });

  it('validates IANA time zones and falls back to UTC', () => {
    expect(isValidDisplayTimezone('UTC')).toBe(true);
    expect(isValidDisplayTimezone('Asia/Tokyo')).toBe(true);
    expect(isValidDisplayTimezone('Mars/Olympus')).toBe(false);
    expect(isValidDisplayTimezone('')).toBe(false);
    expect(formatDisplayTime(Date.UTC(2026, 0, 1, 19, 5), 'UTC', false)).toBe('19:05');
    expect(formatDisplayTime(Date.UTC(2026, 0, 1, 19, 5), 'Asia/Tokyo', false)).toBe('04:05');
    expect(TimeMapper.formatInZone(Date.UTC(2026, 0, 1, 19, 5), false, 'America/New_York')).toBe('14:05');
    expect(TimeMapper.formatInZone(Date.UTC(2026, 0, 1, 19, 5), false, 'Invalid/Zone')).toBe('19:05');
  });
});
