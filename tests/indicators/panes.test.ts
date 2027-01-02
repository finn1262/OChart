import { describe, expect, it } from 'vitest';
import type { Plot, StudyInstance } from '../../src/shared/types.js';
import { builtinPlugins } from '../../src/indicators/builtins.js';
import {
  computeStudyPanes, paneHeight, plotsForStudy, studyPaneIndex, studyPaneKind, studyPaneRects,
} from '../../src/indicators/panes.js';

function study(id: string, pluginId: string, visible = true): StudyInstance {
  return { id, pluginId, pane: 'overlay', inputs: {}, styles: {}, visible };
}

function plot(id: string, values: readonly (number | null)[], values2?: readonly (number | null)[]): Plot {
  return { id, name: id, kind: values2 ? 'band' : 'line', color: '#fff', values, ...(values2 ? { values2 } : {}) };
}

const plugins = builtinPlugins();
const studies = [
  study('s1', 'sma'),
  study('s2', 'bollinger'),
  study('s3', 'rsi'),
  study('s4', 'macd'),
  study('s5', 'stochastic'),
  study('s6', 'volume'),
  study('s7', 'atr', false),
];

const plotsByStudy: Record<string, readonly Plot[]> = {
  s1: [plot('sma', [null, 10, 11, 12])],
  s2: [plot('basis', [null, 10, 11, 12]), plot('band', [null, 12, 13, 14], [null, 8, 9, 10])],
  s3: [plot('rsi', [null, 30, 70, 50])],
  s4: [plot('macd', [null, -2, 3, 1]), plot('signal', [null, -1, 2, 1]), plot('hist', [null, -1, 1, 0])],
  s5: [plot('k', [null, 20, 80, 50]), plot('d', [null, null, 50, 65])],
  s6: [plot('up', [10, null, 5, null]), plot('down', [null, 8, null, 3])],
  s7: [plot('atr', [1, 2, 3, 4])],
};

describe('oscillator pane assignment and normalization', () => {
  it('classifies overlay vs pane placements and excludes hidden studies', () => {
    expect(studyPaneKind('rsi', plugins)).toBe('pane');
    expect(studyPaneKind('sma', plugins)).toBe('overlay');
    expect(studyPaneKind('custom-unknown', plugins)).toBe('overlay');
    expect([...studyPaneIndex(studies, plugins).entries()]).toEqual([
      ['s1', 'overlay'], ['s2', 'overlay'], ['s3', 1], ['s4', 2], ['s5', 3], ['s6', 4],
    ]);
    expect(plotsForStudy(plugins.find((p) => p.id === 'stochastic') as (typeof plugins)[number], plotsByStudy['s6'] ?? []).pane).toBe('pane');
  });

  it('keeps overlay plots on the price pane and normalizes each oscillator pane independently', () => {
    const layout = computeStudyPanes(studies, { plugins, plotsByStudy });
    expect(layout.overlayPlots.map((p) => p.id)).toEqual(['sma', 'basis', 'band']);
    expect(layout.panes.map((p) => p.studyId)).toEqual(['s3', 's4', 's5', 's6']);
    expect(layout.panes.map((p) => p.index)).toEqual([1, 2, 3, 4]);
    expect(layout.paneHeightFraction).toBeGreaterThanOrEqual(0.12);
    expect(layout.reservedFraction).toBeCloseTo(4 * layout.paneHeightFraction, 9);

    for (const pane of layout.panes) {
      expect(pane.high).toBeGreaterThan(pane.low);
      expect(pane.plots.length).toBeGreaterThan(0);
      for (const item of pane.plots) {
        expect(item.normalizedValues.length).toBe(4);
        for (const value of item.normalizedValues) {
          if (value === null) continue;
          expect(value).toBeGreaterThanOrEqual(0);
          expect(value).toBeLessThanOrEqual(1);
        }
        if (item.normalizedValues2) {
          for (const value of item.normalizedValues2) {
            if (value === null) continue;
            expect(value).toBeGreaterThanOrEqual(0);
            expect(value).toBeLessThanOrEqual(1);
          }
        }
      }
    }
    // RSI's 30..70 range maps its 30 trough near 0 and its 70 peak near 1 (8% padding).
    const rsi = layout.panes[0]?.plots[0]?.normalizedValues;
    expect(rsi?.[0]).toBeNull();
    expect(rsi?.[1]).toBeCloseTo(0.069, 3);
    expect(rsi?.[2]).toBeCloseTo(0.931, 3);
    expect(rsi?.[1] as number).toBeLessThan(rsi?.[3] as number);
    expect(rsi?.[3] as number).toBeLessThan(rsi?.[2] as number);
  });

  it('assigns stacked non-overlapping rects inside a full plot area', () => {
    const layout = computeStudyPanes(studies, { plugins, plotsByStudy });
    const { price, panes } = studyPaneRects({ left: 0, top: 0, width: 800, height: 600 }, layout);
    expect(price.height).toBeLessThan(600);
    expect(price.top).toBe(0);
    expect(panes.length).toBe(4);
    let top = price.height;
    for (const { rect } of panes) {
      expect(rect.top).toBeCloseTo(top, 6);
      expect(rect.height).toBeGreaterThan(0);
      expect(rect.width).toBe(800);
      top += rect.height;
    }
    expect(top).toBeCloseTo(600, 6);
  });

  it('bounds pane heights and tolerates studies with no computed plots', () => {
    expect(paneHeight(0)).toBe(0);
    expect(paneHeight(1)).toBeLessThanOrEqual(0.26);
    expect(paneHeight(3)).toBeLessThanOrEqual(0.56);
    const layout = computeStudyPanes([study('a', 'rsi'), study('b', 'macd')], { plugins });
    expect(layout.panes.map((p) => p.plots)).toEqual([[], []]);
    expect(layout.panes[0]?.low).toBe(0);
    expect(layout.panes[0]?.high).toBe(1);
  });
});
