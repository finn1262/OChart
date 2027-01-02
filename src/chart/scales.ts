import type { Bar, Plot, PriceScale, PriceScaleMode } from '../shared/types.js';

/** Smallest positive price used when a logarithmic scale encounters non-positive prices. */
export const MIN_LOG_PRICE = 1e-9;

export interface Rect {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
  readonly right: number;
  readonly bottom: number;
}

/** Constructs a Rect with derived right/bottom edges. */
export function makeRect(left: number, top: number, width: number, height: number): Rect {
  return { left, top, width, height, right: left + width, bottom: top + height };
}

export interface PriceRange {
  /** Lower bound in transformed (scale) space. */
  readonly low: number;
  /** Upper bound in transformed (scale) space. */
  readonly high: number;
  /** Base price used by percent and indexed modes. */
  readonly reference: number;
}

/** Transforms a price into the active price-scale coordinate space. */
export function toScale(price: number, mode: PriceScaleMode, reference: number): number {
  if (!Number.isFinite(price)) return 0;
  switch (mode) {
    case 'log':
      return Math.log(Math.max(price, MIN_LOG_PRICE)) / Math.LN10;
    case 'percent':
      return reference === 0 ? 0 : ((price - reference) / reference) * 100;
    case 'indexed':
      return reference === 0 ? 100 : (price / reference) * 100;
    case 'regular':
      return price;
  }
}

/** Inverse of {@link toScale}. */
export function fromScale(value: number, mode: PriceScaleMode, reference: number): number {
  if (!Number.isFinite(value)) return 0;
  switch (mode) {
    case 'log':
      return Math.pow(10, value);
    case 'percent':
      return reference * (1 + value / 100);
    case 'indexed':
      return reference * (value / 100);
    case 'regular':
      return value;
  }
}

/** Chooses the percent/indexed reference from the first visible bar. */
export function scaleReference(bars: readonly Bar[], first: number): number {
  const bar = bars[Math.max(0, Math.min(bars.length - 1, Math.floor(first)))];
  return bar && bar.close > 0 ? bar.close : 1;
}

/** Fits a transformed price range to visible bars (and optional overlay plots). */
export function fitPriceRange(
  bars: readonly Bar[],
  firstIndex: number,
  lastIndex: number,
  scale: PriceScale,
  plots: readonly Plot[] = [],
): PriceRange {
  const reference = scaleReference(bars, firstIndex);
  const start = Math.max(0, Math.floor(firstIndex));
  const end = Math.min(bars.length - 1, Math.ceil(lastIndex));
  let min = Infinity;
  let max = -Infinity;
  for (let i = start; i <= end; i++) {
    const bar = bars[i];
    if (!bar) continue;
    const lo = toScale(Math.min(bar.low, bar.open, bar.close), scale.mode, reference);
    const hi = toScale(Math.max(bar.high, bar.open, bar.close), scale.mode, reference);
    if (lo < min) min = lo;
    if (hi > max) max = hi;
  }
  for (const plot of plots) {
    for (let i = start; i <= Math.min(end, plot.values.length - 1); i++) {
      const value = plot.values[i];
      if (value === null || value === undefined || !Number.isFinite(value)) continue;
      const v = toScale(value, scale.mode, reference);
      if (v < min) min = v;
      if (v > max) max = v;
      const v2 = plot.values2?.[i];
      if (v2 !== undefined && v2 !== null && Number.isFinite(v2)) {
        const w = toScale(v2, scale.mode, reference);
        if (w < min) min = w;
        if (w > max) max = w;
      }
    }
  }
  return finishPriceRange(min, max, scale.mode, reference);
}

/**
 * Applies the shared fallback, degenerate-span guard and 8% padding used by every
 * autoscale path so envelope and direct fits produce identical ranges.
 */
export function finishPriceRange(
  min: number,
  max: number,
  mode: PriceScaleMode,
  reference: number,
): PriceRange {
  let lo = min;
  let hi = max;
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) {
    lo = toScale(0, mode, reference);
    hi = toScale(100, mode, reference);
  }
  let span = hi - lo;
  if (span < 1e-9) {
    const pad = Math.max(Math.abs(lo) * 0.001, 1e-4);
    lo -= pad;
    hi += pad;
    span = hi - lo;
  }
  const pad = span * 0.08;
  return { low: lo - pad, high: hi + pad, reference };
}

/** Pans a price range by a pixel delta, honouring an inverted price axis. */
export function panPriceRange(range: PriceRange, deltaY: number, rect: Rect, invert: boolean): PriceRange {
  const span = range.high - range.low;
  const delta = (deltaY / Math.max(1, rect.height)) * span * (invert ? -1 : 1);
  return { low: range.low + delta, high: range.high + delta, reference: range.reference };
}

/** Scales a price range around the pixel Y anchor, honouring an inverted price axis. */
export function zoomPriceRange(
  range: PriceRange,
  factor: number,
  anchorY: number,
  rect: Rect,
  invert: boolean,
): PriceRange {
  const clamped = Math.max(0.2, Math.min(5, factor));
  const t = (invert ? anchorY - rect.top : rect.bottom - anchorY) / Math.max(1, rect.height);
  const anchor = range.low + t * (range.high - range.low);
  const span = Math.max(1e-9, range.high - range.low) * clamped;
  return { low: anchor - t * span, high: anchor + (1 - t) * span, reference: range.reference };
}

/** Maps between price values and canvas Y pixels for a given scale range and rect. */
export class PriceMapper {
  readonly low: number;
  readonly high: number;
  readonly reference: number;
  readonly mode: PriceScaleMode;
  readonly invert: boolean;
  readonly rect: Rect;

  constructor(rect: Rect, range: PriceRange, scale: PriceScale) {
    this.rect = rect;
    this.low = range.low;
    this.high = range.high;
    this.reference = range.reference;
    this.mode = scale.mode;
    this.invert = scale.invert;
  }

  toScale(price: number): number {
    return toScale(price, this.mode, this.reference);
  }

  fromScale(value: number): number {
    return fromScale(value, this.mode, this.reference);
  }

  /** Scale value at a pixel Y coordinate. */
  scaleAt(y: number): number {
    const t = this.invert
      ? (y - this.rect.top) / Math.max(1, this.rect.height)
      : (this.rect.bottom - y) / Math.max(1, this.rect.height);
    return this.low + t * (this.high - this.low);
  }

  /** Pixel Y for a scale-space value. */
  mapScale(value: number): number {
    const span = this.high - this.low;
    const t = span === 0 ? 0.5 : (value - this.low) / span;
    return this.invert
      ? this.rect.top + t * this.rect.height
      : this.rect.bottom - t * this.rect.height;
  }

  /** Pixel Y for a price. */
  map(price: number): number {
    return this.mapScale(this.toScale(price));
  }

  /** Price at a pixel Y coordinate. */
  unmap(y: number): number {
    return this.fromScale(this.scaleAt(y));
  }

  /** Zooms the visible price range around the scale value under anchorY. */
  zoom(factor: number, anchorY: number): PriceRange {
    return zoomPriceRange(
      { low: this.low, high: this.high, reference: this.reference },
      factor, anchorY, this.rect, this.invert,
    );
  }

  /** Pans the visible price range by deltaY pixels. */
  pan(deltaY: number): PriceRange {
    return panPriceRange(
      { low: this.low, high: this.high, reference: this.reference },
      deltaY, this.rect, this.invert,
    );
  }

  /** Formats a scale-space tick for the price axis. */
  formatTick(value: number): string {
    if (this.mode === 'percent') {
      return `${value >= 0 ? '+' : ''}${value.toFixed(Math.abs(value) < 10 ? 2 : 1)}%`;
    }
    if (this.mode === 'indexed') return value.toFixed(1);
    const price = this.fromScale(value);
    const span = Math.abs(this.fromScale(this.high) - this.fromScale(this.low));
    const decimals = span >= 1000 ? 1 : span >= 10 ? 2 : span >= 0.1 ? 4 : 7;
    return price.toFixed(decimals);
  }
}