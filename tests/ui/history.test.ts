import { describe, expect, it } from 'vitest';
import type { Drawing } from '../../src/shared/types.js';
import {
  HISTORY_LIMIT, appendDrawingClone, canRedo, canUndo, createDrawingHistory,
  mutateDrawingRecord, recordDrawingChange, reorderDrawing, sameDrawings,
  stepRedo, stepUndo, toggleDrawingHidden, toggleDrawingLock,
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


describe('store-aware drawing history helpers', () => {
  it('edits style, anchors and flags while respecting locks', () => {
    const initial = [drawing('a'), { ...drawing('b'), locked: true }];
    const styled = mutateDrawingRecord(initial, 'a', { style: { color: '#abcdef', text: 'Hello' }, anchors: [{ time: 5, price: 12 }] });
    expect(styled[0]!.style.color).toBe('#abcdef');
    expect(styled[0]!.anchors).toEqual([{ time: 5, price: 12 }]);
    expect(mutateDrawingRecord(initial, 'b', { style: { color: '#000' } })).toBe(initial);
    expect(mutateDrawingRecord(initial, 'b', { locked: false })[1]!.locked).toBe(false);
    expect(toggleDrawingLock(initial, 'b')[1]!.locked).toBe(false);
    expect(toggleDrawingHidden(initial, 'b')[1]!.hidden).toBe(true);
    expect(mutateDrawingRecord(initial, 'a', { anchors: [] })).toBe(initial);
  });

  it('reorders, clones and records undoable history transitions', () => {
    const a = { ...drawing('a'), zIndex: 0 };
    const b = { ...drawing('b'), zIndex: 1 };
    const back = reorderDrawing([a, b], 'b', 'back');
    expect(back.find((d) => d.id === 'b')?.zIndex).toBe(0);
    const clone = { ...drawing('c'), zIndex: 2 };
    let history = createDrawingHistory([a, b]);
    history = recordDrawingChange(history, appendDrawingClone(history.present, clone));
    history = recordDrawingChange(history, toggleDrawingLock(history.present, 'a'));
    expect(history.present.find((d) => d.id === 'a')?.locked).toBe(true);
    expect(canUndo(history)).toBe(true);
    const undone = stepUndo(history);
    expect(undone.present.find((d) => d.id === 'a')?.locked).toBeUndefined();
    const redone = stepRedo(undone);
    expect(redone.present.length).toBe(3);
  });

  it('rejects content fields on locked drawings even when flags are present in the patch', () => {
    const locked = [{ ...drawing('a'), locked: true }];
    const rejected = mutateDrawingRecord(locked, 'a', {
      locked: false, hidden: true, symbol: 'ETHUSDT',
      style: { color: '#ff0000' }, anchors: [{ time: 9, price: 9 }],
    });
    expect(rejected).toBe(locked);
    expect(rejected[0]!.style.color).toBe('#f0a948');
    expect(rejected[0]!.locked).toBe(true);
    const flagged = mutateDrawingRecord(locked, 'a', { hidden: true, zIndex: 4 });
    expect(flagged[0]!.hidden).toBe(true);
    expect(flagged[0]!.zIndex).toBe(4);
    expect(flagged[0]!.locked).toBe(true);
    const unlocked = mutateDrawingRecord(locked, 'a', { locked: false });
    expect(unlocked[0]!.locked).toBe(false);
    const styled = mutateDrawingRecord(unlocked, 'a', {
      locked: true, style: { color: '#00ff00' }, anchors: [{ time: 9, price: 9 }],
    });
    expect(styled[0]!.style.color).toBe('#00ff00');
    expect(styled[0]!.anchors).toEqual([{ time: 9, price: 9 }]);
  });
});

