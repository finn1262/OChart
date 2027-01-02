import { describe, expect, it } from 'vitest';
import {
  fitPriceRange, fromScale, panPriceRange, PriceMapper, toScale, zoomPriceRange,
} from '../../src/chart/scales.js';
import {
  clampBarSpacing, DEFAULT_BAR_SPACING, makeRect, panPrice, resetPriceScale, resetTimeScale,
  scalePrice, setBarSpacing, TimeMapper, zoomHorizontal, panHorizontal, type ViewportState,
} from '../../src/chart/viewport.js';
import { makeBars } from './fixtures.js';

const rect = makeRect(0, 0, 1000, 500);
const regularScale = { mode: 'regular' as const, auto: true, invert: false };

describe('Price scales', () => {
  it('round-trips linear, log, percent and indexed transforms', () => {
    const modes = ['regular', 'log', 'percent', 'indexed'] as const;
    const reference = 120;
    for (const mode of modes) {
      for (const price of [10, 100, 120, 250, 1000]) {
        expect(fromScale(toScale(price, mode, reference), mode, reference)).toBeCloseTo(price, 8);
      }
    }
    expect(toScale(240, 'percent', 120)).toBeCloseTo(100, 8);
    expect(toScale(240, 'indexed', 120)).toBeCloseTo(200, 8);
    expect(toScale(1000, 'log', 120) - toScale(100, 'log', 120)).toBeCloseTo(1, 8);
  });

  it('maps prices to pixels and inverts correctly', () => {
    const range = { low: 100, high: 200, reference: 100 };
    const normal = new PriceMapper(rect, range, regularScale);
    expect(normal.map(200)).toBeCloseTo(0);
    expect(normal.map(100)).toBeCloseTo(500);
    expect(normal.map(150)).toBeCloseTo(250);
    expect(normal.unmap(250)).toBeCloseTo(150);
    expect(normal.unmap(0)).toBeCloseTo(200);
    expect(normal.unmap(500)).toBeCloseTo(100);

    const inverted = new PriceMapper(rect, range, { ...regularScale, invert: true });
    expect(inverted.map(200)).toBeCloseTo(500);
    expect(inverted.map(100)).toBeCloseTo(0);
    expect(inverted.unmap(250)).toBeCloseTo(150);
  });

  it('maps log scale in log space, with correct invert', () => {
    const range = { low: 1, high: 3, reference: 10 };
    const scale = { mode: 'log' as const, auto: false, invert: false };
    const mapper = new PriceMapper(rect, range, scale);
    expect(mapper.map(100)).toBeCloseTo(250); // log10(100)=2 halfway between 1 and 3
    expect(mapper.unmap(125)).toBeCloseTo(Math.pow(10, 2.5), 6);
    const inv = new PriceMapper(rect, range, { ...scale, invert: true });
    expect(inv.map(100)).toBeCloseTo(250);
    expect(inv.unmap(125)).toBeCloseTo(Math.pow(10, 1.5), 6);
  });

  it('anchors price zoom at the cursor position', () => {
    const mapper = new PriceMapper(rect, { low: 100, high: 200, reference: 100 }, regularScale);
    const anchorY = 125;
    const priceUnderCursor = mapper.unmap(anchorY);
    const zoomed = mapper.zoom(0.5, anchorY);
    const next = new PriceMapper(rect, zoomed, regularScale);
    expect(next.unmap(anchorY)).toBeCloseTo(priceUnderCursor, 8);
    expect(zoomed.high - zoomed.low).toBeCloseTo(50, 8);
  });

  it('auto-fits visible bars and overlay plots only', () => {
    const bars = makeBars(100, { seed: 3 });
    const range = fitPriceRange(bars, 10, 20, regularScale);
    const visible = bars.slice(10, 21);
    const min = Math.min(...visible.map((b) => b.low));
    const max = Math.max(...visible.map((b) => b.high));
    expect(range.low).toBeLessThan(min);
    expect(range.high).toBeGreaterThan(max);
    expect(range.reference).toBe(bars[10]!.close);
    const withPlot = fitPriceRange(bars, 10, 20, regularScale, [{
      id: 'p', name: 'p', kind: 'line', color: '#fff', values: bars.map((_, i) => i === 15 ? 9999 : null),
    }]);
    expect(withPlot.high).toBeGreaterThan(9999);
  });
});

describe('Time scale and viewport', () => {
  it('keeps the bar under the cursor stationary during horizontal zoom', () => {
    const bars = makeBars(1000, { seed: 9 });
    const state: ViewportState = {
      bars, chartType: 'candles', volume: false, priceScale: regularScale,
      firstVisibleIndex: 100, barSpacing: 8,
      priceRange: { low: 0, high: 100, reference: 100 }, autoPrice: true,
      width: 1000, height: 600,
    };
    const cursorX = 300;
    const before = new TimeMapper(state.firstVisibleIndex, state.barSpacing, 0, bars);
    const indexBefore = before.indexAtX(cursorX);
    zoomHorizontal(state, 1.15, cursorX);
    const after = new TimeMapper(state.firstVisibleIndex, state.barSpacing, 0, bars);
    expect(after.indexAtX(cursorX)).toBeCloseTo(indexBefore, 6);
  });

  it('pans horizontally and snaps crosshair to bar centers', () => {
    const bars = makeBars(500, { seed: 11 });
    const state: ViewportState = {
      bars, chartType: 'candles', volume: false, priceScale: regularScale,
      firstVisibleIndex: 50, barSpacing: 10,
      priceRange: { low: 0, high: 100, reference: 100 }, autoPrice: true,
      width: 1000, height: 600,
    };
    panHorizontal(state, 50);
    expect(state.firstVisibleIndex).toBeCloseTo(45, 8);
    const mapper = new TimeMapper(state.firstVisibleIndex, state.barSpacing, 0, bars);
    const snapped = mapper.barAtX(127);
    expect(snapped.x).toBeCloseTo(mapper.xOfIndex(snapped.index));
    expect(snapped.time).toBe(bars[snapped.index]!.time);
    expect(mapper.xOfTime(bars[123]!.time)).toBeCloseTo(mapper.xOfIndex(123));
    expect(TimeMapper.formatUtc(Date.UTC(2026, 0, 2, 13, 45), false)).toBe('13:45');
  });

  it('pans and scales the price axis with pure range helpers and inverted support', () => {
    const range = { low: 100, high: 200, reference: 100 };
    const normal = panPriceRange(range, 50, rect, false);
    expect(normal.low).toBeCloseTo(110, 8);
    expect(normal.high).toBeCloseTo(210, 8);
    const inverted = panPriceRange(range, 50, rect, true);
    expect(inverted.low).toBeCloseTo(90, 8);
    const zoomed = zoomPriceRange(range, 0.5, 250, rect, false);
    expect(zoomed.high - zoomed.low).toBeCloseTo(50, 8);
    expect(zoomed.low + (zoomed.high - zoomed.low) / 2).toBeCloseTo(150, 8);
    const invertedZoom = zoomPriceRange(range, 0.5, 250, rect, true);
    expect(invertedZoom.high - invertedZoom.low).toBeCloseTo(50, 8);
  });

  it('supports price-axis pan/scale, bar spacing and double-click resets', () => {
    const bars = makeBars(500, { seed: 13 });
    const state: ViewportState = {
      bars, chartType: 'candles', volume: false, priceScale: regularScale,
      firstVisibleIndex: 100, barSpacing: 8,
      priceRange: { low: 90, high: 110, reference: 100 }, autoPrice: true,
      width: 1000, height: 600,
    };
    const before = state.priceRange.high - state.priceRange.low;
    scalePrice(state, 0.5, 250);
    expect(state.autoPrice).toBe(false);
    expect(state.priceScale.auto).toBe(false);
    expect(state.priceRange.high - state.priceRange.low).toBeCloseTo(before / 2, 8);
    panPrice(state, 50);
    expect(state.priceRange.low).toBeGreaterThan(90);
    const fittedLow = state.priceRange.low;
    resetPriceScale(state);
    expect(state.autoPrice).toBe(true);
    expect(state.priceRange.low).not.toBe(fittedLow);

    expect(clampBarSpacing(Number.NaN)).toBe(DEFAULT_BAR_SPACING);
    expect(clampBarSpacing(Number.POSITIVE_INFINITY)).toBe(DEFAULT_BAR_SPACING);
    expect(clampBarSpacing(0)).toBe(DEFAULT_BAR_SPACING);
    expect(clampBarSpacing(-4)).toBe(DEFAULT_BAR_SPACING);
    setBarSpacing(state, 14, 300);
    expect(state.barSpacing).toBe(14);
    resetTimeScale(state);
    expect(state.barSpacing).toBe(DEFAULT_BAR_SPACING);
    expect(state.firstVisibleIndex + priceRectWidth(state) / state.barSpacing).toBeGreaterThan(bars.length - 2);
  });

  it('interpolates xOfTime between adjacent bars across gaps without average-step drift', () => {
    const times = [0, 60_000, 120_000, 600_000, 660_000, 720_000];
    const bars = makeBars(times.length, { seed: 21, startMs: 0, stepMs: 60_000 })
      .map((bar, index) => ({ ...bar, time: times[index]! }));
    const mapper = new TimeMapper(0, 10, 0, bars);
    expect(mapper.xOfTime(0)).toBe(0);
    expect(mapper.xOfTime(60_000)).toBeCloseTo(10, 8);
    expect(mapper.xOfTime(360_000)).toBeCloseTo(25, 8); // halfway across the 8-minute gap -> index 2.5
    expect(mapper.xOfTime(690_000)).toBeCloseTo(45, 8); // between bars 4 and 5 -> index 4.5
    expect(mapper.xOfTime(-30_000)).toBeCloseTo(-5, 8); // extrapolates the first real interval
    expect(mapper.xOfTime(750_000)).toBeCloseTo(55, 8); // extrapolates the last real interval
    const single = new TimeMapper(0, 10, 0, [bars[0]!]);
    expect(single.xOfTime(1_000_000)).toBe(0);
    const empty = new TimeMapper(0, 10, 12, []);
    expect(empty.xOfTime(0)).toBe(12);
  });
});

function priceRectWidth(state: ViewportState): number {
  return Math.max(1, state.width - 68);
}