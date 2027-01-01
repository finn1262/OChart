import type { Bar } from '../shared/types.js';

/** Pure live-bar update and quote helpers that avoid copying large bar arrays. */

export const MAX_BARS = 200000;
export const LIVE_TRIM_CHUNK = 1024;

export interface LiveBarResult {
  readonly changed: boolean;
  readonly applied: 'replaced' | 'appended' | 'ignored';
  readonly trimmed: number;
}

export interface PriceQuote {
  readonly lastPrice: number;
  readonly changePercent?: number;
}

export function isFiniteBar(bar: Bar): boolean {
  return Number.isFinite(bar.time) && Number.isFinite(bar.open) &&
    Number.isFinite(bar.high) && Number.isFinite(bar.low) &&
    Number.isFinite(bar.close) && Number.isFinite(bar.volume);
}

function sameBar(a: Bar, b: Bar): boolean {
  return a.time === b.time && a.open === b.open && a.high === b.high &&
    a.low === b.low && a.close === b.close && a.volume === b.volume &&
    Boolean(a.forming) === Boolean(b.forming);
}

/**
 * Mutates the shell-owned bar buffer in place: replaces the forming bar or appends
 * a strictly newer bar. Trims old bars in chunks so steady ticks stay O(1).
 */
export function applyLiveBar(bars: Bar[], bar: Bar, maxBars = MAX_BARS): LiveBarResult {
  if (!isFiniteBar(bar)) return { changed: false, applied: 'ignored', trimmed: 0 };
  const last = bars[bars.length - 1];
  if (last) {
    if (bar.time < last.time) return { changed: false, applied: 'ignored', trimmed: 0 };
    if (bar.time === last.time) {
      if (sameBar(last, bar)) return { changed: false, applied: 'ignored', trimmed: 0 };
      bars[bars.length - 1] = bar;
      return { changed: true, applied: 'replaced', trimmed: 0 };
    }
  }
  bars.push(bar);
  let trimmed = 0;
  if (bars.length > maxBars + LIVE_TRIM_CHUNK) {
    trimmed = bars.length - maxBars;
    bars.splice(0, trimmed);
  }
  return { changed: true, applied: 'appended', trimmed };
}

export function quoteFromBars(bars: readonly Bar[]): PriceQuote | null {
  const last = bars[bars.length - 1];
  if (!last || !Number.isFinite(last.close)) return null;
  const previous = bars[bars.length - 2];
  if (previous && Number.isFinite(previous.close) && previous.close > 0) {
    return {
      lastPrice: last.close,
      changePercent: ((last.close - previous.close) / previous.close) * 100,
    };
  }
  return { lastPrice: last.close };
}
