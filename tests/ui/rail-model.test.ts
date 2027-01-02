import { describe, expect, it } from 'vitest';
import { DRAWING_TOOLS } from '../../src/ui/drawing-rail.js';
import {
  RAIL_ACTIONS, RAIL_GROUPS, RAIL_MAX_FAVORITES, RAIL_USAGE_CAP, groupForTool, normalizeRailFavorites,
  normalizeRailUsage, primaryToolForGroup, railFavoriteId, railFavoriteKind, recordRailUsage,
  sortIdsByUsage, toggleRailFavorite,
} from '../../src/ui/rail-model.js';

describe('rail catalogue and flyout groups', () => {
  it('covers every non-cursor tool exactly once across four groups', () => {
    expect(RAIL_GROUPS.map((group) => group.id)).toEqual(['trend', 'shapes', 'annotate', 'forecast']);
    const grouped = RAIL_GROUPS.flatMap((group) => group.tools);
    const nonCursor = DRAWING_TOOLS.filter((tool) => tool.id !== 'cursor').map((tool) => tool.id);
    expect(grouped.slice().sort()).toEqual(nonCursor.slice().sort());
    expect(new Set(grouped).size).toBe(grouped.length);
    for (const group of RAIL_GROUPS) {
      expect(group.tools[0]).toBe(group.defaultTool);
      expect(DRAWING_TOOLS.find((tool) => tool.id === group.defaultTool)?.group).toBe(group.id);
      for (const toolId of group.tools) expect(groupForTool(toolId)?.id).toBe(group.id);
    }
    expect(groupForTool('cursor')).toBeNull();
    expect(RAIL_ACTIONS.map((action) => action.id)).toEqual([
      'magnet', 'lock', 'hide', 'undo', 'redo', 'properties', 'delete', 'stay',
    ]);
  });

  it('offers a unique purposeful icon for every drawing tool', () => {
    const names = DRAWING_TOOLS.map((tool) => tool.iconName);
    expect(new Set(names).size).toBe(DRAWING_TOOLS.length);
  });
});

describe('pinned favourites model', () => {
  it('pins, unpins and canonicalises ids', () => {
    let favorites = toggleRailFavorite([], 'ray');
    expect(favorites).toEqual(['ray']);
    favorites = toggleRailFavorite(favorites, 'action:stay');
    expect(favorites).toEqual(['ray', 'action:stay']);
    favorites = toggleRailFavorite(favorites, 'ray');
    expect(favorites).toEqual(['action:stay']);
    favorites = toggleRailFavorite(favorites, 'cursor');
    expect(favorites).toEqual(['action:stay']);
    favorites = toggleRailFavorite(favorites, 'bogus');
    expect(favorites).toEqual(['action:stay']);
    expect(toggleRailFavorite(favorites, 'action:fly')).toEqual(['action:stay']);
  });

  it('caps pinned items at the 1280x720 rail budget and ignores additions past the cap', () => {
    expect(RAIL_MAX_FAVORITES).toBe(4);
    const ids = ['trendline', 'ray', 'fib-retracement', 'text'];
    let favorites: string[] = [];
    for (const id of ids) favorites = toggleRailFavorite(favorites, id);
    expect(favorites).toEqual(ids);
    expect(toggleRailFavorite(favorites, 'brush')).toEqual(ids);
    expect(normalizeRailFavorites([...ids, 'brush', 'ray', 'invalid', 42])).toEqual(ids);
  });

  it('validates persisted arrays without throwing', () => {
    expect(normalizeRailFavorites(undefined)).toEqual([]);
    expect(normalizeRailFavorites('ray')).toEqual([]);
    expect(normalizeRailFavorites({ ray: true })).toEqual([]);
    expect(normalizeRailFavorites([' ray ', 'action:lock', 'action:lock', 'cursor', ''])).toEqual(['ray', 'action:lock']);
    expect(normalizeRailFavorites(['ray', 'brush', 'text', 'note', 'arrow', 'measure'], 2)).toEqual(['ray', 'brush']);
    expect(normalizeRailFavorites(['ray', 'brush', 'text', 'note', 'arrow'])).toEqual(['ray', 'brush', 'text', 'note']);
  });

  it('classifies tool and action favorite ids', () => {
    expect(railFavoriteKind('ray')).toEqual({ kind: 'tool', toolId: 'ray' });
    expect(railFavoriteKind('action:magnet')).toEqual({ kind: 'action', actionId: 'magnet' });
    expect(railFavoriteKind('cursor')).toBeNull();
    expect(railFavoriteKind('action:unknown')).toBeNull();
    expect(railFavoriteId({ kind: 'tool', toolId: 'ray' })).toBe('ray');
    expect(railFavoriteId({ kind: 'action', actionId: 'stay' })).toBe('action:stay');
  });
});

describe('most-used ordering', () => {
  it('sorts by usage descending and keeps catalogue order on ties', () => {
    const ids = ['trendline', 'ray', 'horizontal-line'];
    expect(sortIdsByUsage(ids, {})).toEqual(ids);
    expect(sortIdsByUsage(ids, { ray: 3, 'horizontal-line': 3, trendline: 1 }))
      .toEqual(['ray', 'horizontal-line', 'trendline']);
  });

  it('picks the most-used group tool as the primary button, default otherwise', () => {
    const trend = RAIL_GROUPS.find((group) => group.id === 'trend')!;
    expect(primaryToolForGroup(trend, {})).toBe('trendline');
    expect(primaryToolForGroup(trend, { ray: 4, 'parallel-channel': 2 })).toBe('ray');
    expect(primaryToolForGroup(trend, { 'fib-retracement': 99 })).toBe('trendline');
    const shapes = RAIL_GROUPS.find((group) => group.id === 'shapes')!;
    expect(primaryToolForGroup(shapes, { rectangle: 2, 'fib-retracement': 2 })).toBe('rectangle');
    expect(primaryToolForGroup(shapes, { 'fib-retracement': 3, rectangle: 2 })).toBe('fib-retracement');
  });

  it('records usage counts with validation and caps', () => {
    let usage = recordRailUsage({}, 'ray');
    usage = recordRailUsage(usage, 'ray');
    usage = recordRailUsage(usage, 'action:stay');
    usage = recordRailUsage(usage, 'cursor');
    expect(usage).toEqual({ ray: 2, 'action:stay': 1, cursor: 1 });
    expect(recordRailUsage(usage, 'bogus')).toEqual(usage);
    expect(normalizeRailUsage({ ray: 2.9, brush: -1, text: '3', note: Number.POSITIVE_INFINITY, ghost: 5, cursor: 1 }))
      .toEqual({ ray: 2, cursor: 1 });
    const saturated = normalizeRailUsage({ ray: RAIL_USAGE_CAP + 50 });
    expect(saturated.ray).toBe(RAIL_USAGE_CAP);
    expect(recordRailUsage(saturated, 'ray').ray).toBe(RAIL_USAGE_CAP);
    expect(normalizeRailUsage(null)).toEqual({});
    expect(normalizeRailUsage([1, 2])).toEqual({});
    expect(normalizeRailUsage('ray')).toEqual({});
  });
});
