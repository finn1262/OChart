import type { Drawing, DrawingAnchor, DrawingStyle } from '../shared/types.js';
import type { ZOrderDirection } from '../chart/drawings.js';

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

/** Pure mutation patch mirroring DrawingStore.mutateDrawing for history recording. */
export interface DrawingRecordPatch {
  readonly anchors?: readonly DrawingAnchor[];
  readonly style?: Partial<DrawingStyle>;
  readonly locked?: boolean;
  readonly hidden?: boolean;
  readonly zIndex?: number;
  readonly symbol?: string;
}

function replaceAt(drawings: readonly Drawing[], id: string, next: Drawing): readonly Drawing[] {
  return drawings.map((item) => (item.id === id ? next : item));
}

/** Pure, immutable drawing edit used together with recordDrawingChange. */
export function mutateDrawingRecord(
  drawings: readonly Drawing[],
  id: string,
  patch: DrawingRecordPatch,
): readonly Drawing[] {
  const current = drawings.find((d) => d.id === id);
  if (!current) return drawings;
  const onlyFlags = patch.locked !== undefined || patch.hidden !== undefined || patch.zIndex !== undefined;
  const unlockOnly = current.locked === true && patch.locked === false && patch.anchors === undefined
    && patch.style === undefined && patch.symbol === undefined;
  if (current.locked === true && !unlockOnly && !onlyFlags) return drawings;
  if (patch.anchors !== undefined && (patch.anchors.length === 0 || patch.anchors.some((a) => !Number.isFinite(a.time) || !Number.isFinite(a.price)))) {
    return drawings;
  }
  return replaceAt(drawings, id, {
    ...current,
    ...(patch.anchors !== undefined ? { anchors: patch.anchors.map((a) => ({ time: a.time, price: a.price })) } : {}),
    ...(patch.style !== undefined ? { style: { ...current.style, ...patch.style } } : {}),
    ...(patch.locked !== undefined ? { locked: patch.locked } : {}),
    ...(patch.hidden !== undefined ? { hidden: patch.hidden } : {}),
    ...(patch.zIndex !== undefined ? { zIndex: patch.zIndex } : {}),
    ...(patch.symbol !== undefined ? { symbol: patch.symbol } : {}),
  });
}

export function toggleDrawingLock(drawings: readonly Drawing[], id: string): readonly Drawing[] {
  const current = drawings.find((d) => d.id === id);
  return current ? replaceAt(drawings, id, { ...current, locked: current.locked !== true }) : drawings;
}

export function toggleDrawingHidden(drawings: readonly Drawing[], id: string): readonly Drawing[] {
  const current = drawings.find((d) => d.id === id);
  return current ? replaceAt(drawings, id, { ...current, hidden: current.hidden !== true }) : drawings;
}

export function reorderDrawing(
  drawings: readonly Drawing[],
  id: string,
  direction: ZOrderDirection,
): readonly Drawing[] {
  const ordered = [...drawings].sort((a, b) => (a.zIndex ?? 0) - (b.zIndex ?? 0));
  const index = ordered.findIndex((d) => d.id === id);
  if (index < 0) return drawings;
  let target: number;
  if (direction === 'front') target = ordered.length - 1;
  else if (direction === 'back') target = 0;
  else if (direction === 'forward') target = Math.min(ordered.length - 1, index + 1);
  else target = Math.max(0, index - 1);
  if (target === index) return drawings;
  const [moved] = ordered.splice(index, 1);
  if (!moved) return drawings;
  ordered.splice(target, 0, moved);
  const zMap = new Map(ordered.map((d, i) => [d.id, i]));
  return drawings.map((d) => ({ ...d, zIndex: zMap.get(d.id) ?? (d.zIndex ?? 0) }));
}

/** Returns a new array with a cloned drawing appended; the caller assigns a fresh ID. */
export function appendDrawingClone(
  drawings: readonly Drawing[],
  clone: Drawing,
): readonly Drawing[] {
  return [...drawings, clone];
}
