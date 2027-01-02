import type { AnyTimeframe, RangeTimeframe, Timeframe, TimeframeUnit } from '../shared/types.js';
export type { AnyTimeframe, RangeTimeframe };

/** Milliseconds in one UTC day. */
export const DAY_MS = 86_400_000;
/** Milliseconds in one week. */
export const WEEK_MS = 7 * DAY_MS;
/** Epoch offset of Monday 00:00 UTC (1970-01-05), the default weekly bucket anchor. */
export const MONDAY_OFFSET_MS = 4 * DAY_MS;

/**
 * Venue-specific calendar anchor for day/week/month buckets.
 * Intraday buckets (seconds/minutes/hours) are always UTC-aligned.
 */
export interface BucketAnchor {
  /** Venue local time minus UTC in ms (OKX +8h, Deribit daily -8h). Defaults to 0 (UTC). */
  readonly timezoneOffsetMs?: number;
  /** Weekly bucket phase in shifted-local epoch ms. Defaults to Monday 00:00 UTC (MONDAY_OFFSET_MS); Kraken weekly is 0 (Thursday 00:00 UTC). */
  readonly weekAnchorMs?: number;
}

/**
 * Inclusive min/max custom interval bounds shared by the data layer and UI.
 * Both parsers enforce these limits so a preset accepted in the menu can always
 * be aggregated by the data engine.
 */
export const TIMEFRAME_BOUNDS: Readonly<Record<TimeframeUnit, { readonly min: number; readonly max: number }>> = Object.freeze({
  ticks: { min: 1, max: 1000 },
  seconds: { min: 1, max: 45 },
  minutes: { min: 1, max: 45 },
  hours: { min: 1, max: 4 },
  days: { min: 1, max: 365 },
  weeks: { min: 1, max: 52 },
  months: { min: 1, max: 12 },
});

const MAX_VALUE: Record<TimeframeUnit, number> = {
  ticks: TIMEFRAME_BOUNDS.ticks.max,
  seconds: TIMEFRAME_BOUNDS.seconds.max,
  minutes: TIMEFRAME_BOUNDS.minutes.max,
  hours: TIMEFRAME_BOUNDS.hours.max,
  days: TIMEFRAME_BOUNDS.days.max,
  weeks: TIMEFRAME_BOUNDS.weeks.max,
  months: TIMEFRAME_BOUNDS.months.max,
};

/** Inclusive bounds for range-bar size in minimum price ticks (1R..1000R). */
export const RANGE_BOUNDS = Object.freeze({ min: 1, max: 1000 });

/**
 * Separate count-based range-bar identity (1R..1000R). Deliberately NOT a
 * `Timeframe`: range bars have no UTC bucket and are built only from raw trades,
 * so keeping the type distinct prevents accidental use in UTC-bucket APIs.
 *
 * `value` is the range threshold in minimum price ticks; the effective price
 * distance from the bar's open is `value * minTick` (default `minTick = 1`).
 */
/** Narrows a timeframe to a trade-derived range timeframe. */
export function isRangeTimeframe(timeframe: AnyTimeframe): timeframe is RangeTimeframe {
  return timeframe.unit === 'ranges';
}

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
  H: 'hours',
};

/** Throws for malformed timeframe strings or values outside the supported preset ranges. */
export function parseTimeframe(input: string): Timeframe {
  const tf = tryParseTimeframe(input);
  if (!tf) throw new Error(`Invalid timeframe: ${input}`);
  return tf;
}

/** Returns null instead of throwing for malformed or out-of-range timeframe strings. */
export function tryParseTimeframe(input: string): Timeframe | null {
  const match = /^([1-9]\d*)([TsmhDWMH])$/.exec(input.trim());
  if (!match) return null;
  const value = Number(match[1]);
  const unit = PARSE_SUFFIX[match[2] ?? ''];
  if (!unit || !Number.isSafeInteger(value) || value < TIMEFRAME_BOUNDS[unit].min || value > MAX_VALUE[unit]) return null;
  return Object.freeze({ id: `${value}${FORMAT_UNIT[unit]}`, value, unit });
}

/** Canonical display identifier, for example `15m`, `1D`, `100T`. */
export function formatTimeframe(timeframe: AnyTimeframe): string {
  return isRangeTimeframe(timeframe)
    ? formatRangeTimeframe(timeframe)
    : `${timeframe.value}${FORMAT_UNIT[timeframe.unit]}`;
}

/**
 * Duration in milliseconds for fixed-duration timeframes.
 * Returns null for count-based units (ticks, ranges) and calendar months.
 */
export function timeframeMs(timeframe: AnyTimeframe): number | null {
  switch (timeframe.unit) {
    case 'ranges': return null;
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

function anchorFor(timeframe: AnyTimeframe, anchor?: BucketAnchor): { readonly tz: number; readonly weekAnchor: number } {
  const calendar = timeframe.unit === 'days' || timeframe.unit === 'weeks' || timeframe.unit === 'months';
  const tz = calendar ? (anchor?.timezoneOffsetMs ?? 0) : 0;
  if (!Number.isFinite(tz)) throw new Error('Bucket anchor offset must be finite');
  const weekAnchor = anchor?.weekAnchorMs ?? MONDAY_OFFSET_MS;
  if (!Number.isFinite(weekAnchor)) throw new Error('Week bucket anchor must be finite');
  return { tz, weekAnchor };
}

/**
 * UTC-aligned bucket open time (epoch ms) containing `time`.
 * Days open at midnight; weeks open Monday 00:00 UTC by default; months at the
 * first day of the aligned calendar month in UTC. A venue `anchor` shifts
 * day/week/month boundaries to the venue's local calendar (for example OKX
 * daily candles open 16:00 UTC = 00:00 UTC+8) or sets a venue-specific weekly
 * phase (Kraken weekly candles open Thursday 00:00 UTC).
 * Count-based units (ticks, ranges) have no UTC bucket and throw.
 */
export function bucketOpenMs(time: number, timeframe: AnyTimeframe, anchor?: BucketAnchor): number {
  if (!Number.isFinite(time)) throw new Error('Time must be finite');
  if (isRangeTimeframe(timeframe)) throw new Error(`Timeframe ${formatRangeTimeframe(timeframe)} has no UTC-aligned bucket`);
  switch (timeframe.unit) {
    case 'ticks':
      throw new Error(`Timeframe ${formatTimeframe(timeframe)} has no UTC-aligned bucket`);
    case 'seconds':
    case 'minutes':
    case 'hours': {
      const ms = timeframeMs(timeframe);
      if (ms === null) throw new Error('Invalid fixed timeframe');
      return floorDiv(time, ms) * ms;
    }
    case 'days':
    case 'weeks': {
      const ms = timeframeMs(timeframe);
      if (ms === null) throw new Error('Invalid fixed timeframe');
      const { tz, weekAnchor } = anchorFor(timeframe, anchor);
      const shifted = time + tz;
      if (timeframe.unit === 'weeks') return floorDiv(shifted - weekAnchor, ms) * ms + weekAnchor - tz;
      return floorDiv(shifted, ms) * ms - tz;
    }
    case 'months': {
      const { tz } = anchorFor(timeframe, anchor);
      const shifted = time + tz;
      const date = new Date(shifted);
      if (Number.isNaN(date.getTime())) throw new Error('Time out of Date range');
      const monthIndex = date.getUTCFullYear() * 12 + date.getUTCMonth();
      const aligned = floorDiv(monthIndex, timeframe.value) * timeframe.value;
      const year = Math.floor(aligned / 12);
      const month = aligned % 12;
      const open = Date.UTC(year, month, 1);
      if (!Number.isFinite(open)) throw new Error('Time out of Date range');
      return open - tz;
    }
  }
}

/** Exclusive end of the bucket starting at `openMs` (epoch ms). */
export function bucketEndMs(openMs: number, timeframe: AnyTimeframe, anchor?: BucketAnchor): number {
  const start = bucketOpenMs(openMs, timeframe, anchor);
  if (start !== openMs) throw new Error('Bucket open is not aligned');
  switch (timeframe.unit) {
    case 'ticks':
      throw new Error(`Timeframe ${formatTimeframe(timeframe)} has no UTC-aligned bucket`);
    case 'months': {
      const { tz } = anchorFor(timeframe, anchor);
      const date = new Date(start + tz);
      return Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + timeframe.value, 1) - tz;
    }
    default: {
      const ms = timeframeMs(timeframe);
      if (ms === null) throw new Error('Invalid fixed timeframe');
      return start + ms;
    }
  }
}

/** Every UTC-aligned bucket open in `[startMs, endMs)`. */
export function bucketOpens(startMs: number, endMs: number, timeframe: AnyTimeframe, limit = 100_000, anchor?: BucketAnchor): number[] {
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs > endMs) {
    throw new Error('Invalid bucket range');
  }
  if (timeframe.unit === 'ticks' || timeframe.unit === 'ranges') {
    throw new Error(`Timeframe ${formatTimeframe(timeframe)} has no UTC-aligned bucket`);
  }
  const opens: number[] = [];
  let current = bucketOpenMs(startMs, timeframe, anchor);
  while (current < endMs && opens.length < limit) {
    opens.push(current);
    current = bucketEndMs(current, timeframe, anchor);
  }
  return opens;
}

/** Parses a range-bar identifier (1R..1000R), or returns null when malformed/out of bounds. */
export function parseRangeTimeframe(input: string): RangeTimeframe | null {
  const match = /^([1-9]\d*)R$/.exec(input.trim());
  if (!match) return null;
  const value = Number(match[1]);
  if (!Number.isSafeInteger(value) || value < RANGE_BOUNDS.min || value > RANGE_BOUNDS.max) return null;
  return Object.freeze({ id: `${value}R`, value, unit: 'ranges' });
}

/** Canonical display identifier for a range timeframe, e.g. `10R`. */
export function formatRangeTimeframe(timeframe: RangeTimeframe): string {
  return `${timeframe.value}R`;
}

/** Range-bar presets exposed by the UI. */
export const RANGE_PRESETS: readonly RangeTimeframe[] = Object.freeze(
  [1, 2, 5, 10, 25, 50, 100, 250, 500, 1000].map((value) => parseRangeTimeframe(`${value}R`) as RangeTimeframe),
);
export const TIMEFRAME_PRESETS: readonly Timeframe[] = Object.freeze([
  '1T', '10T', '100T', '1000T',
  '1s', '5s', '10s', '15s', '30s', '45s',
  '1m', '3m', '5m', '10m', '15m', '30m', '45m',
  '1h', '2h', '3h', '4h',
  '1D', '1W', '1M', '3M', '6M', '12M',
].map(parseTimeframe));