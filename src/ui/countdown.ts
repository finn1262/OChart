import type { AnyTimeframe, Bar } from '../shared/types.js';
import { bucketEndMs, bucketOpenMs } from '../data/timeframes.js';

/**
 * Bar-close countdown helpers (pure, no DOM).
 *
 * The countdown is derived only from the forming bar's UTC bucket open time, the
 * active timeframe and the wall clock. Closed bars never produce a countdown, and
 * count-based timeframes (ticks, ranges) have no wall-clock end.
 */

export const COUNTDOWN_INACTIVE_LABEL = '—';

export interface BarCountdown {
  /** UTC epoch milliseconds of the bucket's exclusive end. */
  readonly endsAt: number;
  /** Milliseconds left until close, clamped to [0, totalMs]. */
  readonly remainingMs: number;
  /** Full bucket duration in milliseconds. */
  readonly totalMs: number;
  /** Display label: MM:SS, H:MM:SS or Dd HH:MM:SS. */
  readonly label: string;
}

/** Formats a countdown duration, rounding up to whole seconds so 00:00 means closed. */
export function formatCountdown(remainingMs: number): string {
  const ms = Number.isFinite(remainingMs) ? Math.max(0, remainingMs) : 0;
  const totalSeconds = Math.max(0, Math.ceil(ms / 1000));
  const days = Math.floor(totalSeconds / 86_400);
  const hours = Math.floor((totalSeconds % 86_400) / 3_600);
  const minutes = Math.floor((totalSeconds % 3_600) / 60);
  const seconds = totalSeconds % 60;
  const two = (value: number): string => String(value).padStart(2, '0');
  if (days > 0) return `${days}d ${two(hours)}:${two(minutes)}:${two(seconds)}`;
  if (hours > 0) return `${hours}:${two(minutes)}:${two(seconds)}`;
  return `${two(minutes)}:${two(seconds)}`;
}

/**
 * Exclusive close time (UTC ms) for the bucket containing `openMs`.
 * Returns null for ticks/ranges (no wall-clock close). Monthly and multi-month
 * buckets end on the first day of the following calendar month (UTC), weekly
 * buckets after 7 days and day/hour/minute/second buckets after their duration.
 */
export function barCloseMs(openMs: number, timeframe: AnyTimeframe): number | null {
  if (!Number.isFinite(openMs)) return null;
  if (timeframe.unit === 'ticks' || timeframe.unit === 'ranges') return null;
  if (!Number.isFinite(timeframe.value) || timeframe.value <= 0) return null;
  try {
    return bucketEndMs(bucketOpenMs(openMs, timeframe), timeframe);
  } catch {
    return null;
  }
}

/**
 * Countdown for a forming bar, or null when the bar is closed/absent or the
 * timeframe has no wall-clock close. `nowMs` before the bucket open clamps to the
 * full duration; after the bucket close clamps to 00:00 (never negative or wrapped).
 */
export function barCountdown(
  bar: Pick<Bar, 'time' | 'forming'> | null | undefined,
  timeframe: AnyTimeframe,
  nowMs: number,
): BarCountdown | null {
  if (!bar || bar.forming !== true) return null;
  if (!Number.isFinite(nowMs) || !Number.isFinite(bar.time)) return null;
  if (timeframe.unit === 'ticks' || timeframe.unit === 'ranges') return null;
  let alignedOpen: number;
  let endsAt: number;
  try {
    alignedOpen = bucketOpenMs(bar.time, timeframe);
    endsAt = bucketEndMs(alignedOpen, timeframe);
  } catch {
    return null;
  }
  const totalMs = endsAt - alignedOpen;
  if (!Number.isFinite(totalMs) || totalMs <= 0) return null;
  const remainingMs = Math.min(Math.max(endsAt - nowMs, 0), totalMs);
  return { endsAt, remainingMs, totalMs, label: formatCountdown(remainingMs) };
}

/** Convenience display helper: formatted label or the explicit inactive dash. */
export function countdownDisplay(
  bar: Pick<Bar, 'time' | 'forming'> | null | undefined,
  timeframe: AnyTimeframe,
  nowMs: number,
): { readonly active: boolean; readonly label: string; readonly endsAt: number | null } {
  const state = barCountdown(bar, timeframe, nowMs);
  return state === null
    ? { active: false, label: COUNTDOWN_INACTIVE_LABEL, endsAt: null }
    : { active: true, label: state.label, endsAt: state.endsAt };
}
