import { describe, expect, it } from 'vitest';
import { toHeikinAshi } from '../../src/chart/heikin-ashi.js';
import { displayBars, type ViewportState } from '../../src/chart/viewport.js';
import { makeBars } from './fixtures.js';

describe('Heikin Ashi', () => {
  it('matches hand-computed formulas without lookahead', () => {
    const bars = [
      { time: 1, open: 10, high: 14, low: 8, close: 12, volume: 5 },
      { time: 2, open: 12, high: 16, low: 9, close: 10, volume: 6 },
      { time: 3, open: 10, high: 13, low: 7, close: 11, volume: 7 },
    ];
    const ha = toHeikinAshi(bars);
    // bar 0: close=(10+14+8+12)/4=11, open=(10+12)/2=11, high=14, low=8
    expect(ha[0]).toEqual({ time: 1, open: 11, high: 14, low: 8, close: 11, volume: 5 });
    // bar 1: close=(12+16+9+10)/4=11.75, open=(11+11)/2=11, high=16, low=9
    expect(ha[1]).toEqual({ time: 2, open: 11, high: 16, low: 9, close: 11.75, volume: 6 });
    // bar 2: close=(10+13+7+11)/4=10.25, open=(11+11.75)/2=11.375, high=13, low=7
    expect(ha[2]).toEqual({ time: 3, open: 11.375, high: 13, low: 7, close: 10.25, volume: 7 });
  });

  it('preserves UTC time, volume and forming flag', () => {
    const bars = makeBars(30);
    const last = bars[bars.length - 1]!;
    const withForming = [...bars.slice(0, -1), { ...last, forming: true }];
    const ha = toHeikinAshi(withForming);
    expect(ha.length).toBe(withForming.length);
    for (let i = 0; i < ha.length; i++) {
      expect(ha[i]!.time).toBe(withForming[i]!.time);
      expect(ha[i]!.volume).toBe(withForming[i]!.volume);
      expect(ha[i]!.high).toBe(Math.max(withForming[i]!.high, ha[i]!.open, ha[i]!.close));
      expect(ha[i]!.low).toBe(Math.min(withForming[i]!.low, ha[i]!.open, ha[i]!.close));
    }
    expect(ha[ha.length - 1]!.forming).toBe(true);
    expect(ha[0]!.forming).toBeUndefined();
  });

  it('caches transformed bars on the viewport until barsVersion changes', () => {
    const bars = makeBars(100, { seed: 99 });
    const state: ViewportState = {
      bars, chartType: 'heikin-ashi', volume: false,
      priceScale: { mode: 'regular', auto: true, invert: false },
      firstVisibleIndex: 0, barSpacing: 8,
      priceRange: { low: 0, high: 100, reference: 100 },
      autoPrice: true, barsVersion: 1, haBars: null, haBarsVersion: -1,
      width: 800, height: 600,
    };
    const first = displayBars(state);
    expect(displayBars(state)).toBe(first);
    expect(first).toEqual(toHeikinAshi(bars));
    state.barsVersion = 2;
    expect(displayBars(state)).not.toBe(first);
  });

  it('is prefix-stable (no future bar influences earlier output)', () => {
    const bars = makeBars(200, { seed: 77 });
    const full = toHeikinAshi(bars);
    const prefix = toHeikinAshi(bars.slice(0, 100));
    expect(prefix).toEqual(full.slice(0, 100));
  });
});