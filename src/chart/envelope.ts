import type { Bar, Plot } from '../shared/types.js';
import { toScale, type PriceRange } from './scales.js';

/** Per-pixel aggregated OHLCV envelope used when more than one bar maps to a pixel. */
export interface PixelEnvelope {
  readonly columns: number;
  readonly low: Float64Array;
  readonly high: Float64Array;
  readonly open: Float64Array;
  readonly close: Float64Array;
  readonly volume: Float64Array;
  readonly filled: Uint8Array;
}

export interface EnvelopeParams {
  readonly bars: readonly Bar[];
  readonly firstVisibleIndex: number;
  readonly barSpacing: number;
  readonly plotLeft: number;
  readonly columns: number;
  readonly startIndex: number;
  readonly endIndex: number;
}

/**
 * Aggregates visible bars into one column per screen pixel using typed arrays.
 * Open is the first bar's open in the column, close is the last bar's close,
 * low/high are the extremes and volume is the sum.
 */
export function buildPixelEnvelope(params: EnvelopeParams): PixelEnvelope {
  const columns = Math.max(1, Math.floor(params.columns));
  const low = new Float64Array(columns).fill(Infinity);
  const high = new Float64Array(columns).fill(-Infinity);
  const open = new Float64Array(columns);
  const close = new Float64Array(columns);
  const volume = new Float64Array(columns);
  const filled = new Uint8Array(columns);
  const { bars, firstVisibleIndex, barSpacing, plotLeft } = params;
  const start = Math.max(0, Math.min(bars.length - 1, Math.floor(params.startIndex)));
  const end = Math.max(start, Math.min(bars.length - 1, Math.ceil(params.endIndex)));
  for (let i = start; i <= end; i++) {
    const bar = bars[i];
    if (!bar) continue;
    const px = Math.floor((i - firstVisibleIndex) * barSpacing + plotLeft);
    if (px < 0 || px >= columns) continue;
    if (filled[px] === 0) {
      filled[px] = 1;
      low[px] = bar.low;
      high[px] = bar.high;
      open[px] = bar.open;
      close[px] = bar.close;
      volume[px] = bar.volume;
    } else {
      if (bar.low < low[px]!) low[px] = bar.low;
      if (bar.high > high[px]!) high[px] = bar.high;
      close[px] = bar.close;
      volume[px] = volume[px]! + bar.volume;
    }
  }
  return { columns, low, high, open, close, volume, filled };
}

/** Full-series min/max envelope in virtual columns anchored to bar index 0. */
export interface VirtualEnvelope extends PixelEnvelope {
  readonly barSpacing: number;
}

/** Builds a pan-invariant envelope once per barSpacing; panning only shifts the column offset. */
export function buildVirtualEnvelope(bars: readonly Bar[], barSpacing: number): VirtualEnvelope {
  const columns = Math.max(1, Math.ceil(bars.length * barSpacing) + 2);
  const low = new Float64Array(columns).fill(Infinity);
  const high = new Float64Array(columns).fill(-Infinity);
  const open = new Float64Array(columns);
  const close = new Float64Array(columns);
  const volume = new Float64Array(columns);
  const filled = new Uint8Array(columns);
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i];
    if (!bar) continue;
    const col = Math.floor(i * barSpacing);
    if (col < 0 || col >= columns) continue;
    if (filled[col] === 0) {
      filled[col] = 1;
      low[col] = bar.low;
      high[col] = bar.high;
      open[col] = bar.open;
      close[col] = bar.close;
      volume[col] = bar.volume;
    } else {
      if (bar.low < low[col]!) low[col] = bar.low;
      if (bar.high > high[col]!) high[col] = bar.high;
      close[col] = bar.close;
      volume[col] = volume[col]! + bar.volume;
    }
  }
  return { columns, barSpacing, low, high, open, close, volume, filled };
}

/** Virtual column index corresponding to a screen pixel column. */
export function virtualColumnAt(env: VirtualEnvelope, screenColumn: number, offset: number): number {
  return Math.max(0, Math.min(env.columns - 1, Math.round(screenColumn - offset)));
}

/** Fits a price range using the cached virtual envelope in O(visible pixels). */
export function fitPriceRangeFromEnvelope(
  env: VirtualEnvelope,
  offset: number,
  firstVisibleIndex: number,
  plotWidth: number,
  reference: number,
  mode: PriceRangeMode,
  plots: readonly Plot[] = [],
): PriceRange {
  let min = Infinity;
  let max = -Infinity;
  const width = Math.min(Math.floor(plotWidth), env.columns);
  for (let col = 0; col < width; col++) {
    const v = virtualColumnAt(env, col, offset);
    if (env.filled[v] !== 1) continue;
    const lo = toScale(env.low[v]!, mode, reference);
    const hi = toScale(env.high[v]!, mode, reference);
    if (lo < min) min = lo;
    if (hi > max) max = hi;
  }
  if (plots.length > 0) {
    // Plots are aligned to bar indices; sample at the envelope's bar density.
    const step = Math.max(1, Math.ceil(1 / env.barSpacing));
    const start = Math.max(0, Math.floor(firstVisibleIndex));
    const end = Math.ceil(firstVisibleIndex + plotWidth / env.barSpacing);
    for (const plot of plots) {
      for (let i = start; i <= Math.min(end, plot.values.length - 1); i += step) {
        const val = plot.values[i];
        if (val === null || val === undefined || !Number.isFinite(val)) continue;
        const s = toScale(val, mode, reference);
        if (s < min) min = s;
        if (s > max) max = s;
        const v2 = plot.values2?.[i];
        if (v2 !== undefined && v2 !== null && Number.isFinite(v2)) {
          const w = toScale(v2, mode, reference);
          if (w < min) min = w;
          if (w > max) max = w;
        }
      }
    }
  }
  if (!Number.isFinite(min) || !Number.isFinite(max)) {
    return { low: toScale(0, mode, reference), high: toScale(100, mode, reference), reference };
  }
  let span = max - min;
  if (span < 1e-9) {
    const pad = Math.max(Math.abs(min) * 0.001, 1e-4);
    min -= pad;
    max += pad;
    span = max - min;
  }
  const pad = span * 0.08;
  return { low: min - pad, high: max + pad, reference };
}

type PriceRangeMode = Parameters<typeof toScale>[1];

/** Memoized envelope cache keyed on the visible mapping (or pan-invariant spacing). */
export class EnvelopeCache {
  private key = '';
  private cached: PixelEnvelope | null = null;
  private virtualKey = '';
  private virtualCached: VirtualEnvelope | null = null;

  get(params: EnvelopeParams): PixelEnvelope {
    const key = [
      params.bars.length,
      params.firstVisibleIndex.toFixed(6),
      params.barSpacing.toFixed(6),
      params.plotLeft,
      params.columns,
      params.startIndex,
      params.endIndex,
    ].join('|');
    if (this.cached && this.key === key) return this.cached;
    const envelope = buildPixelEnvelope(params);
    this.cached = envelope;
    this.key = key;
    return envelope;
  }

  getVirtual(bars: readonly Bar[], barSpacing: number, version: number): VirtualEnvelope {
    const key = `${version}|${bars.length}|${barSpacing.toFixed(6)}|${bars[0]?.time ?? 0}|${bars[bars.length - 1]?.time ?? 0}`;
    if (this.virtualCached && this.virtualKey === key) return this.virtualCached;
    const envelope = buildVirtualEnvelope(bars, barSpacing);
    this.virtualCached = envelope;
    this.virtualKey = key;
    return envelope;
  }

  clear(): void {
    this.cached = null;
    this.key = '';
    this.virtualCached = null;
    this.virtualKey = '';
  }
}