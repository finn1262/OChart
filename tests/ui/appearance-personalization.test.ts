import { describe, expect, it } from 'vitest';
import {
  DEFAULT_APPEARANCE, appearanceToCssVars, validateAppearance,
} from '../../src/ui/settings.js';
import { RAIL_MAX_FAVORITES } from '../../src/ui/rail-model.js';

describe('personalisation settings (stay in drawing mode, favourites, usage)', () => {
  it('defaults: stay mode off, no pinned favourites, empty usage', () => {
    expect(DEFAULT_APPEARANCE.stayInDrawingMode).toBe(false);
    expect(DEFAULT_APPEARANCE.railFavorites).toEqual([]);
    expect(DEFAULT_APPEARANCE.railUsage).toEqual({});
    expect(validateAppearance(DEFAULT_APPEARANCE)).toEqual(DEFAULT_APPEARANCE);
  });

  it('reads and writes the new fields through JSON round-trips', () => {
    const saved = {
      ...DEFAULT_APPEARANCE,
      stayInDrawingMode: true,
      railFavorites: ['ray', 'action:stay', 'fib-retracement'],
      railUsage: { ray: 7, trendline: 2, 'action:stay': 1 },
    };
    const parsed = validateAppearance(JSON.parse(JSON.stringify(saved)) as unknown);
    expect(parsed).toEqual(saved);
    expect(parsed?.stayInDrawingMode).toBe(true);
    expect(parsed?.railFavorites).toEqual(['ray', 'action:stay', 'fib-retracement']);
    expect(parsed?.railUsage).toEqual({ ray: 7, trendline: 2, 'action:stay': 1 });
  });

  it('keeps legacy appearance.json files valid and omits absent optional fields', () => {
    const legacy: Record<string, unknown> = { ...DEFAULT_APPEARANCE };
    delete legacy.stayInDrawingMode;
    delete legacy.railFavorites;
    delete legacy.railUsage;
    const parsed = validateAppearance(legacy);
    expect(parsed).not.toBeNull();
    expect(parsed?.stayInDrawingMode).toBeUndefined();
    expect(parsed?.railFavorites).toBeUndefined();
    expect(parsed?.railUsage).toBeUndefined();
  });

  it('sanitises favourite and usage content while rejecting wrong top-level types', () => {
    const parsed = validateAppearance({
      ...DEFAULT_APPEARANCE,
      stayInDrawingMode: true,
      railFavorites: ['ray', 'ray', 'cursor', 'nope', 'action:stay', 'brush', 'text', 'note', 'arrow'],
      railUsage: { ray: 3.7, ghost: 4, text: -2, note: 1 },
    });
    expect(parsed?.railFavorites).toEqual(['ray', 'action:stay', 'brush', 'text']);
    expect(parsed?.railFavorites?.length).toBe(RAIL_MAX_FAVORITES);
    expect(parsed?.railUsage).toEqual({ ray: 3, note: 1 });
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, stayInDrawingMode: 'yes' })).toBeNull();
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, railFavorites: 'ray' })).toBeNull();
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, railUsage: ['ray'] })).toBeNull();
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, railUsage: null })).toBeNull();
  });

  it('does not change the CSS variable contract used by the chart renderer', () => {
    const vars = appearanceToCssVars({ ...DEFAULT_APPEARANCE, stayInDrawingMode: true, railFavorites: ['ray'] });
    expect(Object.keys(vars).sort()).toEqual([
      '--bar-spacing', '--bg', '--crosshair', '--crosshair-magnet', '--display-timezone', '--down',
      '--grid', '--grid-visible', '--magnet-mode', '--magnet-strength', '--panel', '--sync-crosshair',
      '--text', '--up',
    ]);
  });
});
