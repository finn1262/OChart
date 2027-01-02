import type { Bar, ChartType, Plot, PriceScale } from '../shared/types.js';
import { EnvelopeCache, fitPriceRangeFromExtrema } from './envelope.js';
import {
  fitPriceRange, makeRect, panPriceRange, scaleReference, zoomPriceRange,
  type PriceRange, type Rect,
} from './scales.js';
import { toHeikinAshi, updateHeikinAshiTail } from './heikin-ashi.js';

export const RIGHT_AXIS_WIDTH = 68;
export const TIME_AXIS_HEIGHT = 26;
export const VOLUME_LANE_RATIO = 0.2;
export const MIN_BAR_SPACING = 0.002;
export const MAX_BAR_SPACING = 40;
export const DEFAULT_BAR_SPACING = 8;

/** Chart type including the hollow-candles style (promote into shared ChartType once toolbar/workspace allow it). */
export type ExtendedChartType = ChartType | 'hollow-candles';

/** Built-in display time zones for view-only axis labels (no bundled tz database required). */
export const DISPLAY_TIMEZONES: readonly { readonly id: string; readonly label: string }[] = [
  { id: 'UTC', label: 'UTC' },
  { id: 'America/New_York', label: 'America/New_York (ET)' },
  { id: 'America/Chicago', label: 'America/Chicago (CT)' },
  { id: 'Europe/London', label: 'Europe/London' },
  { id: 'Europe/Berlin', label: 'Europe/Berlin' },
  { id: 'Asia/Tokyo', label: 'Asia/Tokyo' },
  { id: 'Asia/Singapore', label: 'Asia/Singapore' },
  { id: 'Australia/Sydney', label: 'Australia/Sydney' },
];

const timezoneFormatters = new Map<string, Intl.DateTimeFormat>();

/** Validates an IANA time zone name using the runtime's built-in Intl data. */
export function isValidDisplayTimezone(zone: unknown): zone is string {
  if (typeof zone !== 'string' || zone.length === 0 || zone.length > 64) return false;
  try {
    new Intl.DateTimeFormat('en-GB', { timeZone: zone });
    return true;
  } catch {
    return false;
  }
}

/**
 * Formats a UTC millisecond timestamp for view-only axis labels in the selected zone.
 * Display time zone never mutates the underlying UTC bar timestamps.
 */
export function formatDisplayTime(time: number, timezone: string | undefined, includeDate: boolean): string {
  const zone = isValidDisplayTimezone(timezone) ? timezone : 'UTC';
  const key = `${zone}|${includeDate ? 'date' : 'time'}`;
  let formatter = timezoneFormatters.get(key);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat('en-GB', {
      timeZone: zone, hour: '2-digit', minute: '2-digit', hour12: false,
      year: 'numeric', month: '2-digit', day: '2-digit',
    });
    timezoneFormatters.set(key, formatter);
  }
  const parts = formatter.formatToParts(new Date(time));
  const part = (type: Intl.DateTimeFormatPartTypes): string =>
    parts.find((item) => item.type === type)?.value ?? '';
  const hour = part('hour') === '24' ? '00' : part('hour');
  const minute = part('minute');
  if (!includeDate) return `${hour}:${minute}`;
  const date = `${part('month')}-${part('day')}`;
  const year = part('year');
  return year !== String(new Date().getUTCFullYear()) ? `${year}-${date} ${hour}:${minute}` : `${date} ${hour}:${minute}`;
}

/** Complete mutable view state for one chart pane. */
export interface ViewportState {
  bars: readonly Bar[];
  chartType: ExtendedChartType;
  volume: boolean;
  priceScale: PriceScale;
  firstVisibleIndex: number;
  barSpacing: number;
  priceRange: PriceRange;
  autoPrice: boolean;
  /** Incremented when the bar array is replaced, to invalidate envelope caches. */
  barsVersion: number;
  /** Shared pan-invariant envelope cache, used when >1 bar maps to a pixel. */
  readonly envelopeCache?: EnvelopeCache;
  /** Lazily computed Heikin Ashi bars, invalidated by barsVersion. */
  haBars: readonly Bar[] | null;
  haBarsVersion: number;
  width: number;
  height: number;
}

export function clampBarSpacing(spacing: number): number {
  if (!Number.isFinite(spacing) || spacing <= 0) return DEFAULT_BAR_SPACING;
  return Math.max(MIN_BAR_SPACING, Math.min(MAX_BAR_SPACING, spacing));
}

export function priceRect(state: ViewportState): Rect {
  const height = Math.max(1, state.height - TIME_AXIS_HEIGHT);
  const volumeHeight = state.volume ? Math.max(36, Math.floor(height * VOLUME_LANE_RATIO)) : 0;
  return makeRect(0, 0, Math.max(1, state.width - RIGHT_AXIS_WIDTH), Math.max(1, height - volumeHeight));
}

export function volumeRect(state: ViewportState): Rect {
  const height = Math.max(1, state.height - TIME_AXIS_HEIGHT);
  const volumeHeight = state.volume ? Math.max(36, Math.floor(height * VOLUME_LANE_RATIO)) : 0;
  return makeRect(0, height - volumeHeight, Math.max(1, state.width - RIGHT_AXIS_WIDTH), volumeHeight);
}

export function timeRect(state: ViewportState): Rect {
  return makeRect(0, Math.max(1, state.height - TIME_AXIS_HEIGHT), Math.max(1, state.width - RIGHT_AXIS_WIDTH), TIME_AXIS_HEIGHT);
}

/** Visible bar index interval, extended by one bar on each side for edge strokes. */
export function visibleBarRange(state: ViewportState): { start: number; end: number } {
  const plot = priceRect(state);
  const first = state.firstVisibleIndex;
  const last = first + plot.width / state.barSpacing;
  return {
    start: Math.max(0, Math.floor(first) - 1),
    end: Math.min(state.bars.length - 1, Math.ceil(last) + 1),
  };
}

/** Effective bars used for drawing (Heikin Ashi transforms source bars on demand). */
export function displayBars(state: ViewportState): readonly Bar[] {
  if (state.chartType !== 'heikin-ashi') return state.bars;
  if (state.haBars !== null && state.haBarsVersion === state.barsVersion) return state.haBars;
  const ha = toHeikinAshi(state.bars);
  state.haBars = ha;
  state.haBarsVersion = state.barsVersion;
  return ha;
}

export type FormingBarChange = 'ignored' | 'replaced' | 'appended';

/**
 * Mutates only the tail bar slot of a viewport buffer and refreshes affected derived
 * caches (Heikin Ashi tail, envelope pyramid tail and virtual columns). Unlike setBars,
 * barsVersion is deliberately unchanged so the 100k-bar pyramid and HA caches stay warm.
 */
export function applyFormingBarToViewport(state: ViewportState, bar: Bar): FormingBarChange {
  if (!Number.isFinite(bar.time) || !Number.isFinite(bar.open) || !Number.isFinite(bar.high) ||
      !Number.isFinite(bar.low) || !Number.isFinite(bar.close) || !Number.isFinite(bar.volume)) {
    return 'ignored';
  }
  const bars = state.bars as Bar[];
  const lastIndex = bars.length - 1;
  if (lastIndex < 0) return 'ignored';
  const last = bars[lastIndex]!;
  if (bar.time < last.time) return 'ignored';
  if (bar.time > last.time) {
    if (last.forming === true) {
      bars[lastIndex] = {
        time: last.time, open: last.open, high: last.high,
        low: last.low, close: last.close, volume: last.volume,
      };
    }
    bars.push(bar);
    state.firstVisibleIndex += 1;
  } else {
    bars[lastIndex] = bar;
  }
  const ha = state.haBars as Bar[] | null;
  if (ha !== null && state.haBarsVersion === state.barsVersion) {
    updateHeikinAshiTail(ha, bars);
  }
  const display = displayBars(state);
  state.envelopeCache?.updateTail(display, state.barSpacing, state.barsVersion, state.chartType);
  return bar.time > last.time ? 'appended' : 'replaced';
}

/**
 * Left edge of the static-canvas dirty band covering the forming bar and adjacent axis labels.
 * The fixed 44 px minimum covers a half-candle body (max 10 px), the ~28 px time-axis label
 * half-width and grid-line margin; any larger barSpacing also uses its body half-width.
 */
export function formingTailDirtyX(state: ViewportState): number {
  if (!Number.isFinite(state.barSpacing) || state.barSpacing <= 0) return 0;
  const rect = priceRect(state);
  const display = displayBars(state);
  if (display.length === 0) return 0;
  const x = new TimeMapper(state.firstVisibleIndex, state.barSpacing, rect.left, display)
    .xOfIndex(display.length - 1);
  if (!Number.isFinite(x)) return 0;
  // 44 px = max half candle body (10) + time label half-width (28) + 6 px margin.
  return Math.max(0, Math.floor(Math.min(rect.left + rect.width, x - 44)));
}

export function refitPrice(state: ViewportState, plots: readonly Plot[] = []): void {
  if (!state.autoPrice) return;
  if (state.barSpacing < 1 && state.bars.length > 0 && state.envelopeCache) {
    const display = displayBars(state);
    const { start, end } = visibleBarRange(state);
    const reference = scaleReference(display, start);
    const extrema = state.envelopeCache.rangeExtrema(display, state.barsVersion, state.chartType, start, end);
    state.priceRange = fitPriceRangeFromExtrema(
      extrema.low, extrema.high, reference, state.priceScale.mode,
      plots, start, end, Math.max(1, Math.ceil(1 / state.barSpacing)),
    );
    return;
  }
  const { start, end } = visibleBarRange(state);
  state.priceRange = fitPriceRange(displayBars(state), start, end, state.priceScale, plots);
}

/** Horizontal pan by pixel delta, keeping at most a small blank margin past the last bar. */
export function panHorizontal(state: ViewportState, deltaPx: number): void {
  const plot = priceRect(state);
  const maxFirst = Math.max(0, state.bars.length - plot.width / state.barSpacing + 20);
  state.firstVisibleIndex = Math.max(-20, Math.min(maxFirst, state.firstVisibleIndex - deltaPx / state.barSpacing));
}

/** Zoom around a pixel anchor, keeping the bar under the cursor stationary. */
export function zoomHorizontal(state: ViewportState, factor: number, anchorX: number): void {
  const plot = priceRect(state);
  const anchorIndex = state.firstVisibleIndex + (anchorX - plot.left) / state.barSpacing;
  state.barSpacing = clampBarSpacing(state.barSpacing * factor);
  state.firstVisibleIndex = anchorIndex - (anchorX - plot.left) / state.barSpacing;
  const maxFirst = Math.max(0, state.bars.length - plot.width / state.barSpacing + 20);
  state.firstVisibleIndex = Math.max(-20, Math.min(maxFirst, state.firstVisibleIndex));
}

/** Sets auto price scaling on or off, optionally refitting immediately. */
export function setAutoPriceScale(state: ViewportState, enabled: boolean, plots: readonly Plot[] = []): void {
  state.autoPrice = enabled;
  state.priceScale = { ...state.priceScale, auto: enabled };
  if (enabled) refitPrice(state, plots);
}

/** Manual vertical pan on the price axis; disables auto-scaling. */
export function panPrice(state: ViewportState, deltaY: number, plots: readonly Plot[] = []): void {
  setAutoPriceScale(state, false);
  state.priceRange = panPriceRange(
    state.priceRange, deltaY, priceRect(state), state.priceScale.invert,
  );
  void plots;
}

/** Manual vertical scale (zoom) on the price axis; disables auto-scaling. */
export function scalePrice(state: ViewportState, factor: number, anchorY: number): void {
  setAutoPriceScale(state, false);
  state.priceRange = zoomPriceRange(
    state.priceRange, factor, anchorY, priceRect(state), state.priceScale.invert,
  );
}

/** Double-click price axis: restore auto-scaling and refit visible bars. */
export function resetPriceScale(state: ViewportState, plots: readonly Plot[] = []): void {
  setAutoPriceScale(state, true, plots);
}

/** Explicit bar spacing with optional pixel anchor that stays stationary. */
export function setBarSpacing(state: ViewportState, spacing: number, anchorX?: number, plots: readonly Plot[] = []): void {
  const plot = priceRect(state);
  const anchorIndex = anchorX === undefined
    ? state.firstVisibleIndex
    : state.firstVisibleIndex + (anchorX - plot.left) / state.barSpacing;
  state.barSpacing = clampBarSpacing(spacing);
  state.firstVisibleIndex = anchorX === undefined
    ? state.firstVisibleIndex
    : anchorIndex - (anchorX - plot.left) / state.barSpacing;
  const maxFirst = Math.max(0, state.bars.length - plot.width / state.barSpacing + 20);
  state.firstVisibleIndex = Math.max(-20, Math.min(maxFirst, state.firstVisibleIndex));
  refitPrice(state, plots);
}

/** Double-click time axis: restore default bar spacing and show the latest bars. */
export function resetTimeScale(state: ViewportState, plots: readonly Plot[] = []): void {
  const plot = priceRect(state);
  state.barSpacing = DEFAULT_BAR_SPACING;
  const count = Math.max(20, Math.floor(plot.width / state.barSpacing));
  state.firstVisibleIndex = Math.max(0, state.bars.length - count);
  refitPrice(state, plots);
}

/** Binary search for the bar index closest in time to the requested UTC ms value. */
export function nearestBarIndex(bars: readonly Bar[], time: number): number {
  if (bars.length === 0) return -1;
  let lo = 0;
  let hi = bars.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if ((bars[mid]?.time ?? 0) < time) lo = mid + 1;
    else hi = mid;
  }
  const candidate = lo > 0 && Math.abs((bars[lo - 1]?.time ?? 0) - time) < Math.abs((bars[lo]?.time ?? 0) - time)
    ? lo - 1
    : lo;
  return candidate;
}

/** Maps bar indices to X pixels and back. */
export class TimeMapper {
  constructor(
    readonly firstVisibleIndex: number,
    readonly barSpacing: number,
    readonly plotLeft: number,
    readonly bars: readonly Bar[],
  ) {}

  xOfIndex(index: number): number {
    return (index - this.firstVisibleIndex) * this.barSpacing + this.plotLeft;
  }

  indexAtX(x: number): number {
    return this.firstVisibleIndex + (x - this.plotLeft) / this.barSpacing;
  }

  /** Bar-stepped X and the bar index under a pixel. */
  barAtX(x: number): { index: number; x: number; time: number | null } {
    const index = Math.max(0, Math.min(this.bars.length - 1, Math.round(this.indexAtX(x))));
    const bar = this.bars[index];
    return { index, x: this.xOfIndex(index), time: bar ? bar.time : null };
  }

  /**
   * X pixel for a UTC millisecond timestamp. Exact bar timestamps map to their index;
   * other times interpolate between the two adjacent bars' real timestamps so anchors
   * stay put across gaps and non-uniform (tick/range) series.
   */
  xOfTime(time: number): number {
    const bars = this.bars;
    const count = bars.length;
    if (count === 0) return this.plotLeft;
    const first = bars[0]!;
    const last = bars[count - 1]!;
    if (time === first.time) return this.xOfIndex(0);
    if (time === last.time) return this.xOfIndex(count - 1);
    if (time <= first.time) {
      if (count < 2) return this.xOfIndex(0);
      const span = bars[1]!.time - first.time;
      return span > 0 ? this.xOfIndex((time - first.time) / span) : this.xOfIndex(0);
    }
    if (time >= last.time) {
      if (count < 2) return this.xOfIndex(count - 1);
      const prev = bars[count - 2]!;
      const span = last.time - prev.time;
      return span > 0
        ? this.xOfIndex(count - 1 + (time - last.time) / span)
        : this.xOfIndex(count - 1);
    }
    let low = 0;
    let high = count - 1;
    while (low + 1 < high) {
      const mid = (low + high) >>> 1;
      if (bars[mid]!.time <= time) low = mid;
      else high = mid;
    }
    const before = bars[low]!;
    const after = bars[high]!;
    const span = after.time - before.time;
    if (span <= 0) return this.xOfIndex(low);
    return this.xOfIndex(low + (time - before.time) / span);
  }

  /** UTC label step in bar count so labels stay roughly 110 px apart. */
  labelStep(targetPx = 110): number {
    return Math.max(1, Math.round(targetPx / Math.max(0.1, this.barSpacing)));
  }

  /** Formats a bar timestamp for the selected display time zone (UTC by default). */
  static formatInZone(time: number, includeDate: boolean, timezone?: string): string {
    return formatDisplayTime(time, timezone, includeDate);
  }

  /** Formats a bar timestamp as a UTC axis label. */
  static formatUtc(time: number, includeDate: boolean): string {
    const d = new Date(time);
    const hh = String(d.getUTCHours()).padStart(2, '0');
    const mm = String(d.getUTCMinutes()).padStart(2, '0');
    if (!includeDate) return `${hh}:${mm}`;
    const month = String(d.getUTCMonth() + 1).padStart(2, '0');
    const day = String(d.getUTCDate()).padStart(2, '0');
    if (d.getUTCFullYear() !== new Date().getUTCFullYear()) {
      return `${d.getUTCFullYear()}-${month}-${day}`;
    }
    return `${month}-${day}`;
  }
}
export { makeRect } from './scales.js';
