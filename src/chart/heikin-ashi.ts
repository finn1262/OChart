import type { Bar } from '../shared/types.js';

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
    const haClose = (bar.open + bar.high + bar.low + bar.close) / 4;
    const haOpen: number = prevOpen === null || prevClose === null
      ? (bar.open + bar.close) / 2
      : (prevOpen + prevClose) / 2;
    const haHigh = Math.max(bar.high, haOpen, haClose);
    const haLow = Math.min(bar.low, haOpen, haClose);
    result.push({
      time: bar.time,
      open: haOpen,
      high: haHigh,
      low: haLow,
      close: haClose,
      volume: bar.volume,
      ...(bar.forming === true ? { forming: true } : {}),
    });
    prevOpen = haOpen;
    prevClose = haClose;
  }
  return result;
}