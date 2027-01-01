import { describe, expect, it } from 'vitest';
import type { Drawing } from '../../src/shared/types.js';
import {
  HISTORY_LIMIT, canRedo, canUndo, createDrawingHistory,
  recordDrawingChange, sameDrawings, stepRedo, stepUndo,
} from '../../src/ui/history.js';

function drawing(id: string): Drawing {
  return { id, tool: 'trendline', anchors: [{ time: 1, price: 10 }], style: { color: '#f0a948', lineWidth: 2, lineStyle: 'solid', opacity: 1 } };
}

describe('drawing history state', () => {
  it('derives undo/redo availability from actual past/future stacks', () => {
    const initial = createDrawingHistory([]);
    expect(canUndo(initial)).toBe(false);
    expect(canRedo(initial)).toBe(false);
    const one = recordDrawingChange(initial, [drawing('a')]);
    expect(canUndo(one)).toBe(true);
    expect(canRedo(one)).toBe(false);
    const two = recordDrawingChange(one, [drawing('a'), drawing('b')]);
    const undone = stepUndo(two);
    expect(sameDrawings(undone.present, [drawing('a')])).toBe(true);
    expect(canRedo(undone)).toBe(true);
    expect(canUndo(undone)).toBe(true);
    const redone = stepRedo(undone);
    expect(sameDrawings(redone.present, [drawing('a'), drawing('b')])).toBe(true);
    expect(canRedo(redone)).toBe(false);
  });

  it('clears redo on a new edit and clamps history depth', () => {
    const undone = stepUndo(recordDrawingChange(createDrawingHistory([]), [drawing('a')]));
    const branched = recordDrawingChange(undone, [drawing('c')]);
    expect(canRedo(branched)).toBe(false);
    let state = createDrawingHistory([]);
    for (let i = 0; i < HISTORY_LIMIT + 25; i++) {
      state = recordDrawingChange(state, [drawing(`d${i}`)]);
    }
    expect(state.past.length).toBe(HISTORY_LIMIT);
  });

  it('ignores no-op changes and bounded undo/redo steps', () => {
    const state = createDrawingHistory([drawing('a')]);
    expect(recordDrawingChange(state, [drawing('a')])).toBe(state);
    const popped = stepUndo(state);
    expect(popped).toBe(state);
    expect(stepRedo(state)).toBe(state);
    expect(sameDrawings([drawing('a')], [drawing('a')])).toBe(true);
    expect(sameDrawings([drawing('a')], [drawing('b')])).toBe(false);
  });
});
