import type { Bar, Drawing, DrawingAnchor, DrawingStyle } from '../shared/types.js';
import type { Unsubscribe } from '../shared/contracts.js';
import type { DrawContext } from './canvas.js';
import type { Rect } from './scales.js';
import type { PriceMapper } from './scales.js';
import type { TimeMapper } from './viewport.js';
import { nearestBarIndex } from './viewport.js';

/**
 * Canonical drawing tool catalogue shared by the engine, rail and shortcuts.
 * 'cursor' is a rail selection mode (mapped to null) and is deliberately not a drawing tool.
 */
export const DRAWING_TOOLS = [
  'trendline', 'ray', 'horizontal-line', 'vertical-line', 'rectangle',
  'fib-retracement', 'text', 'measure', 'brush', 'long-position', 'short-position',
  'horizontal-ray', 'crossline', 'parallel-channel', 'regression-trend',
  'info-line', 'arrow', 'ellipse', 'triangle', 'note', 'price-range',
  'pitchfork', 'fib-extension',
] as const;

export type DrawingTool = (typeof DRAWING_TOOLS)[number];
export type MagnetMode = 'off' | 'weak' | 'strong';
export type ZOrderDirection = 'front' | 'back' | 'forward' | 'backward';

export const FIB_LEVELS = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1] as const;
export const FIB_EXTENSION_LEVELS = [-0.618, 0, 0.382, 1, 1.382, 1.618, 2.618] as const;

export const DEFAULT_DRAWING_STYLE: DrawingStyle = {
  color: '#2962ff',
  lineWidth: 1.5,
  lineStyle: 'solid',
  opacity: 1,
};

/** Coordinate mapping used for drawing geometry, hit-testing and rendering. */
export interface DrawingView {
  readonly timeMapper: TimeMapper;
  readonly priceMapper: PriceMapper;
  readonly bounds: Rect;
  readonly bars: readonly Bar[];
}

export interface DrawingHit {
  readonly hit: boolean;
  readonly handleIndex?: number;
}

export interface DrawingHandle {
  readonly index: number;
  readonly x: number;
  readonly y: number;
}

export interface Point {
  readonly x: number;
  readonly y: number;
}

/** Store-aware mutation patch; all fields are optional and validated before commit. */
export interface DrawingPatch {
  readonly anchors?: readonly DrawingAnchor[];
  readonly style?: Partial<DrawingStyle>;
  readonly locked?: boolean;
  readonly hidden?: boolean;
  readonly zIndex?: number;
  readonly symbol?: string;
}

let nextDrawingId = 1;

function isDrawingTool(value: string): value is DrawingTool {
  return (DRAWING_TOOLS as readonly string[]).includes(value);
}

const SINGLE_ANCHOR_TOOLS = new Set<string>([
  'horizontal-line', 'vertical-line', 'horizontal-ray', 'text', 'note',
]);

/** Number of pointer anchors a newly created tool requires before it can be committed. */
export function requiredAnchors(tool: string): number {
  if (SINGLE_ANCHOR_TOOLS.has(tool)) return 1;
  return 2;
}

/** Default style for a tool, including tool-specific colors and labels. */
export function defaultStyleFor(tool: string): DrawingStyle {
  switch (tool) {
    case 'long-position':
    case 'price-range':
      return { ...DEFAULT_DRAWING_STYLE, color: '#26a69a', opacity: 0.25 };
    case 'short-position':
      return { ...DEFAULT_DRAWING_STYLE, color: '#ef5350', opacity: 0.25 };
    case 'measure':
      return { ...DEFAULT_DRAWING_STYLE, color: '#f0b90b', lineStyle: 'dashed' };
    case 'fib-retracement':
    case 'fib-extension':
    case 'ellipse':
      return { ...DEFAULT_DRAWING_STYLE, color: '#ab47bc' };
    case 'text':
      return { ...DEFAULT_DRAWING_STYLE, color: '#d1d4dc', fontSize: 13, text: 'Text' };
    case 'note':
      return { ...DEFAULT_DRAWING_STYLE, color: '#f0b90b', fontSize: 12, text: 'Note' };
    case 'crossline':
    case 'pitchfork':
      return { ...DEFAULT_DRAWING_STYLE, color: '#29b6f6' };
    case 'parallel-channel':
      return { ...DEFAULT_DRAWING_STYLE, color: '#42a5f5' };
    case 'regression-trend':
      return { ...DEFAULT_DRAWING_STYLE, color: '#66bb6a' };
    case 'info-line':
      return { ...DEFAULT_DRAWING_STYLE, color: '#90a4ae' };
    case 'arrow':
      return { ...DEFAULT_DRAWING_STYLE, color: '#ffb300' };
    case 'triangle':
      return { ...DEFAULT_DRAWING_STYLE, color: '#7e57c2' };
    default:
      return { ...DEFAULT_DRAWING_STYLE };
  }
}

/**
 * Some multi-handle tools are drawn from two pointer anchors and derive a third editable
 * handle at creation time. Kept in data space so all anchors remain symbol/timeframe stable.
 */
export function derivedAnchors(
  tool: string,
  anchors: readonly DrawingAnchor[],
): DrawingAnchor[] {
  const base = anchors.map((a) => ({ time: a.time, price: a.price }));
  const a = base[0];
  const b = base[1];
  if (base.length >= 3 || !a || !b) return base;
  if (tool === 'parallel-channel') {
    const delta = b.price - a.price;
    const offset = Math.abs(delta) > 1e-9 ? delta * 0.25 : Math.max(1e-9, Math.abs(a.price) * 0.01);
    return [...base, { time: a.time, price: a.price + offset }];
  }
  if (tool === 'pitchfork') {
    return [...base, { time: 2 * a.time - b.time, price: b.price }];
  }
  return base;
}

/** Creates a fresh drawing with validated data-space anchors. */
export function createDrawing(
  tool: string,
  anchors: readonly DrawingAnchor[],
  options: {
    readonly style?: Partial<DrawingStyle>;
    readonly symbol?: string;
    readonly locked?: boolean;
    readonly hidden?: boolean;
    readonly zIndex?: number;
  } = {},
): Drawing {
  if (!isDrawingTool(tool)) throw new Error(`Unknown drawing tool: ${tool}`);
  if (anchors.length === 0 || anchors.some((a) => !Number.isFinite(a.time) || !Number.isFinite(a.price))) {
    throw new Error('Drawing requires finite data-space anchors');
  }
  const base = defaultStyleFor(tool);
  const style: DrawingStyle = {
    ...base,
    ...options.style,
    ...(options.style?.text !== undefined ? { text: options.style.text } : {}),
    ...(options.style?.fontSize !== undefined ? { fontSize: options.style.fontSize } : {}),
  };
  return {
    id: `d-${Date.now().toString(36)}-${nextDrawingId++}`,
    tool,
    anchors: derivedAnchors(tool, anchors),
    style,
    ...(options.symbol !== undefined ? { symbol: options.symbol } : {}),
    ...(options.locked !== undefined ? { locked: options.locked } : {}),
    ...(options.hidden !== undefined ? { hidden: options.hidden } : {}),
    ...(options.zIndex !== undefined ? { zIndex: options.zIndex } : {}),
  };
}

/** Euclidean distance from a point to a finite line segment. */
export function distanceToSegment(px: number, py: number, ax: number, ay: number, bx: number, by: number): number {
  const dx = bx - ax;
  const dy = by - ay;
  const lenSq = dx * dx + dy * dy;
  if (lenSq === 0) return Math.hypot(px - ax, py - ay);
  const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / lenSq));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

function pointOf(anchor: DrawingAnchor, view: DrawingView): Point {
  return { x: view.timeMapper.xOfTime(anchor.time), y: view.priceMapper.map(anchor.price) };
}

function timeAtX(x: number, view: DrawingView): number {
  const { timeMapper, bars } = view;
  // Without bars there is no time axis; use wall-clock time so shifted pointers never
  // produce a zero/epoch anchor (matches the controller's pre-history fallback).
  if (bars.length === 0) return Date.now();
  const fractional = timeMapper.indexAtX(x);
  const i0 = Math.max(0, Math.min(bars.length - 1, Math.floor(fractional)));
  const i1 = Math.max(0, Math.min(bars.length - 1, i0 + 1));
  const b0 = bars[i0];
  const b1 = bars[i1];
  if (!b0) return Date.now();
  if (!b1 || i0 === i1) return b0.time;
  const t = Math.max(0, Math.min(1, fractional - i0));
  return b0.time + (b1.time - b0.time) * t;
}

function unmapPoint(point: Point, view: DrawingView): DrawingAnchor {
  return { time: timeAtX(point.x, view), price: view.priceMapper.unmap(point.y) };
}

/** Projects a drawing's anchors into canvas pixel coordinates. */
export function drawingPoints(drawing: Drawing, view: DrawingView): readonly Point[] {
  return drawing.anchors.map((a) => pointOf(a, view));
}

/** Anchor handle positions for a selected drawing. */
export function drawingHandles(drawing: Drawing, view: DrawingView): readonly DrawingHandle[] {
  return drawingPoints(drawing, view).map((p, index) => ({ index, x: p.x, y: p.y }));
}

/** Snaps a cursor anchor to nearby bar time and OHLC prices according to magnet strength. */
export function snapAnchor(
  anchor: DrawingAnchor,
  view: DrawingView,
  magnet: MagnetMode,
): DrawingAnchor {
  if (magnet === 'off' || view.bars.length === 0) {
    return { time: anchor.time, price: anchor.price };
  }
  const threshold = magnet === 'strong' ? 30 : 12;
  const index = nearestBarIndex(view.bars, anchor.time);
  const bar = view.bars[index];
  if (!bar) return { time: anchor.time, price: anchor.price };
  const cursorX = view.timeMapper.xOfTime(anchor.time);
  const barX = view.timeMapper.xOfIndex(index);
  const cursorY = view.priceMapper.map(anchor.price);
  let snappedTime = anchor.time;
  let snappedPrice = anchor.price;
  if (Math.abs(barX - cursorX) <= threshold) snappedTime = bar.time;
  const candidates = [bar.open, bar.high, bar.low, bar.close];
  let bestPrice = anchor.price;
  let bestDist = Infinity;
  for (const candidate of candidates) {
    const dist = Math.abs(view.priceMapper.map(candidate) - cursorY);
    if (dist < bestDist) {
      bestDist = dist;
      bestPrice = candidate;
    }
  }
  if (bestDist <= threshold) snappedPrice = bestPrice;
  return { time: snappedTime, price: snappedPrice };
}

const SQUARE_TOOLS = new Set<string>(['rectangle', 'ellipse', 'triangle']);

/**
 * Shift constraint in pixel space: shapes become square, segments snap to 45-degree
 * increments. Data-space anchors are returned so coordinates stay symbol-relative.
 */
export function applyShiftConstraint(
  anchor: DrawingAnchor,
  origin: DrawingAnchor,
  tool: string,
  view: DrawingView,
): DrawingAnchor {
  if (SINGLE_ANCHOR_TOOLS.has(tool) || view.bars.length === 0) {
    return { time: anchor.time, price: anchor.price };
  }
  const a = pointOf(origin, view);
  const p = pointOf(anchor, view);
  const dx = p.x - a.x;
  const dy = p.y - a.y;
  const distance = Math.hypot(dx, dy);
  if (!Number.isFinite(distance) || distance < 1e-6) return { time: anchor.time, price: anchor.price };
  let target: Point;
  if (SQUARE_TOOLS.has(tool)) {
    const side = Math.max(Math.abs(dx), Math.abs(dy));
    target = { x: a.x + Math.sign(dx || 1) * side, y: a.y + Math.sign(dy || 1) * side };
  } else {
    const snappedAngle = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
    target = { x: a.x + Math.cos(snappedAngle) * distance, y: a.y + Math.sin(snappedAngle) * distance };
  }
  const result = unmapPoint(target, view);
  return {
    time: Number.isFinite(result.time) ? result.time : anchor.time,
    price: Number.isFinite(result.price) ? result.price : anchor.price,
  };
}

/**
 * Ctrl/Meta snap: snaps only the price to the nearest OHLC value of the bar under the
 * cursor (or nearest to the anchor time when x is omitted), independent of magnet mode.
 */
export function snapAnchorToBarOhlc(
  anchor: DrawingAnchor,
  view: DrawingView,
  x?: number,
): DrawingAnchor {
  if (view.bars.length === 0 || !Number.isFinite(anchor.price)) return anchor;
  const index = x === undefined
    ? nearestBarIndex(view.bars, anchor.time)
    : view.timeMapper.barAtX(x).index;
  const bar = view.bars[index];
  if (!bar) return anchor;
  const cursorY = view.priceMapper.map(anchor.price);
  let bestPrice = anchor.price;
  let bestDist = Infinity;
  for (const candidate of [bar.open, bar.high, bar.low, bar.close]) {
    const dist = Math.abs(view.priceMapper.map(candidate) - cursorY);
    if (dist < bestDist) {
      bestDist = dist;
      bestPrice = candidate;
    }
  }
  return { time: anchor.time, price: bestPrice };
}

/** Combined magnet + Shift constraint used when creating or dragging anchors. */
export function constrainAnchor(
  anchor: DrawingAnchor,
  origin: DrawingAnchor | null,
  tool: string,
  shift: boolean,
  magnet: MagnetMode,
  view: DrawingView,
): DrawingAnchor {
  const snapped = snapAnchor(anchor, view, magnet);
  return shift && origin !== null && !SINGLE_ANCHOR_TOOLS.has(tool)
    ? applyShiftConstraint(snapped, origin, tool, view)
    : snapped;
}

function nearSegment(px: number, py: number, a: Point, b: Point, tolerance: number): boolean {
  return distanceToSegment(px, py, a.x, a.y, b.x, b.y) <= tolerance;
}

/** Liang-Barsky clip of the line through a->b to the drawing bounds. */
function clipLine(a: Point, b: Point, bounds: Rect, rayOnly = false): [Point, Point] | null {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  if (!Number.isFinite(dx) || !Number.isFinite(dy) || (dx === 0 && dy === 0)) return null;
  let t0 = rayOnly ? 0 : -Infinity;
  let t1 = Infinity;
  const edges: readonly [number, number][] = [
    [-dx, a.x - bounds.left], [dx, bounds.right - a.x],
    [-dy, a.y - bounds.top], [dy, bounds.bottom - a.y],
  ];
  for (const [p, q] of edges) {
    if (p === 0) {
      if (q < 0) return null;
    } else {
      const r = q / p;
      if (p < 0) {
        if (r > t1) return null;
        t0 = Math.max(t0, r);
      } else {
        if (r < t0) return null;
        t1 = Math.min(t1, r);
      }
    }
  }
  if (!Number.isFinite(t0) || !Number.isFinite(t1) || t0 > t1) return null;
  return [
    { x: a.x + t0 * dx, y: a.y + t0 * dy },
    { x: a.x + t1 * dx, y: a.y + t1 * dy },
  ];
}

function trianglePoints(a: Point, b: Point): [Point, Point, Point] {
  const x0 = Math.min(a.x, b.x);
  const x1 = Math.max(a.x, b.x);
  const y0 = Math.min(a.y, b.y);
  const y1 = Math.max(a.y, b.y);
  return [{ x: (x0 + x1) / 2, y: y0 }, { x: x0, y: y1 }, { x: x1, y: y1 }];
}

/** Least-squares close-price regression line over the bar range spanned by two anchors. */
function regressionSegment(drawing: Drawing, view: DrawingView): [Point, Point] | null {
  const first = drawing.anchors[0];
  const second = drawing.anchors[1];
  if (!first || !second) return null;
  const tMin = Math.min(first.time, second.time);
  const tMax = Math.max(first.time, second.time);
  const samples: Point[] = [];
  for (const bar of view.bars) {
    if (bar.time < tMin || bar.time > tMax) continue;
    samples.push({ x: view.timeMapper.xOfTime(bar.time), y: view.priceMapper.map(bar.close) });
  }
  if (samples.length < 2) return null;
  const n = samples.length;
  let sumX = 0;
  let sumY = 0;
  let sumXX = 0;
  let sumXY = 0;
  for (const p of samples) {
    sumX += p.x;
    sumY += p.y;
    sumXX += p.x * p.x;
    sumXY += p.x * p.y;
  }
  const denom = n * sumXX - sumX * sumX;
  const slope = Math.abs(denom) > 1e-9 ? (n * sumXY - sumX * sumY) / denom : 0;
  const intercept = (sumY - slope * sumX) / n;
  const { left, right } = view.bounds;
  return [
    { x: left, y: intercept + slope * left },
    { x: right, y: intercept + slope * right },
  ];
}

function formatDelta(value: number, digits = 2): string {
  const abs = Math.abs(value);
  const decimals = abs > 0 && abs < 1 ? Math.min(8, Math.max(digits, Math.ceil(-Math.log10(abs)) + 1)) : digits;
  return `${value >= 0 ? '+' : ''}${value.toFixed(decimals)}`;
}

/** Auto-generated label for measure, info-line and price-range drawings. */
export function infoLineLabel(drawing: Drawing, view: DrawingView): string {
  if (drawing.style.text !== undefined && drawing.style.text.length > 0) return drawing.style.text;
  const a = drawing.anchors[0];
  const b = drawing.anchors[1];
  if (!a || !b) return '';
  const delta = b.price - a.price;
  const pct = a.price !== 0 ? (delta / a.price) * 100 : 0;
  const barsBetween = view.bars.filter((bar) => bar.time >= a.time && bar.time <= b.time).length;
  if (drawing.tool === 'measure') return `${formatDelta(delta)} (${formatDelta(pct, 1)}%)`;
  return `${barsBetween} bars · ${formatDelta(delta)} (${formatDelta(pct, 1)}%)`;
}

function labelBox(text: string, x: number, y: number, fontSize: number, view: DrawingView): { x: number; y: number; width: number; height: number } {
  const lines = text.split('\n');
  const width = Math.max(24, ...lines.map((line) => line.length * fontSize * 0.62 + 8));
  const height = Math.max(fontSize + 4, lines.length * (fontSize + 3) + 4);
  const { left, right, top, bottom } = view.bounds;
  return {
    x: Math.max(left, Math.min(x, right - width)),
    y: Math.max(top, Math.min(y, bottom - height)),
    width: Math.min(width, right - left),
    height: Math.min(height, bottom - top),
  };
}

/** Hit-tests a drawing in pixel space; handle hits take precedence over geometry. */
export function hitTestDrawing(
  drawing: Drawing,
  x: number,
  y: number,
  view: DrawingView,
  tolerance = 5,
): DrawingHit {
  if (drawing.hidden === true) return { hit: false };
  const points = drawingPoints(drawing, view);
  const handleRadius = tolerance + 3;
  for (let i = 0; i < points.length; i++) {
    const p = points[i];
    if (p && Math.hypot(x - p.x, y - p.y) <= handleRadius) {
      return { hit: true, handleIndex: i };
    }
  }
  const first = points[0];
  const second = points[1];
  const third = points[2];
  if (!first) return { hit: false };
  const { left, right, top, bottom } = view.bounds;
  const withinBounds = x >= left && x <= right && y >= top && y <= bottom;
  if (!withinBounds) return { hit: false };

  switch (drawing.tool) {
    case 'horizontal-line':
    case 'horizontal-ray': {
      const hit = Math.abs(y - first.y) <= tolerance && (drawing.tool === 'horizontal-line' || x >= first.x - tolerance);
      return { hit };
    }
    case 'vertical-line':
      return { hit: Math.abs(x - first.x) <= tolerance };
    case 'crossline':
      return { hit: Math.abs(y - first.y) <= tolerance || Math.abs(x - first.x) <= tolerance };
    case 'text': {
      const text = drawing.style.text ?? '';
      const fontSize = drawing.style.fontSize ?? 13;
      const box = labelBox(text, first.x, first.y - fontSize, fontSize, view);
      return { hit: x >= box.x && x <= box.x + box.width && y >= box.y && y <= box.y + box.height };
    }
    case 'note': {
      const text = drawing.style.text ?? 'Note';
      const fontSize = drawing.style.fontSize ?? 12;
      const box = labelBox(text, first.x, first.y, fontSize, view);
      return { hit: x >= box.x && x <= box.x + box.width && y >= box.y && y <= box.y + box.height };
    }
    case 'trendline':
    case 'arrow':
    case 'measure': {
      if (!second) return { hit: false };
      if (nearSegment(x, y, first, second, tolerance)) return { hit: true };
      if (drawing.tool === 'arrow' && Math.hypot(x - second.x, y - second.y) <= tolerance + 10) return { hit: true };
      return { hit: false };
    }
    case 'ray': {
      if (!second) return { hit: false };
      const clip = clipLine(first, second, view.bounds, true);
      return { hit: clip !== null && nearSegment(x, y, clip[0], clip[1], tolerance) };
    }
    case 'rectangle': {
      if (!second) return { hit: false };
      const x0 = Math.min(first.x, second.x);
      const x1 = Math.max(first.x, second.x);
      const y0 = Math.min(first.y, second.y);
      const y1 = Math.max(first.y, second.y);
      return {
        hit: x >= x0 - tolerance && x <= x1 + tolerance && y >= y0 - tolerance && y <= y1 + tolerance
          && (Math.abs(x - x0) <= tolerance || Math.abs(x - x1) <= tolerance
            || Math.abs(y - y0) <= tolerance || Math.abs(y - y1) <= tolerance),
      };
    }
    case 'ellipse': {
      if (!second) return { hit: false };
      const x0 = Math.min(first.x, second.x);
      const x1 = Math.max(first.x, second.x);
      const y0 = Math.min(first.y, second.y);
      const y1 = Math.max(first.y, second.y);
      const rx = Math.max(1, (x1 - x0) / 2);
      const ry = Math.max(1, (y1 - y0) / 2);
      const cx = (x0 + x1) / 2;
      const cy = (y0 + y1) / 2;
      const r = Math.hypot((x - cx) / rx, (y - cy) / ry);
      return { hit: Math.abs(r - 1) * Math.min(rx, ry) <= tolerance };
    }
    case 'triangle': {
      if (!second) return { hit: false };
      const [apex, baseLeft, baseRight] = trianglePoints(first, second);
      return {
        hit: nearSegment(x, y, apex, baseLeft, tolerance)
          || nearSegment(x, y, baseLeft, baseRight, tolerance)
          || nearSegment(x, y, baseRight, apex, tolerance),
      };
    }
    case 'fib-retracement':
    case 'fib-extension': {
      if (!second) return { hit: false };
      const levels = drawing.tool === 'fib-retracement' ? FIB_LEVELS : FIB_EXTENSION_LEVELS;
      const x0 = drawing.tool === 'fib-retracement' ? Math.min(first.x, second.x) : left;
      const x1 = drawing.tool === 'fib-retracement' ? Math.max(first.x, second.x) : right;
      if (x < x0 - tolerance || x > x1 + tolerance) return { hit: false };
      for (const level of levels) {
        const ly = first.y + (second.y - first.y) * level;
        if (Math.abs(y - ly) <= tolerance) return { hit: true };
      }
      return { hit: nearSegment(x, y, first, second, tolerance) };
    }
    case 'parallel-channel': {
      if (!second || !third) return { hit: false };
      const upper = clipLine(first, second, view.bounds);
      const lower = clipLine(third, { x: third.x + second.x - first.x, y: third.y + second.y - first.y }, view.bounds);
      return {
        hit: (upper !== null && nearSegment(x, y, upper[0], upper[1], tolerance))
          || (lower !== null && nearSegment(x, y, lower[0], lower[1], tolerance))
          || nearSegment(x, y, first, third, tolerance),
      };
    }
    case 'regression-trend': {
      if (!second) return { hit: false };
      const line = regressionSegment(drawing, view) ?? [first, second];
      return { hit: nearSegment(x, y, line[0], line[1], tolerance) };
    }
    case 'info-line': {
      const box = labelBox(infoLineLabel(drawing, view), first.x + 6, first.y - 18, 11, view);
      return {
        hit: Math.abs(y - first.y) <= tolerance
          || (x >= box.x && x <= box.x + box.width && y >= box.y && y <= box.y + box.height),
      };
    }
    case 'price-range': {
      if (!second) return { hit: false };
      const y0 = Math.min(first.y, second.y);
      const y1 = Math.max(first.y, second.y);
      return { hit: Math.abs(y - y0) <= tolerance || Math.abs(y - y1) <= tolerance };
    }
    case 'pitchfork': {
      if (!second || !third) return { hit: false };
      const mid = { x: (second.x + third.x) / 2, y: (second.y + third.y) / 2 };
      const lines = [clipLine(first, second, view.bounds, true), clipLine(first, third, view.bounds, true), clipLine(first, mid, view.bounds, true)];
      return {
        hit: lines.some((clip) => clip !== null && nearSegment(x, y, clip[0], clip[1], tolerance))
          || nearSegment(x, y, second, third, tolerance),
      };
    }
    case 'brush': {
      for (let i = 1; i < points.length; i++) {
        const a = points[i - 1];
        const b = points[i];
        if (a && b && nearSegment(x, y, a, b, tolerance)) return { hit: true };
      }
      return { hit: false };
    }
    case 'long-position':
    case 'short-position': {
      if (!second) return { hit: false };
      const y0 = Math.min(first.y, second.y);
      const y1 = Math.max(first.y, second.y);
      return { hit: y >= y0 - tolerance && y <= y1 + tolerance };
    }
    default:
      return { hit: false };
  }
}

function applyStyle(ctx: DrawContext, style: DrawingStyle, opacityOverride?: number): void {
  ctx.strokeStyle = style.color;
  ctx.fillStyle = style.color;
  ctx.lineWidth = Math.max(0.5, style.lineWidth);
  ctx.globalAlpha = Math.max(0, Math.min(1, opacityOverride ?? style.opacity));
  ctx.setLineDash(style.lineStyle === 'dashed' ? [6, 4] : style.lineStyle === 'dotted' ? [2, 3] : []);
}

function drawLabel(ctx: DrawContext, text: string, x: number, y: number, fontSize: number, opacity: number): void {
  if (!text) return;
  ctx.save();
  ctx.setLineDash([]);
  ctx.globalAlpha = Math.max(0, Math.min(1, opacity));
  ctx.font = `${fontSize}px ui-monospace, Menlo, monospace`;
  ctx.textAlign = 'left';
  ctx.textBaseline = 'top';
  const lines = text.split('\n');
  const width = Math.max(24, ...lines.map((line) => line.length * fontSize * 0.62 + 8));
  const height = lines.length * (fontSize + 3) + 4;
  ctx.fillStyle = '#0e1116';
  ctx.fillRect(x, y, width, height);
  ctx.fillStyle = '#d1d4dc';
  lines.forEach((line, i) => ctx.fillText(line, x + 4, y + 2 + i * (fontSize + 3)));
  ctx.restore();
}

function drawSegment(ctx: DrawContext, a: Point, b: Point): void {
  ctx.beginPath();
  ctx.moveTo(a.x, a.y);
  ctx.lineTo(b.x, b.y);
  ctx.stroke();
}

/** Draws one drawing onto the overlay context. */
export function renderDrawing(
  ctx: DrawContext,
  drawing: Drawing,
  view: DrawingView,
  options: { readonly selected?: boolean; readonly opacity?: number } = {},
): void {
  if (drawing.hidden === true) return;
  const points = drawingPoints(drawing, view);
  const first = points[0];
  const second = points[1];
  const third = points[2];
  if (!first) return;
  const { left, right, top, bottom } = view.bounds;
  ctx.save();
  ctx.beginPath();
  ctx.rect(left, top, right - left, bottom - top);
  ctx.clip();
  applyStyle(ctx, drawing.style, options.opacity);

  switch (drawing.tool) {
    case 'horizontal-line':
      drawSegment(ctx, { x: left, y: first.y }, { x: right, y: first.y });
      break;
    case 'horizontal-ray': {
      const ray = clipLine(first, { x: right + 1, y: first.y }, view.bounds, true);
      if (ray) drawSegment(ctx, ray[0], ray[1]);
      break;
    }
    case 'vertical-line':
      drawSegment(ctx, { x: first.x, y: top }, { x: first.x, y: bottom });
      break;
    case 'crossline':
      ctx.beginPath();
      ctx.moveTo(left, first.y);
      ctx.lineTo(right, first.y);
      ctx.moveTo(first.x, top);
      ctx.lineTo(first.x, bottom);
      ctx.stroke();
      break;
    case 'text': {
      const fontSize = drawing.style.fontSize ?? 13;
      ctx.font = `${fontSize}px ui-monospace, Menlo, monospace`;
      ctx.textAlign = 'left';
      ctx.textBaseline = 'bottom';
      ctx.fillText(drawing.style.text ?? '', first.x + 4, first.y - 4);
      break;
    }
    case 'note': {
      const fontSize = drawing.style.fontSize ?? 12;
      const box = labelBox(drawing.style.text ?? 'Note', first.x, first.y, fontSize, view);
      ctx.setLineDash([]);
      ctx.globalAlpha = Math.max(0, Math.min(1, (options.opacity ?? drawing.style.opacity) * 0.18));
      ctx.fillRect(box.x, box.y, box.width, box.height);
      applyStyle(ctx, drawing.style, options.opacity);
      ctx.strokeRect(box.x, box.y, box.width, box.height);
      drawLabel(ctx, drawing.style.text ?? 'Note', box.x, box.y, fontSize, options.opacity ?? drawing.style.opacity);
      break;
    }
    case 'trendline':
    case 'measure':
    case 'arrow':
      if (second) {
        drawSegment(ctx, first, second);
        if (drawing.tool === 'arrow') {
          const angle = Math.atan2(second.y - first.y, second.x - first.x);
          const head = 10;
          const wing1 = { x: second.x - head * Math.cos(angle - Math.PI / 6), y: second.y - head * Math.sin(angle - Math.PI / 6) };
          const wing2 = { x: second.x - head * Math.cos(angle + Math.PI / 6), y: second.y - head * Math.sin(angle + Math.PI / 6) };
          ctx.beginPath();
          ctx.moveTo(wing1.x, wing1.y);
          ctx.lineTo(second.x, second.y);
          ctx.lineTo(wing2.x, wing2.y);
          ctx.stroke();
        }
        if (drawing.tool === 'measure') {
          drawLabel(ctx, infoLineLabel(drawing, view), second.x + 6, second.y - 18, 11, options.opacity ?? drawing.style.opacity);
        }
      }
      break;
    case 'ray':
      if (second) {
        const clip = clipLine(first, second, view.bounds, true);
        if (clip) drawSegment(ctx, clip[0], clip[1]);
      }
      break;
    case 'rectangle':
      if (second) {
        ctx.strokeRect(
          Math.min(first.x, second.x),
          Math.min(first.y, second.y),
          Math.abs(second.x - first.x),
          Math.abs(second.y - first.y),
        );
      }
      break;
    case 'ellipse':
      if (second) {
        const rx = Math.abs(second.x - first.x) / 2;
        const ry = Math.abs(second.y - first.y) / 2;
        if (rx > 0 && ry > 0) {
          const cx = (first.x + second.x) / 2;
          const cy = (first.y + second.y) / 2;
          const steps = 48;
          ctx.beginPath();
          for (let i = 0; i <= steps; i++) {
            const angle = (i / steps) * Math.PI * 2;
            const px = cx + Math.cos(angle) * rx;
            const py = cy + Math.sin(angle) * ry;
            if (i === 0) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
          }
          ctx.stroke();
        }
      }
      break;
    case 'triangle':
      if (second) {
        const [apex, baseLeft, baseRight] = trianglePoints(first, second);
        ctx.beginPath();
        ctx.moveTo(apex.x, apex.y);
        ctx.lineTo(baseLeft.x, baseLeft.y);
        ctx.lineTo(baseRight.x, baseRight.y);
        ctx.closePath();
        ctx.stroke();
      }
      break;
    case 'fib-retracement':
    case 'fib-extension':
      if (second) {
        const levels = drawing.tool === 'fib-retracement' ? FIB_LEVELS : FIB_EXTENSION_LEVELS;
        const x0 = drawing.tool === 'fib-retracement' ? Math.min(first.x, second.x) : left;
        const x1 = drawing.tool === 'fib-retracement' ? Math.max(first.x, second.x) : right;
        ctx.setLineDash([]);
        for (const level of levels) {
          applyStyle(ctx, drawing.style, options.opacity);
          const y = first.y + (second.y - first.y) * level;
          drawSegment(ctx, { x: x0, y }, { x: x1, y });
          if (level === 0 || level === 1) {
            drawLabel(ctx, level.toFixed(3), x0 + 4, y - 14, 10, options.opacity ?? drawing.style.opacity);
          }
        }
      }
      break;
    case 'parallel-channel':
      if (second && third) {
        const upper = clipLine(first, second, view.bounds);
        const lower = clipLine(third, { x: third.x + second.x - first.x, y: third.y + second.y - first.y }, view.bounds);
        if (upper) drawSegment(ctx, upper[0], upper[1]);
        if (lower) drawSegment(ctx, lower[0], lower[1]);
        drawSegment(ctx, first, third);
      }
      break;
    case 'regression-trend': {
      const line = regressionSegment(drawing, view) ?? (second ? [first, second] : null);
      if (line) {
        drawSegment(ctx, line[0], line[1]);
        drawLabel(ctx, drawing.style.text ?? 'Regression', line[0]!.x + 6, line[0]!.y - 16, 11, options.opacity ?? drawing.style.opacity);
      }
      break;
    }
    case 'info-line': {
      drawSegment(ctx, { x: left, y: first.y }, { x: right, y: first.y });
      drawLabel(ctx, infoLineLabel(drawing, view), first.x + 6, first.y - 18, 11, options.opacity ?? drawing.style.opacity);
      break;
    }
    case 'price-range':
    case 'long-position':
    case 'short-position':
      if (second) {
        const y0 = Math.min(first.y, second.y);
        const h = Math.max(1, Math.abs(second.y - first.y));
        ctx.globalAlpha = Math.max(0, Math.min(1, (options.opacity ?? drawing.style.opacity) * 0.25));
        ctx.fillRect(left, y0, right - left, h);
        applyStyle(ctx, drawing.style, options.opacity);
        ctx.beginPath();
        ctx.moveTo(left, y0);
        ctx.lineTo(right, y0);
        ctx.moveTo(left, y0 + h);
        ctx.lineTo(right, y0 + h);
        ctx.stroke();
        if (drawing.tool === 'price-range') {
          drawLabel(ctx, infoLineLabel(drawing, view), Math.min(first.x, second.x) + 6, y0 + 4, 11, options.opacity ?? drawing.style.opacity);
        }
      }
      break;
    case 'pitchfork':
      if (second && third) {
        const mid = { x: (second.x + third.x) / 2, y: (second.y + third.y) / 2 };
        for (const target of [second, third, mid]) {
          const clip = clipLine(first, target, view.bounds, true);
          if (clip) drawSegment(ctx, clip[0], clip[1]);
        }
        drawSegment(ctx, second, third);
      }
      break;
    case 'brush':
      if (points.length > 1) {
        ctx.beginPath();
        ctx.moveTo(first.x, first.y);
        for (let i = 1; i < points.length; i++) {
          const p = points[i];
          if (p) ctx.lineTo(p.x, p.y);
        }
        ctx.stroke();
      }
      break;
  }

  if (options.selected === true) {
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = '#f0b90b';
    ctx.fillStyle = '#0e1116';
    ctx.lineWidth = 1;
    for (const handle of drawingHandles(drawing, view)) {
      ctx.fillRect(handle.x - 4, handle.y - 4, 8, 8);
      ctx.strokeRect(handle.x - 4, handle.y - 4, 8, 8);
    }
  }
  ctx.restore();
}

/** Draws all visible drawings in zIndex order. */
export function renderDrawings(
  ctx: DrawContext,
  drawings: readonly Drawing[],
  view: DrawingView,
  options: { readonly selectedId?: string | null; readonly preview?: Drawing | null } = {},
): void {
  const ordered = [...drawings].sort((a, b) => (a.zIndex ?? 0) - (b.zIndex ?? 0));
  for (const drawing of ordered) {
    renderDrawing(ctx, drawing, view, { selected: options.selectedId === drawing.id });
  }
  if (options.preview) renderDrawing(ctx, options.preview, view, { opacity: 0.7 });
}

function validNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

/** Parses serialized drawings, quarantining malformed or unknown records. */
export function parseDrawings(input: unknown): Drawing[] {
  if (!Array.isArray(input)) return [];
  const result: Drawing[] = [];
  for (const raw of input) {
    if (typeof raw !== 'object' || raw === null) continue;
    const item = raw as Record<string, unknown>;
    if (typeof item.id !== 'string' || item.id.length === 0) continue;
    if (typeof item.tool !== 'string' || !isDrawingTool(item.tool)) continue;
    if (!Array.isArray(item.anchors) || item.anchors.length === 0) continue;
    const anchors: DrawingAnchor[] = [];
    let anchorsOk = true;
    for (const a of item.anchors) {
      if (typeof a !== 'object' || a === null) { anchorsOk = false; break; }
      const rec = a as Record<string, unknown>;
      if (!validNumber(rec.time) || !validNumber(rec.price)) { anchorsOk = false; break; }
      anchors.push({ time: rec.time, price: rec.price });
    }
    if (!anchorsOk) continue;
    const styleRaw = typeof item.style === 'object' && item.style !== null
      ? item.style as Record<string, unknown>
      : {};
    const base = defaultStyleFor(item.tool);
    const lineStyle = styleRaw.lineStyle === 'dashed' || styleRaw.lineStyle === 'dotted' || styleRaw.lineStyle === 'solid'
      ? styleRaw.lineStyle
      : base.lineStyle;
    const style: DrawingStyle = {
      color: typeof styleRaw.color === 'string' ? styleRaw.color : base.color,
      lineWidth: validNumber(styleRaw.lineWidth) ? styleRaw.lineWidth : base.lineWidth,
      lineStyle,
      opacity: validNumber(styleRaw.opacity) ? Math.max(0, Math.min(1, styleRaw.opacity)) : base.opacity,
      ...(validNumber(styleRaw.fontSize) ? { fontSize: styleRaw.fontSize } : base.fontSize !== undefined ? { fontSize: base.fontSize } : {}),
      ...(typeof styleRaw.text === 'string' ? { text: styleRaw.text } : base.text !== undefined ? { text: base.text } : {}),
    };
    result.push({
      id: item.id,
      tool: item.tool,
      anchors: derivedAnchors(item.tool, anchors),
      style,
      ...(typeof item.symbol === 'string' ? { symbol: item.symbol } : {}),
      ...(typeof item.locked === 'boolean' ? { locked: item.locked } : {}),
      ...(typeof item.hidden === 'boolean' ? { hidden: item.hidden } : {}),
      ...(validNumber(item.zIndex) ? { zIndex: item.zIndex } : {}),
    });
  }
  return result;
}

/** Deep-copies drawings into plain serializable records. */
export function serializeDrawings(drawings: readonly Drawing[]): Drawing[] {
  return drawings.map((d) => ({
    id: d.id,
    tool: d.tool,
    anchors: d.anchors.map((a) => ({ time: a.time, price: a.price })),
    style: {
      color: d.style.color,
      lineWidth: d.style.lineWidth,
      lineStyle: d.style.lineStyle,
      opacity: d.style.opacity,
      ...(d.style.fontSize !== undefined ? { fontSize: d.style.fontSize } : {}),
      ...(d.style.text !== undefined ? { text: d.style.text } : {}),
    },
    ...(d.symbol !== undefined ? { symbol: d.symbol } : {}),
    ...(d.locked !== undefined ? { locked: d.locked } : {}),
    ...(d.hidden !== undefined ? { hidden: d.hidden } : {}),
    ...(d.zIndex !== undefined ? { zIndex: d.zIndex } : {}),
  }));
}

function validAnchors(anchors: readonly DrawingAnchor[]): boolean {
  return anchors.length > 0 && anchors.every((a) => Number.isFinite(a.time) && Number.isFinite(a.price));
}

function hasContentFields(patch: DrawingPatch): boolean {
  return patch.anchors !== undefined || patch.style !== undefined || patch.symbol !== undefined;
}

/** Undoable owner of a pane's drawings. */
export class DrawingStore {
  private drawings: Drawing[];
  private readonly undoStack: Drawing[][] = [];
  private readonly redoStack: Drawing[][] = [];
  private readonly listeners = new Set<(drawings: readonly Drawing[]) => void>();
  private readonly historyLimit: number;

  constructor(initial: readonly Drawing[] = [], historyLimit = 200) {
    this.drawings = serializeDrawings(initial);
    this.historyLimit = historyLimit;
  }

  get all(): readonly Drawing[] {
    return this.drawings;
  }

  get canUndo(): boolean {
    return this.undoStack.length > 0;
  }

  get canRedo(): boolean {
    return this.redoStack.length > 0;
  }

  onChange(listener: (drawings: readonly Drawing[]) => void): Unsubscribe {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  }

  /** Replaces all drawings from an external source and clears local undo history. */
  setAll(next: readonly Drawing[]): void {
    this.drawings = serializeDrawings(next);
    this.undoStack.length = 0;
    this.redoStack.length = 0;
    this.emit();
  }

  add(drawing: Drawing): void {
    this.commit([...this.drawings, ...serializeDrawings([drawing])]);
  }

  update(id: string, patch: DrawingPatch): boolean {
    return this.mutateDrawing(id, patch);
  }

  /** Store-aware mutation: compatible with selection, style/text/coordinate edits and flags. */
  mutateDrawing(id: string, patch: DrawingPatch): boolean {
    const index = this.drawings.findIndex((d) => d.id === id);
    if (index < 0) return false;
    const current = this.drawings[index];
    if (!current) return false;
    // A locked drawing accepts flag-only patches (including unlocking) but never content edits.
    if (current.locked === true && hasContentFields(patch)) return false;
    if (patch.anchors !== undefined && !validAnchors(patch.anchors)) return false;
    const next = [...this.drawings];
    next[index] = {
      ...current,
      ...(patch.anchors !== undefined ? { anchors: serializeDrawings([{ ...current, anchors: patch.anchors }])[0]!.anchors } : {}),
      ...(patch.style !== undefined ? { style: { ...current.style, ...patch.style } } : {}),
      ...(patch.locked !== undefined ? { locked: patch.locked } : {}),
      ...(patch.hidden !== undefined ? { hidden: patch.hidden } : {}),
      ...(patch.zIndex !== undefined ? { zIndex: patch.zIndex } : {}),
      ...(patch.symbol !== undefined ? { symbol: patch.symbol } : {}),
    };
    this.commit(next);
    return true;
  }

  remove(id: string): boolean {
    return this.removeDrawing(id);
  }

  /** Store-aware delete; locked drawings cannot be deleted. */
  removeDrawing(id: string): boolean {
    const index = this.drawings.findIndex((d) => d.id === id);
    if (index < 0 || this.drawings[index]?.locked === true) return false;
    this.commit(this.drawings.filter((d) => d.id !== id));
    return true;
  }

  /** Flips the per-object lock flag even on a locked drawing; undoable. */
  toggleLock(id: string): boolean {
    const current = this.drawings.find((d) => d.id === id);
    if (!current) return false;
    return this.commitFlags(id, { locked: current.locked !== true });
  }

  /** Flips the per-object visibility flag; undoable and allowed on locked drawings. */
  toggleHidden(id: string): boolean {
    const current = this.drawings.find((d) => d.id === id);
    if (!current) return false;
    return this.commitFlags(id, { hidden: current.hidden !== true });
  }

  /** Moves one object in z-order as a single undoable transaction. */
  reorder(id: string, direction: ZOrderDirection): boolean {
    const ordered = [...this.drawings].sort((a, b) => (a.zIndex ?? 0) - (b.zIndex ?? 0));
    const index = ordered.findIndex((d) => d.id === id);
    if (index < 0) return false;
    let target: number;
    if (direction === 'front') target = ordered.length - 1;
    else if (direction === 'back') target = 0;
    else if (direction === 'forward') target = Math.min(ordered.length - 1, index + 1);
    else target = Math.max(0, index - 1);
    if (target === index) return false;
    const [moved] = ordered.splice(index, 1);
    if (!moved) return false;
    ordered.splice(target, 0, moved);
    const zMap = new Map(ordered.map((d, i) => [d.id, i]));
    this.commit(this.drawings.map((d) => ({ ...d, zIndex: zMap.get(d.id) ?? (d.zIndex ?? 0) })));
    return true;
  }

  /** Duplicates a drawing with a fresh ID and shifted data-space anchors; undoable. */
  cloneDrawing(id: string, offset: { readonly time?: number; readonly price?: number } = {}): Drawing | null {
    const current = this.drawings.find((d) => d.id === id);
    if (!current) return null;
    const maxZ = this.drawings.reduce((max, d) => Math.max(max, d.zIndex ?? 0), -1);
    const cloned = createDrawing(current.tool, current.anchors.map((a) => ({
      time: a.time + (offset.time ?? 0),
      price: a.price + (offset.price ?? 0),
    })), {
      style: current.style,
      ...(current.symbol !== undefined ? { symbol: current.symbol } : {}),
      zIndex: maxZ + 1,
    });
    this.add(cloned);
    return cloned;
  }

  moveAnchor(id: string, anchorIndex: number, anchor: DrawingAnchor): boolean {
    if (!validAnchors([anchor])) return false;
    const current = this.drawings.find((d) => d.id === id);
    if (!current || current.locked === true) return false;
    if (anchorIndex < 0 || anchorIndex >= current.anchors.length) return false;
    const anchors = current.anchors.map((a, i) => (i === anchorIndex ? { time: anchor.time, price: anchor.price } : a));
    return this.update(id, { anchors });
  }

  undo(): void {
    const previous = this.undoStack.pop();
    if (!previous) return;
    this.redoStack.push(serializeDrawings(this.drawings));
    this.drawings = previous;
    this.emit();
  }

  redo(): void {
    const next = this.redoStack.pop();
    if (!next) return;
    this.undoStack.push(serializeDrawings(this.drawings));
    this.drawings = next;
    this.emit();
  }

  private commitFlags(id: string, patch: { readonly locked?: boolean; readonly hidden?: boolean }): boolean {
    const index = this.drawings.findIndex((d) => d.id === id);
    const current = this.drawings[index];
    if (!current) return false;
    const next = [...this.drawings];
    next[index] = {
      ...current,
      ...(patch.locked !== undefined ? { locked: patch.locked } : {}),
      ...(patch.hidden !== undefined ? { hidden: patch.hidden } : {}),
    };
    this.commit(next);
    return true;
  }

  private commit(next: readonly Drawing[]): void {
    this.undoStack.push(serializeDrawings(this.drawings));
    if (this.undoStack.length > this.historyLimit) this.undoStack.shift();
    this.redoStack.length = 0;
    this.drawings = serializeDrawings(next);
    this.emit();
  }

  private emit(): void {
    const snapshot = serializeDrawings(this.drawings);
    for (const listener of this.listeners) listener(snapshot);
  }
}
