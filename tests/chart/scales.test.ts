import { describe, expect, it } from 'vitest';
import { fitPriceRange, fromScale, PriceMapper, toScale } from '../../src/chart/scales.js';
import { makeRect, TimeMapper, zoomHorizontal, panHorizontal, type ViewportState } from '../../src/chart/viewport.js';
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
});