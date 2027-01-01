import type { Bar, Drawing, DrawingAnchor, DrawingStyle } from '../shared/types.js';
import type { Unsubscribe } from '../shared/contracts.js';
import type { DrawContext } from './canvas.js';
import type { Rect } from './scales.js';
import type { PriceMapper } from './scales.js';
import type { TimeMapper } from './viewport.js';
import { nearestBarIndex } from './viewport.js';

export const DRAWING_TOOLS = [
  'trendline', 'ray', 'horizontal-line', 'vertical-line', 'rectangle',
  'fib-retracement', 'text', 'measure', 'brush', 'long-position', 'short-position',
] as const;

export type DrawingTool = (typeof DRAWING_TOOLS)[number];
export type MagnetMode = 'off' | 'weak' | 'strong';

export const FIB_LEVELS = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1] as const;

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

let nextDrawingId = 1;

function isDrawingTool(value: string): value is DrawingTool {
  return (DRAWING_TOOLS as readonly string[]).includes(value);
}

/** Number of anchors a newly created tool requires before it can be committed. */
export function requiredAnchors(tool: string): number {
  if (tool === 'horizontal-line' || tool === 'vertical-line' || tool === 'text') return 1;
  return 2;
}

/** Default style for a tool, including tool-specific colors and labels. */
export function defaultStyleFor(tool: string): DrawingStyle {
  if (tool === 'long-position') {
    return { ...DEFAULT_DRAWING_STYLE, color: '#26a69a', opacity: 0.25 };
  }
  if (tool === 'short-position') {
    return { ...DEFAULT_DRAWING_STYLE, color: '#ef5350', opacity: 0.25 };
  }
  if (tool === 'measure') {
    return { ...DEFAULT_DRAWING_STYLE, color: '#f0b90b', lineStyle: 'dashed' };
  }
  if (tool === 'fib-retracement') {
    return { ...DEFAULT_DRAWING_STYLE, color: '#ab47bc' };
  }
  if (tool === 'text') {
    return { ...DEFAULT_DRAWING_STYLE, color: '#d1d4dc', fontSize: 13, text: 'Text' };
  }
  return { ...DEFAULT_DRAWING_STYLE };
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
    anchors: anchors.map((a) => ({ time: a.time, price: a.price })),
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

function nearSegment(px: number, py: number, a: Point, b: Point, tolerance: number): boolean {
  return distanceToSegment(px, py, a.x, a.y, b.x, b.y) <= tolerance;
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
  if (!first) return { hit: false };
  const { left, right, top, bottom } = view.bounds;
  const withinBounds = x >= left && x <= right && y >= top && y <= bottom;
  if (!withinBounds) return { hit: false };

  switch (drawing.tool) {
    case 'horizontal-line':
      return { hit: Math.abs(y - first.y) <= tolerance };
    case 'vertical-line':
      return { hit: Math.abs(x - first.x) <= tolerance };
    case 'text': {
      const text = drawing.style.text ?? '';
      const fontSize = drawing.style.fontSize ?? 13;
      const width = Math.max(24, text.length * fontSize * 0.62 + 8);
      return { hit: x >= first.x - 2 && x <= first.x + width && y >= first.y - fontSize && y <= first.y + 4 };
    }
    case 'trendline':
      return { hit: second !== undefined && nearSegment(x, y, first, second, tolerance) };
    case 'ray': {
      if (!second) return { hit: false };
      const dx = second.x - first.x;
      const dy = second.y - first.y;
      const lenSq = dx * dx + dy * dy;
      if (lenSq === 0) return { hit: false };
      const t = ((x - first.x) * dx + (y - first.y) * dy) / lenSq;
      if (t < 0) return { hit: false };
      const projX = first.x + t * dx;
      const projY = first.y + t * dy;
      return { hit: Math.hypot(x - projX, y - projY) <= tolerance };
    }
    case 'rectangle':
    case 'measure': {
      if (!second) return { hit: false };
      const x0 = Math.min(first.x, second.x);
      const x1 = Math.max(first.x, second.x);
      const y0 = Math.min(first.y, second.y);
      const y1 = Math.max(first.y, second.y);
      const nearEdge = x >= x0 - tolerance && x <= x1 + tolerance && y >= y0 - tolerance && y <= y1 + tolerance
        && (Math.abs(x - x0) <= tolerance || Math.abs(x - x1) <= tolerance
          || Math.abs(y - y0) <= tolerance || Math.abs(y - y1) <= tolerance);
      const diagonal = drawing.tool === 'measure' && nearSegment(x, y, first, second, tolerance);
      return { hit: nearEdge || diagonal };
    }
    case 'fib-retracement': {
      if (!second) return { hit: false };
      const x0 = Math.min(first.x, second.x);
      const x1 = Math.max(first.x, second.x);
      if (x < x0 - tolerance || x > x1 + tolerance) return { hit: false };
      for (const level of FIB_LEVELS) {
        const ly = first.y + (second.y - first.y) * level;
        if (Math.abs(y - ly) <= tolerance) return { hit: true };
      }
      return { hit: nearSegment(x, y, first, second, tolerance) };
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
  if (!first) return;
  const { left, right, top, bottom } = view.bounds;
  ctx.save();
  ctx.beginPath();
  ctx.rect(left, top, right - left, bottom - top);
  ctx.clip();
  applyStyle(ctx, drawing.style, options.opacity);

  switch (drawing.tool) {
    case 'horizontal-line':
      ctx.beginPath();
      ctx.moveTo(left, first.y);
      ctx.lineTo(right, first.y);
      ctx.stroke();
      break;
    case 'vertical-line':
      ctx.beginPath();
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
    case 'trendline':
    case 'measure':
      if (second) {
        ctx.beginPath();
        ctx.moveTo(first.x, first.y);
        ctx.lineTo(second.x, second.y);
        ctx.stroke();
        if (drawing.tool === 'measure' && drawing.style.text !== undefined) {
          ctx.setLineDash([]);
          ctx.font = '11px ui-monospace, Menlo, monospace';
          ctx.fillText(drawing.style.text, second.x + 6, second.y - 6);
        }
      }
      break;
    case 'ray':
      if (second) {
        const dx = second.x - first.x;
        const dy = second.y - first.y;
        const scale = Math.abs(dx) > 1e-6 ? (right - left + 1000) / Math.abs(dx) : 1000;
        ctx.beginPath();
        ctx.moveTo(first.x, first.y);
        ctx.lineTo(first.x + dx * scale, first.y + dy * scale);
        ctx.stroke();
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
    case 'fib-retracement':
      if (second) {
        const x0 = Math.min(first.x, second.x);
        const x1 = Math.max(first.x, second.x);
        ctx.setLineDash([]);
        ctx.beginPath();
        ctx.moveTo(first.x, first.y);
        ctx.lineTo(second.x, second.y);
        ctx.stroke();
        for (const level of FIB_LEVELS) {
          const y = first.y + (second.y - first.y) * level;
          applyStyle(ctx, drawing.style, options.opacity);
          ctx.beginPath();
          ctx.moveTo(x0, y);
          ctx.lineTo(x1, y);
          ctx.stroke();
        }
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
      anchors,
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

  update(id: string, patch: {
    readonly anchors?: readonly DrawingAnchor[];
    readonly style?: Partial<DrawingStyle>;
    readonly locked?: boolean;
    readonly hidden?: boolean;
    readonly zIndex?: number;
  }): boolean {
    const index = this.drawings.findIndex((d) => d.id === id);
    if (index < 0 || this.drawings[index]?.locked === true) return false;
    const current = this.drawings[index];
    if (!current) return false;
    const next = [...this.drawings];
    next[index] = {
      ...current,
      ...(patch.anchors !== undefined ? { anchors: patch.anchors.map((a) => ({ time: a.time, price: a.price })) } : {}),
      ...(patch.style !== undefined ? { style: { ...current.style, ...patch.style } } : {}),
      ...(patch.locked !== undefined ? { locked: patch.locked } : {}),
      ...(patch.hidden !== undefined ? { hidden: patch.hidden } : {}),
      ...(patch.zIndex !== undefined ? { zIndex: patch.zIndex } : {}),
    };
    this.commit(next);
    return true;
  }

  remove(id: string): boolean {
    const index = this.drawings.findIndex((d) => d.id === id);
    if (index < 0 || this.drawings[index]?.locked === true) return false;
    this.commit(this.drawings.filter((d) => d.id !== id));
    return true;
  }

  moveAnchor(id: string, anchorIndex: number, anchor: DrawingAnchor): boolean {
    const current = this.drawings.find((d) => d.id === id);
    if (!current || current.locked === true) return false;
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