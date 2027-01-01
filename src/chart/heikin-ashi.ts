import type { Bar } from '../shared/types.js';

/** Computes one Heikin Ashi candle from a source bar and the previous HA open/close. */
export function toHeikinAshiBar(
  bar: Bar,
  prevOpen: number | null,
  prevClose: number | null,
): Bar {
  const haClose = (bar.open + bar.high + bar.low + bar.close) / 4;
  const haOpen: number = prevOpen === null || prevClose === null
    ? (bar.open + bar.close) / 2
    : (prevOpen + prevClose) / 2;
  const haHigh = Math.max(bar.high, haOpen, haClose);
  const haLow = Math.min(bar.low, haOpen, haClose);
  return {
    time: bar.time,
    open: haOpen,
    high: haHigh,
    low: haLow,
    close: haClose,
    volume: bar.volume,
    ...(bar.forming === true ? { forming: true } : {}),
  };
}

/**
 * Computes Heikin Ashi candles from source bars without lookahead.
 * HA close = (O+H+L+C)/4, HA open = (prevHAOpen+prevHAClose)/2,
 * HA high = max(H, HAOpen, HAClose), HA low = min(L, HAOpen, HAClose).
 */
export function toHeikinAshi(bars: readonly Bar[]): Bar[] {
  const result: Bar[] = [];
  let prevOpen: number | null = null;
  let prevClose: number | null = null;
  for (const bar of bars) {
    const ha = toHeikinAshiBar(bar, prevOpen, prevClose);
    result.push(ha);
    prevOpen = ha.open;
    prevClose = ha.close;
  }
  return result;
}

/** Refreshes only the tail of an existing HA cache after a forming replace or single append. */
export function updateHeikinAshiTail(haBars: Bar[], sourceBars: readonly Bar[]): boolean {
  const index = sourceBars.length - 1;
  if (index < 0 || (haBars.length !== sourceBars.length && haBars.length !== index)) return false;
  const previous = index > 0 ? haBars[index - 1] : undefined;
  const ha = toHeikinAshiBar(
    sourceBars[index]!,
    index > 0 ? (previous?.open ?? null) : null,
    index > 0 ? (previous?.close ?? null) : null,
  );
  if (haBars.length === sourceBars.length) haBars[index] = ha;
  else haBars.push(ha);
  return true;
}
