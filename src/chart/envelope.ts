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
  /** Allocated typed-array capacity; buffers are reused across zoom steps. */
  readonly capacity: number;
}

/** One level of the min/max envelope pyramid (each cell covers barsPerCell bars). */
export interface EnvelopeLevel {
  readonly barsPerCell: number;
  readonly columns: number;
  /** Allocated typed-array capacity; tail appends reuse buffers until growth is needed. */
  readonly capacity: number;
  readonly low: Float64Array;
  readonly high: Float64Array;
  readonly open: Float64Array;
  readonly close: Float64Array;
  readonly volume: Float64Array;
}

type MutableLevel = { -readonly [K in keyof EnvelopeLevel]: EnvelopeLevel[K] };
type MutableVirtual = { -readonly [K in keyof VirtualEnvelope]: VirtualEnvelope[K] };

function copyFloats(source: Float64Array, capacity: number): Float64Array {
  const next = new Float64Array(capacity);
  next.set(source, 0);
  return next;
}

function growLevel(level: EnvelopeLevel, needed: number): MutableLevel {
  const capacity = Math.max(needed, level.capacity * 2, 64);
  return {
    barsPerCell: level.barsPerCell,
    columns: level.columns,
    capacity,
    low: copyFloats(level.low, capacity),
    high: copyFloats(level.high, capacity),
    open: copyFloats(level.open, capacity),
    close: copyFloats(level.close, capacity),
    volume: copyFloats(level.volume, capacity),
  };
}

function mergeCell(level: MutableLevel, previous: EnvelopeLevel, cell: number): void {
  const left = 2 * cell;
  const right = left + 1;
  const hasRight = right < previous.columns;
  level.low[cell] = hasRight ? Math.min(previous.low[left]!, previous.low[right]!) : previous.low[left]!;
  level.high[cell] = hasRight ? Math.max(previous.high[left]!, previous.high[right]!) : previous.high[left]!;
  level.open[cell] = previous.open[left]!;
  level.close[cell] = hasRight ? previous.close[right]! : previous.close[left]!;
  level.volume[cell] = previous.volume[left]! + (hasRight ? previous.volume[right]! : 0);
}

function targetLevelForSpacing(spacing: number): number {
  return Math.max(0, Math.min(20, Math.floor(Math.log2(1 / spacing))));
}

/** Builds level 0 (one cell per bar) or merges adjacent cells from the previous level. */
export function buildEnvelopeLevel(
  bars: readonly Bar[],
  barsPerCell: number,
  previous?: EnvelopeLevel,
): EnvelopeLevel {
  if (barsPerCell <= 1 || !previous) {
    const columns = bars.length;
    const low = new Float64Array(columns);
    const high = new Float64Array(columns);
    const open = new Float64Array(columns);
    const close = new Float64Array(columns);
    const volume = new Float64Array(columns);
    for (let i = 0; i < columns; i++) {
      const bar = bars[i]!;
      low[i] = bar.low;
      high[i] = bar.high;
      open[i] = bar.open;
      close[i] = bar.close;
      volume[i] = bar.volume;
    }
    return { barsPerCell: 1, columns, capacity: columns, low, high, open, close, volume };
  }
  const columns = Math.ceil(previous.columns / 2);
  const capacity = Math.max(columns, previous.capacity >> 1);
  const level: MutableLevel = {
    barsPerCell: previous.barsPerCell * 2,
    columns,
    capacity,
    low: new Float64Array(capacity),
    high: new Float64Array(capacity),
    open: new Float64Array(capacity),
    close: new Float64Array(capacity),
    volume: new Float64Array(capacity),
  };
  for (let c = 0; c < columns; c++) mergeCell(level, previous, c);
  return level;
}

/** Builds a pan-invariant envelope directly from bars (used by exact envelope tests). */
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
  return { columns, capacity: columns, barSpacing, low, high, open, close, volume, filled };
}

/** Virtual column index corresponding to a screen pixel column. */
export function virtualColumnAt(env: VirtualEnvelope, screenColumn: number, offset: number): number {
  return Math.max(0, Math.min(env.columns - 1, Math.round(screenColumn - offset)));
}

type PriceRangeMode = Parameters<typeof toScale>[1];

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
  const linear = mode === 'regular';
  for (let col = 0; col < width; col++) {
    const v = virtualColumnAt(env, col, offset);
    if (env.filled[v] !== 1) continue;
    const lo = linear ? env.low[v]! : toScale(env.low[v]!, mode, reference);
    const hi = linear ? env.high[v]! : toScale(env.high[v]!, mode, reference);
    if (lo < min) min = lo;
    if (hi > max) max = hi;
  }
  if (plots.length > 0) {
    const step = Math.max(1, Math.ceil(1 / env.barSpacing));
    const start = Math.max(0, Math.floor(firstVisibleIndex));
    const end = Math.ceil(firstVisibleIndex + plotWidth / env.barSpacing);
    for (const plot of plots) {
      for (let i = start; i <= Math.min(end, plot.values.length - 1); i += step) {
        const val = plot.values[i];
        if (val === null || val === undefined || !Number.isFinite(val)) continue;
        const s = linear ? val : toScale(val, mode, reference);
        if (s < min) min = s;
        if (s > max) max = s;
        const v2 = plot.values2?.[i];
        if (v2 !== undefined && v2 !== null && Number.isFinite(v2)) {
          const w = linear ? v2 : toScale(v2, mode, reference);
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

/**
 * Memoized envelope cache. For >1 bar/pixel, a built-once envelope pyramid lets
 * both pan and zoom rebuild per-pixel envelopes in O(visible pixels) instead of
 * rescanning all bars on every frame.
 */
export class EnvelopeCache {
  private key = '';
  private cached: PixelEnvelope | null = null;
  private virtualKey = '';
  private virtualCached: VirtualEnvelope | null = null;
  private pyramidKey = '';
  private pyramid: MutableLevel[] = [];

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

  getVirtual(bars: readonly Bar[], barSpacing: number, version: number, tag = ''): VirtualEnvelope {
    const key = this.virtualKeyOf(bars, barSpacing, version, tag);
    if (this.virtualCached && this.virtualKey === key) return this.virtualCached;
    const spacing = Math.max(0.0001, Math.min(1, barSpacing));
    const columns = Math.max(1, Math.ceil(bars.length * spacing) + 2);
    const capacity = Math.max(columns, this.virtualCached?.capacity ?? Math.ceil(columns * 1.25) + 64);
    const reuse = this.virtualCached;
    const canReuse = reuse !== null && reuse.capacity >= columns;
    const low = canReuse ? reuse.low : new Float64Array(capacity);
    const high = canReuse ? reuse.high : new Float64Array(capacity);
    const open = canReuse ? reuse.open : new Float64Array(capacity);
    const close = canReuse ? reuse.close : new Float64Array(capacity);
    const volume = canReuse ? reuse.volume : new Float64Array(capacity);
    const filled = canReuse ? reuse.filled : new Uint8Array(capacity);
    low.fill(Infinity, 0, columns);
    high.fill(-Infinity, 0, columns);
    open.fill(0, 0, columns);
    close.fill(0, 0, columns);
    volume.fill(0, 0, columns);
    filled.fill(0, 0, columns);

    const level = this.levelFor(bars, version, tag, spacing);
    this.accumulateVirtualColumns(level, spacing, low, high, open, close, volume, filled, columns);
    const envelope: VirtualEnvelope = { columns, capacity, barSpacing: spacing, low, high, open, close, volume, filled };
    this.virtualCached = envelope;
    this.virtualKey = key;
    return envelope;
  }

  /**
   * Incrementally refreshes the cached pyramid tail and the last virtual columns after
   * an in-place forming-bar replacement or a single closed-bar append. Returns false
   * when the cache is cold or structurally incompatible (caller falls back to a full build).
   * Typed-array identities are preserved so autoscale and rendering stay O(1) in bar count.
   */
  updateTail(bars: readonly Bar[], barSpacing: number, version: number, tag = ''): boolean {
    if (bars.length === 0 || this.pyramid.length === 0) return false;
    const parts = this.pyramidKey ? this.pyramidKey.split('|') : [];
    const previousLength = Number(parts[2]);
    if (parts[0] !== String(version) || parts[1] !== tag || parts[3] !== String(bars[0]?.time ?? 0)) return false;
    if (bars.length !== previousLength && bars.length !== previousLength + 1) return false;

    for (let l = 0; l < this.pyramid.length; l++) {
      let level = this.pyramid[l]!;
      const previous = l > 0 ? this.pyramid[l - 1]! : null;
      const needed = l === 0 ? bars.length : Math.ceil(previous!.columns / 2);
      if (needed > level.capacity) {
        level = growLevel(level, needed);
        this.pyramid[l] = level;
      }
      level.columns = needed;
      if (l === 0) {
        for (let cell = Math.max(0, bars.length - 2); cell < bars.length; cell++) {
          const bar = bars[cell]!;
          level.low[cell] = bar.low;
          level.high[cell] = bar.high;
          level.open[cell] = bar.open;
          level.close[cell] = bar.close;
          level.volume[cell] = bar.volume;
        }
      } else {
        for (let cell = Math.max(0, needed - 2); cell < needed; cell++) {
          mergeCell(level, previous!, cell);
        }
      }
    }
    this.pyramidKey = this.pyramidKeyOf(bars, version, tag);

    const env = this.virtualCached;
    const expectedKey = this.virtualKeyOf(bars, barSpacing, version, tag);
    const previousKey = `${parts[0]}|${parts[1]}|${parts[2]}|${barSpacing.toFixed(6)}|${parts[3]}|${parts[4]}`;
    if (env && (this.virtualKey === expectedKey || this.virtualKey === previousKey)) {
      const spacing = env.barSpacing;
      const neededColumns = Math.max(1, Math.ceil(bars.length * spacing) + 2);
      if (neededColumns > env.capacity) return false;
      const level = this.pyramid[targetLevelForSpacing(spacing)];
      if (!level) return false;
      const mutable = env as MutableVirtual;
      const cellsPerColumn = level.barsPerCell * spacing;
      const maxColumn = neededColumns - 1;
      const lastCellColumn = Math.max(0, Math.min(maxColumn, Math.floor((level.columns - 1) / cellsPerColumn)));
      const firstColumn = Math.max(0, lastCellColumn - 2);
      for (let col = firstColumn; col <= maxColumn; col++) {
        env.low[col] = Infinity;
        env.high[col] = -Infinity;
        env.open[col] = 0;
        env.close[col] = 0;
        env.volume[col] = 0;
        env.filled[col] = 0;
      }
      const firstCell = Math.max(0, Math.floor(firstColumn * cellsPerColumn) - 1);
      for (let cell = firstCell; cell < level.columns; cell++) {
        const col = Math.max(0, Math.min(maxColumn, Math.floor(cell / cellsPerColumn)));
        if (col < firstColumn) continue;
        const lo = level.low[cell]!;
        const hi = level.high[cell]!;
        if (env.filled[col] === 0) {
          env.filled[col] = 1;
          env.low[col] = lo;
          env.high[col] = hi;
          env.open[col] = level.open[cell]!;
          env.close[col] = level.close[cell]!;
          env.volume[col] = level.volume[cell]!;
        } else {
          if (lo < env.low[col]!) env.low[col] = lo;
          if (hi > env.high[col]!) env.high[col] = hi;
          env.close[col] = level.close[cell]!;
          env.volume[col] = env.volume[col]! + level.volume[cell]!;
        }
      }
      mutable.columns = neededColumns;
      this.virtualKey = expectedKey;
    }
    // The per-pixel envelope (rarely used) is keyed without version; drop it without
    // touching the pyramid or virtual envelope.
    this.cached = null;
    this.key = '';
    return true;
  }

  clear(): void {
    this.cached = null;
    this.key = '';
    this.virtualCached = null;
    this.virtualKey = '';
    this.pyramid = [];
    this.pyramidKey = '';
  }

  private pyramidKeyOf(bars: readonly Bar[], version: number, tag: string): string {
    return `${version}|${tag}|${bars.length}|${bars[0]?.time ?? 0}|${bars[bars.length - 1]?.time ?? 0}`;
  }

  private virtualKeyOf(bars: readonly Bar[], barSpacing: number, version: number, tag: string): string {
    return `${version}|${tag}|${bars.length}|${barSpacing.toFixed(6)}|${bars[0]?.time ?? 0}|${bars[bars.length - 1]?.time ?? 0}`;
  }

  private accumulateVirtualColumns(
    level: EnvelopeLevel,
    spacing: number,
    low: Float64Array,
    high: Float64Array,
    open: Float64Array,
    close: Float64Array,
    volume: Float64Array,
    filled: Uint8Array,
    columns: number,
  ): void {
    const cellsPerColumn = level.barsPerCell * spacing;
    const maxColumn = columns - 1;
    for (let cell = 0; cell < level.columns; cell++) {
      const col = Math.max(0, Math.min(maxColumn, Math.floor(cell / cellsPerColumn)));
      const lo = level.low[cell]!;
      const hi = level.high[cell]!;
      if (filled[col] === 0) {
        filled[col] = 1;
        low[col] = lo;
        high[col] = hi;
        open[col] = level.open[cell]!;
        close[col] = level.close[cell]!;
        volume[col] = level.volume[cell]!;
      } else {
        if (lo < low[col]!) low[col] = lo;
        if (hi > high[col]!) high[col] = hi;
        close[col] = level.close[cell]!;
        volume[col] = volume[col]! + level.volume[cell]!;
      }
    }
  }

  private levelFor(bars: readonly Bar[], version: number, tag: string, spacing: number): EnvelopeLevel {
    const pyramidKey = this.pyramidKeyOf(bars, version, tag);
    if (this.pyramidKey !== pyramidKey) {
      this.pyramid = [];
      this.pyramidKey = pyramidKey;
    }
    const targetLevel = targetLevelForSpacing(spacing);
    while (this.pyramid.length <= targetLevel) {
      const previous = this.pyramid.length > 0 ? this.pyramid[this.pyramid.length - 1] : undefined;
      this.pyramid.push(buildEnvelopeLevel(bars, 1 << this.pyramid.length, previous) as MutableLevel);
    }
    return this.pyramid[targetLevel]!;
  }
}
