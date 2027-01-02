import type { IndicatorPlugin, Plot, StudyInstance } from '../shared/types.js';
import { builtinPlugins } from './builtins.js';

export const DEFAULT_MIN_PANE_HEIGHT = 0.12;
export const DEFAULT_MAX_PANE_HEIGHT = 0.26;
export const DEFAULT_MAX_PANE_FRACTION = 0.55;

export interface PaneHeightOptions {
  readonly minPaneHeight?: number;
  readonly maxPaneHeight?: number;
  readonly maxPaneFraction?: number;
}

export interface RectLike {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

export interface StudyPanePlot {
  readonly plot: Plot;
  /** 0 = pane bottom (low), 1 = pane top (high); null preserves warmup gaps. */
  readonly normalizedValues: readonly (number | null)[];
  readonly normalizedValues2?: readonly (number | null)[];
}

export interface StudyPane {
  readonly index: number;
  readonly studyId: string;
  readonly pluginId: string;
  readonly name: string;
  readonly heightFraction: number;
  readonly low: number;
  readonly high: number;
  readonly plots: readonly StudyPanePlot[];
}

export interface StudyPaneLayout {
  /** Plots of overlay studies, in study order; pass directly to ChartController.setPlots. */
  readonly overlayPlots: readonly Plot[];
  /** Separate scaled panes for 'pane' studies, in top-to-bottom order. */
  readonly panes: readonly StudyPane[];
  /** Study id -> 'overlay' or 1-based oscillator pane index. */
  readonly assignments: ReadonlyMap<string, 'overlay' | number>;
  readonly paneHeightFraction: number;
  readonly reservedFraction: number;
}

export interface ComputeStudyPanesOptions extends PaneHeightOptions {
  /** Plugin metadata used to determine overlay vs pane; defaults to the nine built-ins. */
  readonly plugins?: readonly IndicatorPlugin[];
  /** Computed plots keyed by StudyInstance.id (Map or plain record). */
  readonly plotsByStudy?: ReadonlyMap<string, readonly Plot[]> | Record<string, readonly Plot[]>;
}

function plotsFor(studyId: string, plotsByStudy: ComputeStudyPanesOptions['plotsByStudy']): readonly Plot[] {
  if (!plotsByStudy) return [];
  if (plotsByStudy instanceof Map) return plotsByStudy.get(studyId) ?? [];
  return (plotsByStudy as Record<string, readonly Plot[]>)[studyId] ?? [];
}

/** Returns the declared pane placement for a plugin id ('pane' when explicitly declared). */
export function studyPaneKind(
  pluginId: string,
  plugins: readonly IndicatorPlugin[] = builtinPlugins(),
): 'overlay' | 'pane' {
  return plugins.find((p) => p.id === pluginId)?.pane ?? 'overlay';
}

/** Assigns every visible study to 'overlay' or a 1-based oscillator pane index. */
export function studyPaneIndex(
  studies: readonly StudyInstance[],
  plugins: readonly IndicatorPlugin[] = builtinPlugins(),
): ReadonlyMap<string, 'overlay' | number> {
  const byId = new Map(plugins.map((plugin) => [plugin.id, plugin]));
  const assignments = new Map<string, 'overlay' | number>();
  let nextPane = 1;
  for (const study of studies) {
    if (!study.visible) continue;
    const plugin = byId.get(study.pluginId);
    const isPane = plugin ? plugin.pane === 'pane' : typeof study.pane === 'number';
    assignments.set(study.id, isPane ? nextPane++ : 'overlay');
  }
  return assignments;
}

/** Equal pane height per oscillator study, bounded by min/max and total reserved share. */
export function paneHeight(paneCount: number, options: PaneHeightOptions = {}): number {
  if (paneCount <= 0) return 0;
  const min = Math.max(0.05, Math.min(0.4, options.minPaneHeight ?? DEFAULT_MIN_PANE_HEIGHT));
  const max = Math.max(min, Math.min(0.5, options.maxPaneHeight ?? DEFAULT_MAX_PANE_HEIGHT));
  const totalMax = Math.max(min, Math.min(0.75, options.maxPaneFraction ?? DEFAULT_MAX_PANE_FRACTION));
  return Math.max(min, Math.min(max, totalMax / paneCount));
}

/** Groups a study's computed plots by its declared pane placement. */
export function plotsForStudy(
  plugin: Pick<IndicatorPlugin, 'pane'>,
  plots: readonly Plot[],
): { readonly pane: 'overlay' | 'pane'; readonly plots: readonly Plot[] } {
  return { pane: plugin.pane, plots: [...plots] };
}

function normalizeSeries(
  values: readonly (number | null)[],
  low: number,
  high: number,
): readonly (number | null)[] {
  const span = high - low;
  return values.map((value) => {
    if (value === null || value === undefined || !Number.isFinite(value)) return null;
    const t = span <= 0 ? 0.5 : (value - low) / span;
    return Math.max(0, Math.min(1, t));
  });
}

/**
 * Pure pane assignment and value normalization for indicator studies.
 * Overlay plots stay on the price rect; each 'pane' study gets its own value range
 * and normalized (0 = bottom, 1 = top) plot series for an independent oscillator lane.
 */
export function computeStudyPanes(
  studies: readonly StudyInstance[],
  options: ComputeStudyPanesOptions = {},
): StudyPaneLayout {
  const plugins = options.plugins ?? builtinPlugins();
  const byId = new Map(plugins.map((plugin) => [plugin.id, plugin]));
  const assignments = studyPaneIndex(studies, plugins);
  const overlayPlots: Plot[] = [];
  const paneSpecs: { study: StudyInstance; plots: readonly Plot[]; name: string }[] = [];

  for (const study of studies) {
    if (!study.visible || !assignments.has(study.id)) continue;
    const assignment = assignments.get(study.id);
    const plugin = byId.get(study.pluginId);
    const plots = plotsFor(study.id, options.plotsByStudy);
    const name = plugin?.name ?? study.pluginId;
    if (assignment === 'overlay') {
      overlayPlots.push(...plots);
    } else {
      paneSpecs.push({ study, plots, name });
    }
  }

  const heightFraction = paneHeight(paneSpecs.length, options);
  const panes: StudyPane[] = paneSpecs.map((spec, index) => {
    let low = Infinity;
    let high = -Infinity;
    for (const plot of spec.plots) {
      for (const series of [plot.values, plot.values2]) {
        if (!series) continue;
        for (const value of series) {
          if (value === null || value === undefined || !Number.isFinite(value)) continue;
          if (value < low) low = value;
          if (value > high) high = value;
        }
      }
    }
    if (!Number.isFinite(low) || !Number.isFinite(high)) {
      low = 0;
      high = 1;
    } else {
      const span = high - low;
      const pad = Math.max(Math.abs(low) * 0.001, span * 0.08, 1e-4);
      low -= pad;
      high += pad;
    }
    return {
      index: index + 1,
      studyId: spec.study.id,
      pluginId: spec.study.pluginId,
      name: spec.name,
      heightFraction,
      low,
      high,
      plots: spec.plots.map((plot) => ({
        plot,
        normalizedValues: normalizeSeries(plot.values, low, high),
        ...(plot.values2 === undefined
          ? {}
          : { normalizedValues2: normalizeSeries(plot.values2, low, high) }),
      })),
    };
  });

  return {
    overlayPlots,
    panes,
    assignments,
    paneHeightFraction: heightFraction,
    reservedFraction: panes.length * heightFraction,
  };
}

/** Computes the price rect and stacked oscillator rects inside a full plot area. */
export function studyPaneRects(
  area: RectLike,
  layout: StudyPaneLayout,
): {
  readonly price: RectLike;
  readonly panes: readonly { readonly pane: StudyPane; readonly rect: RectLike }[];
} {
  const reserved = Math.min(0.8, layout.reservedFraction) * area.height;
  const priceHeight = Math.max(1, area.height - reserved);
  const price = { left: area.left, top: area.top, width: area.width, height: priceHeight };
  let top = area.top + priceHeight;
  const panes = layout.panes.map((pane, i) => {
    const remaining = layout.panes.length - i;
    const available = Math.max(1, area.top + area.height - top);
    const height = remaining === 1
      ? available
      : Math.max(1, Math.floor(Math.min(available, (layout.paneHeightFraction * area.height))));
    const rect = { left: area.left, top, width: area.width, height };
    top += height;
    return { pane, rect };
  });
  return { price, panes };
}
