import { describe, expect, it } from 'vitest';
import {
  createDrawing, distanceToSegment, DrawingStore, drawingHandles, hitTestDrawing,
  parseDrawings, serializeDrawings, snapAnchor, type DrawingView,
} from '../../src/chart/drawings.js';
import { PriceMapper } from '../../src/chart/scales.js';
import { makeRect, TimeMapper } from '../../src/chart/viewport.js';
import { makeBars } from './fixtures.js';

const bars = makeBars(120, { seed: 42 });
const rect = makeRect(0, 0, 1000, 500);
const priceMapper = new PriceMapper(rect, { low: 0, high: 200, reference: 100 }, {
  mode: 'regular', auto: true, invert: false,
});
const timeMapper = new TimeMapper(0, 10, 0, bars);
const view: DrawingView = { timeMapper, priceMapper, bounds: rect, bars };

const anchor = (index: number, price: number) => ({ time: bars[index]!.time, price });
const xy = (index: number, price: number) => ({ x: timeMapper.xOfIndex(index), y: priceMapper.map(price) });

describe('Drawing geometry and hit-testing', () => {
  it('computes point-to-segment distance', () => {
    expect(distanceToSegment(5, 0, 0, 0, 10, 0)).toBeCloseTo(0);
    expect(distanceToSegment(5, 4, 0, 0, 10, 0)).toBeCloseTo(4);
    expect(distanceToSegment(-3, 0, 0, 0, 10, 0)).toBeCloseTo(3);
  });

  it('hit-tests anchor handles first for every tool', () => {
    for (const tool of ['trendline', 'ray', 'horizontal-line', 'vertical-line', 'rectangle',
      'fib-retracement', 'text', 'measure', 'brush', 'long-position', 'short-position']) {
      const drawing = createDrawing(tool, [anchor(10, 100), anchor(30, 120)]);
      const handles = drawingHandles(drawing, view);
      expect(handles.length).toBe(2);
      const hit = hitTestDrawing(drawing, handles[0]!.x, handles[0]!.y, view);
      expect(hit.hit).toBe(true);
      expect(hit.handleIndex).toBe(0);
    }
  });

  it('hit-tests line geometry, horizontal/vertical lines, rectangles and fib levels', () => {
    const trend = createDrawing('trendline', [anchor(10, 100), anchor(30, 140)]);
    const mid = xy(20, 120);
    expect(hitTestDrawing(trend, mid.x, mid.y, view).hit).toBe(true);
    expect(hitTestDrawing(trend, mid.x, mid.y + 30, view).hit).toBe(false);

    const ray = createDrawing('ray', [anchor(10, 100), anchor(20, 100)]);
    expect(hitTestDrawing(ray, xy(80, 100).x, xy(80, 100).y, view).hit).toBe(true);
    expect(hitTestDrawing(ray, xy(2, 100).x, xy(2, 100).y, view).hit).toBe(false);

    const hline = createDrawing('horizontal-line', [anchor(10, 110)]);
    const hp = xy(50, 110);
    expect(hitTestDrawing(hline, hp.x, hp.y, view).hit).toBe(true);
    expect(hitTestDrawing(hline, hp.x, hp.y + 20, view).hit).toBe(false);

    const vline = createDrawing('vertical-line', [anchor(25, 110)]);
    const vp = xy(25, 150);
    expect(hitTestDrawing(vline, vp.x, vp.y, view).hit).toBe(true);
    expect(hitTestDrawing(vline, vp.x + 30, vp.y, view).hit).toBe(false);

    const rect = createDrawing('rectangle', [anchor(10, 100), anchor(30, 140)]);
    expect(hitTestDrawing(rect, xy(10, 120).x, xy(10, 120).y, view).hit).toBe(true);
    expect(hitTestDrawing(rect, xy(20, 120).x, xy(20, 120).y, view).hit).toBe(false);

    const fib = createDrawing('fib-retracement', [anchor(10, 100), anchor(30, 140)]);
    const level = xy(20, 100 + 40 * 0.618);
    expect(hitTestDrawing(fib, level.x, level.y, view).hit).toBe(true);
  });

  it('honors hidden drawings', () => {
    const hidden = createDrawing('horizontal-line', [anchor(10, 110)], { hidden: true });
    const hp = xy(50, 110);
    expect(hitTestDrawing(hidden, hp.x, hp.y, view).hit).toBe(false);
  });

  it('snaps anchors according to magnet strength', () => {
    const bar = bars[20]!;
    const candidate = { time: bar.time + 2000, price: bar.close + 0.05 };
    const off = snapAnchor(candidate, view, 'off');
    expect(off).toEqual(candidate);
    const weak = snapAnchor(candidate, view, 'weak');
    expect(weak.time).toBe(bar.time);
    expect([bar.open, bar.high, bar.low, bar.close]).toContain(weak.price);
    const far = snapAnchor({ time: bar.time + 30 * 60_000, price: bar.close + 50 }, view, 'strong');
    expect(far.time).toBe(bar.time + 30 * 60_000);
    expect(far.price).toBe(bar.close + 50);
    const strong = snapAnchor({ time: bar.time + 2 * 60_000 + 1000, price: bar.close + 0.1 }, view, 'strong');
    expect(strong.time).toBe(bars[22]!.time);
  });
});

describe('Drawing serialization and undo/redo', () => {
  it('round-trips all optional fields through JSON', () => {
    const original = createDrawing('text', [anchor(5, 99.5)], {
      style: { color: '#abcdef', lineWidth: 2, lineStyle: 'dashed', opacity: 0.6, fontSize: 16, text: 'Hello UTC' },
      symbol: 'BTCUSDT', locked: true, hidden: false, zIndex: 7,
    });
    const restored = parseDrawings(JSON.parse(JSON.stringify(serializeDrawings([original]))));
    expect(restored).toEqual([original]);
  });

  it('quarantines malformed records', () => {
    const input = [
      null,
      { id: 'bad', tool: 'unknown', anchors: [anchor(1, 2)], style: {} },
      { id: 'nan', tool: 'trendline', anchors: [{ time: Number.NaN, price: 2 }], style: {} },
      { id: 'ok', tool: 'horizontal-line', anchors: [anchor(1, 10)], style: { color: '#fff', lineWidth: 1, lineStyle: 'solid', opacity: 0.5 } },
    ];
    const parsed = parseDrawings(input);
    expect(parsed.length).toBe(1);
    expect(parsed[0]!.id).toBe('ok');
  });

  it('supports undo/redo, lock and hide', () => {
    const store = new DrawingStore();
    const a = createDrawing('trendline', [anchor(1, 10), anchor(10, 20)]);
    const b = createDrawing('horizontal-line', [anchor(5, 15)]);
    store.add(a);
    store.add(b);
    expect(store.all.length).toBe(2);
    expect(store.update(a.id, { locked: true })).toBe(true);
    expect(store.moveAnchor(a.id, 0, anchor(3, 12))).toBe(false);
    expect(store.remove(a.id)).toBe(false);
    expect(store.remove(b.id)).toBe(true);
    expect(store.all.length).toBe(1);
    store.undo(); // undo remove(b)
    expect(store.all.length).toBe(2);
    store.undo(); // undo lock(a)
    expect(store.all.length).toBe(2);
    expect(store.all.find((d) => d.id === a.id)?.locked).toBeUndefined();
    store.undo(); // undo add(b)
    expect(store.all.length).toBe(1);
    store.undo(); // undo add(a)
    expect(store.all.length).toBe(0);
    store.redo();
    expect(store.all.length).toBe(1);
    store.redo();
    expect(store.all.length).toBe(2);
  });
});