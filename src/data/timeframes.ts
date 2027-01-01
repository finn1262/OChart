import type { Timeframe, TimeframeUnit } from '../shared/types.js';

/** Milliseconds in one UTC day. */
export const DAY_MS = 86_400_000;
/** Milliseconds in one epoch-aligned week (Thursday 00:00 UTC). */
export const WEEK_MS = 7 * DAY_MS;

const MAX_VALUE: Record<TimeframeUnit, number> = {
  ticks: 1000,
  seconds: 45,
  minutes: 45,
  hours: 4,
  days: 365,
  weeks: 52,
  months: 12,
};

const FORMAT_UNIT: Record<TimeframeUnit, string> = {
  ticks: 'T',
  seconds: 's',
  minutes: 'm',
  hours: 'h',
  days: 'D',
  weeks: 'W',
  months: 'M',
};

const PARSE_SUFFIX: Readonly<Record<string, TimeframeUnit>> = {
  T: 'ticks',
  s: 'seconds',
  m: 'minutes',
  h: 'hours',
  D: 'days',
  W: 'weeks',
  M: 'months',
};

/** Throws for malformed timeframe strings or values outside the supported preset ranges. */
export function parseTimeframe(input: string): Timeframe {
  const tf = tryParseTimeframe(input);
  if (!tf) throw new Error(`Invalid timeframe: ${input}`);
  return tf;
}

/** Returns null instead of throwing for malformed or out-of-range timeframe strings. */
export function tryParseTimeframe(input: string): Timeframe | null {
  const match = /^([1-9]\d*)([TsmhDWM])$/.exec(input.trim());
  if (!match) return null;
  const value = Number(match[1]);
  const unit = PARSE_SUFFIX[match[2] ?? ''];
  if (!unit || !Number.isSafeInteger(value) || value < 1 || value > MAX_VALUE[unit]) return null;
  return Object.freeze({ id: `${value}${FORMAT_UNIT[unit]}`, value, unit });
}

/** Canonical display identifier, for example `15m`, `1D`, `100T`. */
export function formatTimeframe(timeframe: Timeframe): string {
  return `${timeframe.value}${FORMAT_UNIT[timeframe.unit]}`;
}

/**
 * Duration in milliseconds for fixed-duration timeframes.
 * Returns null for count-based units (ticks, ranges) and calendar months.
 */
export function timeframeMs(timeframe: Timeframe): number | null {
  switch (timeframe.unit) {
    case 'seconds': return timeframe.value * 1000;
    case 'minutes': return timeframe.value * 60_000;
    case 'hours': return timeframe.value * 3_600_000;
    case 'days': return timeframe.value * DAY_MS;
    case 'weeks': return timeframe.value * WEEK_MS;
    case 'months':
    case 'ticks': return null;
  }
}

function floorDiv(value: number, divisor: number): number {
  return Math.floor(value / divisor);
}

/**
 * UTC-aligned bucket open time (epoch ms) containing `time`.
 * Days open at UTC midnight; weeks at epoch-aligned Thursdays 00:00 UTC;
 * months at the first day of the aligned calendar month in UTC.
 * Count-based units (ticks, ranges) have no UTC bucket and throw.
 */
export function bucketOpenMs(time: number, timeframe: Timeframe): number {
  if (!Number.isFinite(time)) throw new Error('Time must be finite');
  switch (timeframe.unit) {
    case 'ticks':
      throw new Error(`Timeframe ${formatTimeframe(timeframe)} has no UTC-aligned bucket`);
    case 'seconds':
    case 'minutes':
    case 'hours':
    case 'days':
    case 'weeks': {
      const ms = timeframeMs(timeframe);
      if (ms === null) throw new Error('Invalid fixed timeframe');
      return floorDiv(time, ms) * ms;
    }
    case 'months': {
      const date = new Date(time);
      if (Number.isNaN(date.getTime())) throw new Error('Time out of Date range');
      const monthIndex = date.getUTCFullYear() * 12 + date.getUTCMonth();
      const aligned = floorDiv(monthIndex, timeframe.value) * timeframe.value;
      return Date.UTC(Math.floor(aligned / 12), aligned % 12, 1);
    }
  }
}

/** Exclusive end of the bucket starting at `openMs` (epoch ms). */
export function bucketEndMs(openMs: number, timeframe: Timeframe): number {
  const start = bucketOpenMs(openMs, timeframe);
  if (start !== openMs) throw new Error('Bucket open is not aligned');
  switch (timeframe.unit) {
    case 'ticks':
      throw new Error(`Timeframe ${formatTimeframe(timeframe)} has no UTC-aligned bucket`);
    case 'months': {
      const date = new Date(start);
      return Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + timeframe.value, 1);
    }
    default: {
      const ms = timeframeMs(timeframe);
      if (ms === null) throw new Error('Invalid fixed timeframe');
      return start + ms;
    }
  }
}

/** Every UTC-aligned bucket open in `[startMs, endMs)`. */
export function bucketOpens(startMs: number, endMs: number, timeframe: Timeframe, limit = 100_000): number[] {
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs > endMs) {
    throw new Error('Invalid bucket range');
  }
  if (timeframe.unit === 'ticks') {
    throw new Error(`Timeframe ${formatTimeframe(timeframe)} has no UTC-aligned bucket`);
  }
  const opens: number[] = [];
  let current = bucketOpenMs(startMs, timeframe);
  while (current < endMs && opens.length < limit) {
    opens.push(current);
    current = bucketEndMs(current, timeframe);
  }
  return opens;
}

/** Standard timeframe presets exposed by the UI. */
export const TIMEFRAME_PRESETS: readonly Timeframe[] = Object.freeze([
  '1T', '10T', '100T', '1000T',
  '1s', '5s', '10s', '15s', '30s', '45s',
  '1m', '3m', '5m', '10m', '15m', '30m', '45m',
  '1h', '2h', '3h', '4h',
  '1D', '1W', '1M', '3M', '6M', '12M',
].map(parseTimeframe));