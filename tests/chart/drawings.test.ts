import { describe, expect, it } from 'vitest';
import {
  applyShiftConstraint, constrainAnchor, createDrawing, derivedAnchors, distanceToSegment,
  DrawingStore, drawingHandles, drawingPoints, DRAWING_TOOLS, FIB_EXTENSION_LEVELS,
  hitTestDrawing, infoLineLabel, parseDrawings, renderDrawing, renderDrawings,
  requiredAnchors, serializeDrawings, snapAnchor, type DrawingView,
} from '../../src/chart/drawings.js';
import { PriceMapper } from '../../src/chart/scales.js';
import { makeRect, TimeMapper } from '../../src/chart/viewport.js';
import { MockDrawContext } from './mock-canvas.js';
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


describe('Phase 2B drawing catalogue', () => {
  it('exposes a unique canonical tool list with correct anchor requirements', () => {
    expect(new Set(DRAWING_TOOLS).size).toBe(DRAWING_TOOLS.length);
    expect(DRAWING_TOOLS.length).toBe(23);
    for (const tool of ['horizontal-line', 'vertical-line', 'horizontal-ray', 'text', 'note']) {
      expect(requiredAnchors(tool)).toBe(1);
    }
    for (const tool of DRAWING_TOOLS) {
      if (requiredAnchors(tool) === 1) {
        expect(() => createDrawing(tool, [anchor(10, 100)])).not.toThrow();
      } else {
        expect(() => createDrawing(tool, [anchor(10, 100), anchor(30, 120)])).not.toThrow();
      }
    }
    expect(() => createDrawing('cursor', [anchor(10, 100)])).toThrow(/Unknown drawing tool/);
  });

  it('creates, renders, selects and hit-tests every catalogue tool', () => {
    const ctx = new MockDrawContext();
    for (const tool of DRAWING_TOOLS) {
      const anchors = requiredAnchors(tool) === 1
        ? [anchor(15, 100)]
        : [anchor(10, 100), anchor(30, 140)];
      const drawing = createDrawing(tool, anchors, { symbol: 'BTCUSDT' });
      expect(drawing.anchors.length).toBe(derivedAnchors(tool, anchors).length);
      const handles = drawingHandles(drawing, view);
      expect(handles.length).toBe(drawing.anchors.length);
      expect(hitTestDrawing(drawing, handles[0]!.x, handles[0]!.y, view).handleIndex).toBe(0);

      const before = ctx.ops;
      renderDrawing(ctx, drawing, view, { selected: true });
      expect(ctx.ops).toBeGreaterThan(before);
      const hiddenOps = ctx.ops;
      renderDrawing(ctx, { ...drawing, hidden: true }, view, { selected: true });
      expect(ctx.ops).toBe(hiddenOps);

      const restored = parseDrawings(JSON.parse(JSON.stringify(serializeDrawings([drawing]))));
      expect(restored[0]).toEqual(drawing);
    }
    const previewCtx = new MockDrawContext();
    renderDrawings(previewCtx, [], view, { preview: createDrawing('info-line', [anchor(5, 90), anchor(20, 110)]) });
    expect(previewCtx.ops).toBeGreaterThan(0);
    expect(previewCtx.texts.some((t) => t.includes('bars'))).toBe(true);
  });

  it('derives an editable third anchor for parallel channel and pitchfork', () => {
    const channel = createDrawing('parallel-channel', [anchor(10, 100), anchor(30, 120)]);
    expect(channel.anchors.length).toBe(3);
    expect(channel.anchors[2]!.price).not.toBe(channel.anchors[0]!.price);
    const pivot = bars[20]!.time;
    const fork = createDrawing('pitchfork', [anchor(20, 100), anchor(35, 120)]);
    expect(fork.anchors.length).toBe(3);
    expect(fork.anchors[2]!.time).toBeCloseTo(2 * pivot - bars[35]!.time);

    const mid = xy(20, channel.anchors[2]!.price + (channel.anchors[1]!.price - channel.anchors[0]!.price) * 0.5);
    expect(hitTestDrawing(channel, mid.x, mid.y, view).hit).toBe(true);
    const midFork = xy(27, 120);
    expect(hitTestDrawing(fork, midFork.x, midFork.y, view).hit).toBe(true);
  });

  it('hit-tests new tool geometry precisely', () => {
    const hray = createDrawing('horizontal-ray', [anchor(20, 110)]);
    expect(hitTestDrawing(hray, xy(80, 110).x, xy(80, 110).y, view).hit).toBe(true);
    expect(hitTestDrawing(hray, xy(5, 110).x, xy(5, 110).y, view).hit).toBe(false);

    const cross = createDrawing('crossline', [anchor(20, 110)]);
    expect(hitTestDrawing(cross, xy(80, 110).x, xy(80, 110).y, view).hit).toBe(true);
    expect(hitTestDrawing(cross, xy(20, 160).x, xy(20, 160).y, view).hit).toBe(true);
    expect(hitTestDrawing(cross, xy(60, 160).x, xy(60, 160).y, view).hit).toBe(false);

    const ellipse = createDrawing('ellipse', [anchor(10, 100), anchor(30, 140)]);
    const center = xy(20, 120);
    expect(hitTestDrawing(ellipse, center.x, center.y, view).hit).toBe(false);
    expect(hitTestDrawing(ellipse, xy(20, 140).x, xy(20, 140).y, view).hit).toBe(true);

    const triangle = createDrawing('triangle', [anchor(10, 100), anchor(30, 140)]);
    expect(hitTestDrawing(triangle, xy(20, 140).x, xy(20, 140).y, view).hit).toBe(true);
    expect(hitTestDrawing(triangle, xy(20, 120).x, xy(20, 120).y, view).hit).toBe(false);

    const note = createDrawing('note', [anchor(10, 100)], { style: { text: 'Check level' } });
    const notePoint = xy(10, 95);
    expect(hitTestDrawing(note, notePoint.x, notePoint.y, view).hit).toBe(true);

    const arrow = createDrawing('arrow', [anchor(10, 100), anchor(30, 140)]);
    const mid = xy(20, 120);
    expect(hitTestDrawing(arrow, mid.x, mid.y, view).hit).toBe(true);

    const ext = createDrawing('fib-extension', [anchor(10, 100), anchor(30, 140)]);
    const extLevel = xy(70, 100 + 40 * FIB_EXTENSION_LEVELS[5]!);
    expect(hitTestDrawing(ext, extLevel.x, extLevel.y, view).hit).toBe(true);

    const info = createDrawing('info-line', [anchor(10, 100), anchor(30, 140)]);
    expect(infoLineLabel(info, view)).toContain('bars');
    expect(infoLineLabel({ ...info, style: { ...info.style, text: 'Custom' } }, view)).toBe('Custom');
    expect(hitTestDrawing(info, xy(70, 100).x, xy(70, 100).y, view).hit).toBe(true);

    const range = createDrawing('price-range', [anchor(10, 100), anchor(30, 140)]);
    expect(hitTestDrawing(range, xy(70, 100).x, xy(70, 100).y, view).hit).toBe(true);
    expect(hitTestDrawing(range, xy(70, 140).x, xy(70, 140).y, view).hit).toBe(true);
    expect(hitTestDrawing(range, xy(70, 120).x, xy(70, 120).y, view).hit).toBe(false);

    const regression = createDrawing('regression-trend', [anchor(10, 100), anchor(40, 140)]);
    expect(drawingPoints(regression, view).length).toBe(2);
    expect(hitTestDrawing(regression, xy(25, bars[25]!.close).x, xy(25, bars[25]!.close).y, view).hit).toBe(true);
  });

  it('applies Shift constraints and magnet modes to drawing anchors', () => {
    const origin = anchor(20, 100);
    const target = anchor(30, 128);
    const square = applyShiftConstraint(target, origin, 'rectangle', view);
    const a = xy(20, 100);
    const constrained = { x: timeMapper.xOfTime(square.time), y: priceMapper.map(square.price) };
    expect(Math.abs(Math.abs(constrained.x - a.x) - Math.abs(constrained.y - a.y))).toBeLessThan(0.5);

    const diag = applyShiftConstraint(target, origin, 'trendline', view);
    const d = { x: timeMapper.xOfTime(diag.time), y: priceMapper.map(diag.price) };
    expect(Math.abs(Math.abs(d.x - a.x) - Math.abs(d.y - a.y))).toBeLessThan(0.5);

    const unaffected = applyShiftConstraint(target, origin, 'horizontal-line', view);
    expect(unaffected).toEqual(target);

    const bar = bars[20]!;
    const combined = constrainAnchor(
      { time: bar.time + 1000, price: bar.close + 0.02 }, origin, 'trendline', true, 'strong', view,
    );
    expect(combined.time).toBe(bar.time);
    expect(snapAnchor({ time: bar.time + 1000, price: bar.close + 0.02 }, view, 'off').time).toBe(bar.time + 1000);
    expect(snapAnchor({ time: bar.time + 1000, price: bar.close + 0.02 }, view, 'weak').time).toBe(bar.time);
  });

  it('supports store-aware editing, flags, z-order, cloning and undo/redo', () => {
    const store = new DrawingStore();
    const changes: number[] = [];
    store.onChange((drawings) => changes.push(drawings.length));
    const a = createDrawing('trendline', [anchor(10, 100), anchor(30, 120)], { zIndex: 0 });
    const b = createDrawing('note', [anchor(15, 90)], { zIndex: 1 });
    store.add(a);
    store.add(b);

    expect(store.mutateDrawing(a.id, { style: { color: '#ff0000', text: 'Level' }, anchors: [anchor(11, 101), anchor(31, 121)] })).toBe(true);
    expect(store.all[0]!.style.color).toBe('#ff0000');
    expect(store.all[0]!.anchors[0]).toEqual(anchor(11, 101));
    expect(store.mutateDrawing(a.id, { anchors: [{ time: Number.NaN, price: 1 }] })).toBe(false);

    expect(store.toggleLock(a.id)).toBe(true);
    expect(store.toggleHidden(a.id)).toBe(true);
    expect(store.mutateDrawing(a.id, { style: { color: '#00ff00' } })).toBe(false);
    expect(store.removeDrawing(a.id)).toBe(false);
    expect(store.toggleLock(a.id)).toBe(true);
    expect(store.removeDrawing(a.id)).toBe(true);
    expect(store.all.length).toBe(1);
    store.undo(); // undo delete
    expect(store.all.length).toBe(2);
    store.undo(); // undo unlock (relocks)
    expect(store.all[0]!.locked).toBe(true);

    expect(store.reorder(b.id, 'back')).toBe(true);
    expect(store.all.find((d) => d.id === b.id)?.zIndex).toBe(0);
    expect(store.reorder(b.id, 'front')).toBe(true);
    expect(store.all.find((d) => d.id === b.id)?.zIndex).toBe(1);
    expect(store.reorder(b.id, 'forward')).toBe(false);

    const clone = store.cloneDrawing(b.id, { time: 60_000, price: 1 });
    expect(clone).not.toBeNull();
    expect(clone!.id).not.toBe(b.id);
    expect(clone!.anchors[0]).toEqual({ time: b.anchors[0]!.time + 60_000, price: b.anchors[0]!.price + 1 });
    expect(store.all.length).toBe(3);
    store.undo(); // undo clone
    expect(store.all.length).toBe(2);
    store.redo();
    expect(store.all.length).toBe(3);
    expect(changes.length).toBeGreaterThan(5);
  });

  it('rejects content edits on locked drawings even when a properties patch includes flags', () => {
    const store = new DrawingStore();
    const locked = createDrawing('trendline', [anchor(10, 100), anchor(30, 120)], { locked: true });
    store.add(locked);
    const rejected = store.mutateDrawing(locked.id, {
      locked: false, hidden: true, symbol: 'ETHUSDT',
      style: { color: '#00ff00', text: 'Bypass' },
      anchors: [anchor(11, 101), anchor(31, 121)],
    });
    expect(rejected).toBe(false);
    expect(store.all[0]).toEqual(locked);
    expect(store.mutateDrawing(locked.id, { hidden: true, zIndex: 5 })).toBe(true);
    expect(store.all[0]!.hidden).toBe(true);
    expect(store.all[0]!.zIndex).toBe(5);
    expect(store.all[0]!.locked).toBe(true);
    expect(store.mutateDrawing(locked.id, { locked: false })).toBe(true);
    expect(store.all[0]!.locked).toBe(false);
    expect(store.mutateDrawing(locked.id, {
      locked: true, style: { color: '#00ff00' }, anchors: [anchor(11, 101), anchor(31, 121)],
    })).toBe(true);
    expect(store.all[0]!.style.color).toBe('#00ff00');
    expect(store.all[0]!.anchors[0]).toEqual(anchor(11, 101));
  });
});
