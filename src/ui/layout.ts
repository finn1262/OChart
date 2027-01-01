import type { LayoutKind } from '../shared/types.js';

/** Pure grid math for O-Chart multi-pane layouts. No DOM dependencies. */

export interface Split {
  readonly x: number;
  readonly y: number;
}

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export type SplitterAxis = 'x' | 'y';

export const MIN_SPLIT = 0.15;
export const MAX_SPLIT = 0.85;
export const SPLITTER_THICKNESS = 6;
export const DEFAULT_SPLIT: Split = { x: 0.5, y: 0.5 };

export function isLayoutKind(value: unknown): value is LayoutKind {
  return value === '1' || value === '2-v' || value === '2-h' || value === '2x2';
}

export function paneCount(kind: LayoutKind): number {
  switch (kind) {
    case '1': return 1;
    case '2-v': return 2;
    case '2-h': return 2;
    case '2x2': return 4;
  }
}

export function clampSplit(value: number): number {
  if (!Number.isFinite(value)) return 0.5;
  return Math.min(MAX_SPLIT, Math.max(MIN_SPLIT, value));
}

/** Convert a pointer offset relative to the grid into a clamped split ratio. */
export function splitFromPointer(offset: number, total: number): number {
  const usable = total - SPLITTER_THICKNESS;
  if (!Number.isFinite(offset) || !Number.isFinite(total) || usable <= 0) return 0.5;
  return clampSplit((offset - SPLITTER_THICKNESS / 2) / usable);
}

export function splitterAxes(kind: LayoutKind): readonly SplitterAxis[] {
  switch (kind) {
    case '1': return [];
    case '2-v': return ['x'];
    case '2-h': return ['y'];
    case '2x2': return ['x', 'y'];
  }
}

function nonNegative(value: number): number {
  return Number.isFinite(value) && value > 0 ? value : 0;
}

/** Pane rectangles in pixel space; maximized pane receives the full area. */
export function computePaneRects(
  width: number,
  height: number,
  kind: LayoutKind,
  split: Split = DEFAULT_SPLIT,
  maximized: number | null = null,
): readonly Rect[] {
  const w = nonNegative(width);
  const h = nonNegative(height);
  const count = paneCount(kind);
  const full: Rect = { x: 0, y: 0, width: w, height: h };
  if (maximized !== null && maximized >= 0 && maximized < count) {
    return Array.from({ length: count }, (_, index) =>
      index === maximized ? full : { x: 0, y: 0, width: 0, height: 0 });
  }
  const x = clampSplit(split.x);
  const y = clampSplit(split.y);
  switch (kind) {
    case '1':
      return [full];
    case '2-v': {
      const leftW = Math.round((w - SPLITTER_THICKNESS) * x);
      const rightX = leftW + SPLITTER_THICKNESS;
      return [
        { x: 0, y: 0, width: nonNegative(leftW), height: h },
        { x: rightX, y: 0, width: nonNegative(w - rightX), height: h },
      ];
    }
    case '2-h': {
      const topH = Math.round((h - SPLITTER_THICKNESS) * y);
      const bottomY = topH + SPLITTER_THICKNESS;
      return [
        { x: 0, y: 0, width: w, height: nonNegative(topH) },
        { x: 0, y: bottomY, width: w, height: nonNegative(h - bottomY) },
      ];
    }
    case '2x2': {
      const leftW = Math.round((w - SPLITTER_THICKNESS) * x);
      const rightX = leftW + SPLITTER_THICKNESS;
      const rightW = nonNegative(w - rightX);
      const topH = Math.round((h - SPLITTER_THICKNESS) * y);
      const bottomY = topH + SPLITTER_THICKNESS;
      const bottomH = nonNegative(h - bottomY);
      return [
        { x: 0, y: 0, width: nonNegative(leftW), height: nonNegative(topH) },
        { x: rightX, y: 0, width: rightW, height: nonNegative(topH) },
        { x: 0, y: bottomY, width: nonNegative(leftW), height: bottomH },
        { x: rightX, y: bottomY, width: rightW, height: bottomH },
      ];
    }
  }
}

export function splitterRects(
  width: number,
  height: number,
  kind: LayoutKind,
  split: Split = DEFAULT_SPLIT,
): readonly (Rect & { axis: SplitterAxis })[] {
  const w = nonNegative(width);
  const h = nonNegative(height);
  const x = clampSplit(split.x);
  const y = clampSplit(split.y);
  const result: (Rect & { axis: SplitterAxis })[] = [];
  if (kind === '2-v' || kind === '2x2') {
    const leftW = Math.round((w - SPLITTER_THICKNESS) * x);
    result.push({ axis: 'x', x: leftW, y: 0, width: SPLITTER_THICKNESS, height: h });
  }
  if (kind === '2-h' || kind === '2x2') {
    const topH = Math.round((h - SPLITTER_THICKNESS) * y);
    result.push({ axis: 'y', x: 0, y: topH, width: w, height: SPLITTER_THICKNESS });
  }
  return result;
}
