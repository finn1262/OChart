import { describe, expect, it } from 'vitest';
import {
  DEFAULT_SPLIT, MAX_SPLIT, MIN_SPLIT, SPLITTER_THICKNESS,
  clampSplit, computePaneRects, paneCount, splitFromPointer, splitterAxes, splitterRects,
} from '../../src/ui/layout.js';

describe('layout grid math', () => {
  it('reports pane counts and splitter axes for each layout', () => {
    expect(paneCount('1')).toBe(1);
    expect(paneCount('2-v')).toBe(2);
    expect(paneCount('2-h')).toBe(2);
    expect(paneCount('2x2')).toBe(4);
    expect(splitterAxes('1')).toEqual([]);
    expect(splitterAxes('2-v')).toEqual(['x']);
    expect(splitterAxes('2-h')).toEqual(['y']);
    expect(splitterAxes('2x2')).toEqual(['x', 'y']);
  });

  it('clamps split ratios and handles non-finite input', () => {
    expect(clampSplit(0)).toBe(MIN_SPLIT);
    expect(clampSplit(1)).toBe(MAX_SPLIT);
    expect(clampSplit(0.42)).toBe(0.42);
    expect(clampSplit(Number.NaN)).toBe(0.5);
    expect(clampSplit(Number.POSITIVE_INFINITY)).toBe(0.5);
  });

  it('converts pointer offsets into clamped ratios', () => {
    expect(splitFromPointer(500, 1000)).toBeCloseTo(0.5, 5);
    expect(splitFromPointer(-100, 1000)).toBe(MIN_SPLIT);
    expect(splitFromPointer(2000, 1000)).toBe(MAX_SPLIT);
    expect(splitFromPointer(10, 0)).toBe(0.5);
  });

  it('tiles single, vertical, horizontal and 2x2 layouts without gaps or overlap', () => {
    const width = 1000;
    const height = 800;
    const split = { x: 0.4, y: 0.6 };
    for (const kind of ['1', '2-v', '2-h', '2x2'] as const) {
      const rects = computePaneRects(width, height, kind, split);
      expect(rects).toHaveLength(paneCount(kind));
      for (const rect of rects) {
        expect(rect.width).toBeGreaterThan(0);
        expect(rect.height).toBeGreaterThan(0);
        expect(rect.x).toBeGreaterThanOrEqual(0);
        expect(rect.y).toBeGreaterThanOrEqual(0);
        expect(rect.x + rect.width).toBeLessThanOrEqual(width);
        expect(rect.y + rect.height).toBeLessThanOrEqual(height);
      }
      const totalArea = rects.reduce((sum, rect) => sum + rect.width * rect.height, 0);
      const splitters = splitterRects(width, height, kind, split);
      const splitterArea = splitters.reduce((sum, box) => sum + box.width * box.height, 0)
        - (splitters.length > 1 ? SPLITTER_THICKNESS * SPLITTER_THICKNESS : 0);
      expect(totalArea + splitterArea).toBe(width * height);
    }
  });

  it('positions splitters flush against adjacent panes', () => {
    const boxes = splitterRects(1000, 800, '2x2', { x: 0.5, y: 0.5 });
    const rects = computePaneRects(1000, 800, '2x2', { x: 0.5, y: 0.5 });
    expect(boxes).toHaveLength(2);
    expect(rects[1]?.x).toBe((boxes[0]?.x ?? 0) + SPLITTER_THICKNESS);
    expect(rects[2]?.y).toBe((boxes[1]?.y ?? 0) + SPLITTER_THICKNESS);
  });

  it('clamps degenerate split ratios consistently in panes and splitters', () => {
    for (const degenerate of [-3, 4, Number.NaN, Number.POSITIVE_INFINITY]) {
      const split = { x: degenerate, y: degenerate };
      const boxes = splitterRects(1000, 800, '2x2', split);
      const rects = computePaneRects(1000, 800, '2x2', split);
      expect(boxes[0]?.x + SPLITTER_THICKNESS).toBe(rects[1]?.x);
      expect(boxes[1]?.y + SPLITTER_THICKNESS).toBe(rects[2]?.y);
      expect(boxes[0]?.x + SPLITTER_THICKNESS).toBeGreaterThanOrEqual(150);
      expect(boxes[0]?.x + SPLITTER_THICKNESS).toBeLessThanOrEqual(851);
    }
  });

  it('gives the maximized pane the full area and hides other panes', () => {
    const rects = computePaneRects(900, 600, '2x2', DEFAULT_SPLIT, 2);
    expect(rects[2]).toEqual({ x: 0, y: 0, width: 900, height: 600 });
    expect(rects[0]).toEqual({ x: 0, y: 0, width: 0, height: 0 });
    expect(computePaneRects(900, 600, '2x2', DEFAULT_SPLIT, 99)[2]?.width).toBeGreaterThan(0);
  });

  it('handles degenerate dimensions safely', () => {
    expect(computePaneRects(0, -5, '2x2')[0]).toEqual({ x: 0, y: 0, width: 0, height: 0 });
    expect(computePaneRects(Number.NaN, 500, '2-v')[0]?.height).toBe(500);
  });
});
