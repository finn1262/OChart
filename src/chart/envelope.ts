import type { Bar, Plot, PriceScaleMode } from '../shared/types.js';
import { finishPriceRange, toScale, type PriceRange } from './scales.js';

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

interface RangeAggregate {
  readonly low: number;
  readonly high: number;
  readonly open: number;
  readonly close: number;
  readonly volume: number;
}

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

/**
 * First bar index whose virtual column (floor(index * barSpacing)) is at least column.
 * The linear estimate is corrected against the floating-point floor so grouping matches
 * buildVirtualEnvelope exactly for every bar.
 */
function columnStartBar(column: number, spacing: number, length: number): number {
  if (column <= 0 || length <= 0) return 0;
  let index = Math.min(length, Math.max(0, Math.ceil(column / spacing)));
  while (index > 0 && Math.floor((index - 1) * spacing) >= column) index--;
  while (index < length && Math.floor(index * spacing) < column) index++;
  return index;
}

/**
 * Virtual envelope column at a plot-relative pixel column, or -1 when that pixel has no
 * aggregated data. Virtual column v holds bars whose floor(i * barSpacing) === v; sampling
 * at the pixel centre keeps every aggregated column within half a pixel of TimeMapper.
 * Out-of-range columns are never clamped to the last data column.
 */
export function virtualColumnAt(
  env: VirtualEnvelope,
  plotColumn: number,
  firstVisibleIndex: number,
): number {
  if (!Number.isFinite(plotColumn) || !Number.isFinite(firstVisibleIndex)) return -1;
  const v = Math.floor(firstVisibleIndex * env.barSpacing + plotColumn + 0.5);
  if (v < 0 || v >= env.columns) return -1;
  return env.filled[v] === 1 ? v : -1;
}

/**
 * Fits a price range from pre-aggregated bar extrema plus optional plots sampled at the
 * same stride the renderer draws them. Shares finishPriceRange padding with fitPriceRange
 * so envelope-mode autoscale equals direct fit for the same visible slice.
 */
export function fitPriceRangeFromExtrema(
  lowPrice: number,
  highPrice: number,
  reference: number,
  mode: PriceScaleMode,
  plots: readonly Plot[] = [],
  startIndex = 0,
  endIndex = Number.MAX_SAFE_INTEGER,
  step = 1,
): PriceRange {
  const hasBars = Number.isFinite(lowPrice) && Number.isFinite(highPrice);
  let min = hasBars ? toScale(lowPrice, mode, reference) : Infinity;
  let max = hasBars ? toScale(highPrice, mode, reference) : -Infinity;
  const stride = Math.max(1, Math.floor(step));
  const first = Math.max(0, startIndex);
  for (const plot of plots) {
    const limit = Math.min(endIndex, plot.values.length - 1);
    for (let i = first; i <= limit; i += stride) {
      const value = plot.values[i];
      if (value === null || value === undefined || !Number.isFinite(value)) continue;
      const s = toScale(value, mode, reference);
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
  return finishPriceRange(min, max, mode, reference);
}

/**
 * Memoized envelope cache. For >1 bar/pixel, a built-once envelope pyramid lets
 * both pan and zoom rebuild per-pixel envelopes in O(visible columns + pyramid cells)
 * instead of rescanning all bars on every frame.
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

    const length = bars.length;
    if (length > 0) {
      this.ensureLevels(bars, version, tag, maxLevelForSpacing(length, spacing));
    }
    let start = 0;
    for (let col = 0; col < columns; col++) {
      const end = columnStartBar(col + 1, spacing, length);
      if (start < end) {
        const agg = this.aggregateRange(start, end);
        low[col] = agg!.low;
        high[col] = agg!.high;
        open[col] = agg!.open;
        close[col] = agg!.close;
        volume[col] = agg!.volume;
        filled[col] = 1;
      } else {
        low[col] = Infinity;
        high[col] = -Infinity;
        open[col] = 0;
        close[col] = 0;
        volume[col] = 0;
        filled[col] = 0;
      }
      start = end;
    }
    const envelope: VirtualEnvelope = { columns, capacity, barSpacing: spacing, low, high, open, close, volume, filled };
    this.virtualCached = envelope;
    this.virtualKey = key;
    return envelope;
  }

  /**
   * Exact raw-price extreme of bars in [startIndex, endIndex] from the pyramid in
   * O(log bar range) cells, used by envelope-mode autoscale to fit the visible slice.
   */
  rangeExtrema(
    bars: readonly Bar[],
    version: number,
    tag: string,
    startIndex: number,
    endIndex: number,
  ): { readonly low: number; readonly high: number } {
    const length = bars.length;
    const start = Math.max(0, Math.min(length, Math.floor(startIndex)));
    const endInclusive = Math.min(length - 1, Math.ceil(endIndex));
    if (length === 0 || start > endInclusive) return { low: Infinity, high: -Infinity };
    const endExclusive = endInclusive + 1;
    const maxLevel = 31 - Math.clz32(endExclusive - start);
    this.ensureLevels(bars, version, tag, maxLevel);
    const agg = this.aggregateRange(start, endExclusive)!;
    return { low: agg.low, high: agg.high };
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
      const length = bars.length;
      const maxLevel = maxLevelForSpacing(length, spacing);
      while (this.pyramid.length <= maxLevel) {
        const previous = this.pyramid.length > 0 ? this.pyramid[this.pyramid.length - 1]! : undefined;
        this.pyramid.push(buildEnvelopeLevel(bars, 1 << this.pyramid.length, previous) as MutableLevel);
      }
      const mutable = env as MutableVirtual;
      const lastDataColumn = Math.max(0, Math.floor((length - 1) * spacing));
      const firstColumn = Math.max(0, Math.min(neededColumns - 1, lastDataColumn - 2));
      let start = columnStartBar(firstColumn, spacing, length);
      for (let col = firstColumn; col < neededColumns; col++) {
        const end = columnStartBar(col + 1, spacing, length);
        if (start < end) {
          const agg = this.aggregateRange(start, end);
          env.low[col] = agg!.low;
          env.high[col] = agg!.high;
          env.open[col] = agg!.open;
          env.close[col] = agg!.close;
          env.volume[col] = agg!.volume;
          env.filled[col] = 1;
        } else {
          env.low[col] = Infinity;
          env.high[col] = -Infinity;
          env.open[col] = 0;
          env.close[col] = 0;
          env.volume[col] = 0;
          env.filled[col] = 0;
        }
        start = end;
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

  /** Aggregates an arbitrary aligned range of bars into one ordered cell result. */
  private aggregateRange(start: number, endExclusive: number): RangeAggregate | null {
    if (start >= endExclusive || this.pyramid.length === 0) return null;
    let low = Infinity;
    let high = -Infinity;
    let open = 0;
    let close = 0;
    let volume = 0;
    let index = start;
    while (index < endExclusive) {
      let maxByAlign: number;
      if (index === 0) {
        maxByAlign = 30;
      } else {
        let bits = index;
        maxByAlign = 0;
        while ((bits & 1) === 0) {
          bits >>>= 1;
          maxByAlign++;
        }
      }
      const remaining = endExclusive - index;
      const maxByLength = 31 - Math.clz32(remaining);
      const levelIndex = Math.min(maxByAlign, maxByLength, this.pyramid.length - 1);
      const level = this.pyramid[levelIndex]!;
      const cell = index >>> levelIndex;
      const lo = level.low[cell]!;
      const hi = level.high[cell]!;
      if (index === start) {
        low = lo;
        high = hi;
        open = level.open[cell]!;
      } else {
        if (lo < low) low = lo;
        if (hi > high) high = hi;
      }
      close = level.close[cell]!;
      volume += level.volume[cell]!;
      index += 1 << levelIndex;
    }
    return { low, high, open, close, volume };
  }

  private ensureLevels(bars: readonly Bar[], version: number, tag: string, maxLevel: number): void {
    const pyramidKey = this.pyramidKeyOf(bars, version, tag);
    if (this.pyramidKey !== pyramidKey) {
      this.pyramid = [];
      this.pyramidKey = pyramidKey;
    }
    while (this.pyramid.length <= maxLevel) {
      const previous = this.pyramid.length > 0 ? this.pyramid[this.pyramid.length - 1] : undefined;
      this.pyramid.push(buildEnvelopeLevel(bars, 1 << this.pyramid.length, previous) as MutableLevel);
    }
  }
}

/** Pyramid level needed to decompose one virtual column of bars with power-of-two cells. */
function maxLevelForSpacing(length: number, spacing: number): number {
  const maxBars = Math.min(length, Math.ceil(1 / spacing) + 1);
  return maxBars > 0 ? 31 - Math.clz32(maxBars) : 0;
}
