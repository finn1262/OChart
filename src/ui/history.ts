import type { Drawing } from '../shared/types.js';

/** Pure undo/redo history state for pane drawings (bounded past/future stacks). */

export interface DrawingHistory {
  readonly past: readonly (readonly Drawing[])[];
  readonly present: readonly Drawing[];
  readonly future: readonly (readonly Drawing[])[];
}

export const HISTORY_LIMIT = 200;

export function createDrawingHistory(initial: readonly Drawing[]): DrawingHistory {
  return { past: [], present: [...initial], future: [] };
}

export function recordDrawingChange(
  history: DrawingHistory,
  next: readonly Drawing[],
  limit = HISTORY_LIMIT,
): DrawingHistory {
  if (sameDrawings(history.present, next)) return history;
  const past = [...history.past, history.present];
  if (past.length > limit) past.splice(0, past.length - limit);
  return { past, present: [...next], future: [] };
}

export function stepUndo(history: DrawingHistory): DrawingHistory {
  const previous = history.past[history.past.length - 1];
  if (!previous) return history;
  return {
    past: history.past.slice(0, -1),
    present: previous,
    future: [history.present, ...history.future],
  };
}

export function stepRedo(history: DrawingHistory): DrawingHistory {
  const next = history.future[0];
  if (!next) return history;
  return {
    past: [...history.past, history.present],
    present: next,
    future: history.future.slice(1),
  };
}

export function canUndo(history: DrawingHistory): boolean {
  return history.past.length > 0;
}

export function canRedo(history: DrawingHistory): boolean {
  return history.future.length > 0;
}

export function sameDrawings(a: readonly Drawing[], b: readonly Drawing[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  return JSON.stringify(a) === JSON.stringify(b);
}
