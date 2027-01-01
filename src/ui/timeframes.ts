import type { Timeframe, TimeframeUnit } from '../shared/types.js';

/** Pure timeframe presets and custom interval parsing. */

const SUFFIX: Readonly<Record<string, TimeframeUnit>> = {
  T: 'ticks', t: 'ticks',
  s: 'seconds', S: 'seconds',
  m: 'minutes',
  M: 'months',
  H: 'hours', h: 'hours',
  D: 'days', d: 'days',
  W: 'weeks', w: 'weeks',
};

const LABEL: Readonly<Record<TimeframeUnit, string>> = {
  ticks: 'T',
  seconds: 's',
  minutes: 'm',
  hours: 'H',
  days: 'D',
  weeks: 'W',
  months: 'M',
};

function tf(value: number, unit: TimeframeUnit): Timeframe {
  return { id: formatTimeframe({ id: '', value, unit }), value, unit };
}

export const TIMEFRAME_PRESETS: Readonly<Record<'ticks' | 'seconds' | 'minutes' | 'hours' | 'higher', readonly Timeframe[]>> = {
  ticks: [tf(1, 'ticks'), tf(10, 'ticks'), tf(100, 'ticks'), tf(1000, 'ticks')],
  seconds: [tf(1, 'seconds'), tf(5, 'seconds'), tf(10, 'seconds'), tf(15, 'seconds'), tf(30, 'seconds'), tf(45, 'seconds')],
  minutes: [tf(1, 'minutes'), tf(3, 'minutes'), tf(5, 'minutes'), tf(15, 'minutes'), tf(30, 'minutes'), tf(45, 'minutes')],
  hours: [tf(1, 'hours'), tf(2, 'hours'), tf(4, 'hours'), tf(6, 'hours'), tf(12, 'hours')],
  higher: [tf(1, 'days'), tf(3, 'days'), tf(1, 'weeks'), tf(1, 'months'), tf(3, 'months')],
};

export function formatTimeframe(timeframe: Timeframe): string {
  return `${timeframe.value}${LABEL[timeframe.unit]}`;
}

/** Accepts e.g. 1T, 15s, 5m, 4H, 1D, 1W, 3M. Returns null on malformed input. */
export function parseTimeframe(text: string): Timeframe | null {
  const match = /^\s*(\d+)\s*([TtSsMmHhDdWw])\s*$/.exec(text);
  if (!match) return null;
  const value = Number(match[1]);
  const suffix = match[2];
  if (!Number.isSafeInteger(value) || value < 1 || value > 1000 || !suffix) return null;
  const unit = SUFFIX[suffix];
  if (!unit) return null;
  const result: Timeframe = { id: '', value, unit };
  return { ...result, id: formatTimeframe(result) };
}

export function sameTimeframe(a: Timeframe, b: Timeframe): boolean {
  return a.value === b.value && a.unit === b.unit;
}
