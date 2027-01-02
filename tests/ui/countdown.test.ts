import { describe, expect, it } from 'vitest';
import type { AnyTimeframe, Bar, RangeTimeframe, Timeframe } from '../../src/shared/types.js';
import {
  COUNTDOWN_INACTIVE_LABEL, barCloseMs, barCountdown, countdownDisplay, formatCountdown,
} from '../../src/ui/countdown.js';
import { bucketEndMs, bucketOpenMs } from '../../src/data/timeframes.js';

const tf = (value: number, unit: Timeframe['unit']): Timeframe => ({ id: `${value}${unit}`, value, unit });
const range = (value: number): RangeTimeframe => ({ id: `${value}R`, value, unit: 'ranges' });

function forming(openMs: number): Bar {
  return { time: openMs, open: 100, high: 101, low: 99, close: 100.5, volume: 10, forming: true };
}

function closed(openMs: number): Bar {
  return { time: openMs, open: 100, high: 101, low: 99, close: 100.5, volume: 10 };
}

describe('formatCountdown', () => {
  it('formats sub-hour durations as MM:SS, rounding up so 00:00 means closed', () => {
    expect(formatCountdown(0)).toBe('00:00');
    expect(formatCountdown(1)).toBe('00:01');
    expect(formatCountdown(999)).toBe('00:01');
    expect(formatCountdown(1000)).toBe('00:01');
    expect(formatCountdown(151_000)).toBe('02:31');
    expect(formatCountdown(59_999)).toBe('01:00');
    expect(formatCountdown(3_599_000)).toBe('59:59');
    expect(formatCountdown(3_599_999)).toBe('1:00:00');
    expect(formatCountdown(3_600_000)).toBe('1:00:00');
  });

  it('formats hours and days with zero padding on trailing units', () => {
    expect(formatCountdown(3_661_000)).toBe('1:01:01');
    expect(formatCountdown(86_399_000)).toBe('23:59:59');
    expect(formatCountdown(86_400_000)).toBe('1d 00:00:00');
    expect(formatCountdown(2 * 86_400_000 + 3_600_000 + 60_000 + 5_000)).toBe('2d 01:01:05');
  });

  it('never emits negative or NaN values', () => {
    expect(formatCountdown(-5000)).toBe('00:00');
    expect(formatCountdown(Number.NaN)).toBe('00:00');
    expect(formatCountdown(Number.POSITIVE_INFINITY)).toBe('00:00');
  });
});

describe('barCloseMs', () => {
  it('computes fixed-duration ends from the UTC bucket open', () => {
    const t0 = Date.UTC(2027, 0, 2, 12, 0, 0);
    expect(barCloseMs(t0, tf(1, 'seconds'))).toBe(t0 + 1000);
    expect(barCloseMs(t0, tf(15, 'minutes'))).toBe(t0 + 15 * 60_000);
    expect(barCloseMs(t0, tf(4, 'hours'))).toBe(t0 + 4 * 3_600_000);
    expect(barCloseMs(t0 + 30_000, tf(1, 'minutes'))).toBe(t0 + 60_000);
    const thursday = Date.UTC(2027, 0, 7);
    expect(barCloseMs(thursday, tf(1, 'weeks'))).toBe(thursday + 7 * 86_400_000);
    expect(barCloseMs(t0, tf(1, 'days'))).toBe(Date.UTC(2027, 0, 3));
  });

  it('ends monthly and multi-month buckets on the next calendar boundary (UTC)', () => {
    const jan1 = Date.UTC(2027, 0, 1);
    expect(barCloseMs(jan1, tf(1, 'months'))).toBe(Date.UTC(2027, 1, 1));
    expect(barCloseMs(jan1, tf(3, 'months'))).toBe(Date.UTC(2027, 3, 1));
    // Leap-year February
    const feb1 = Date.UTC(2028, 1, 1);
    expect(barCloseMs(feb1, tf(1, 'months'))).toBe(Date.UTC(2028, 2, 1));
    // Mid-quarter input aligns to the containing quarter
    expect(barCloseMs(Date.UTC(2027, 4, 15), tf(3, 'months'))).toBe(Date.UTC(2027, 6, 1));
    // December rolls into the next year
    expect(barCloseMs(Date.UTC(2027, 11, 1), tf(1, 'months'))).toBe(Date.UTC(2028, 0, 1));
  });

  it('returns null for count-based timeframes and invalid inputs', () => {
    const t0 = Date.UTC(2027, 0, 2);
    expect(barCloseMs(t0, tf(100, 'ticks'))).toBeNull();
    expect(barCloseMs(t0, range(10))).toBeNull();
    expect(barCloseMs(Number.NaN, tf(1, 'minutes'))).toBeNull();
    expect(barCloseMs(t0, tf(0, 'minutes'))).toBeNull();
  });
});

describe('barCountdown', () => {
  const open = Date.UTC(2027, 0, 2, 12, 0, 0);

  it('counts down a 1m forming bar and matches bucket end', () => {
    const state = barCountdown(forming(open), tf(1, 'minutes'), open + 29_000);
    expect(state).not.toBeNull();
    expect(state!.endsAt).toBe(open + 60_000);
    expect(state!.remainingMs).toBe(31_000);
    expect(state!.totalMs).toBe(60_000);
    expect(state!.label).toBe('00:31');
    expect(state!.endsAt).toBe(bucketEndMs(bucketOpenMs(open + 29_000, tf(1, 'minutes')), tf(1, 'minutes')));
  });

  it('shows MM:SS for a forming 5m bar (example 02:31)', () => {
    const state = barCountdown(forming(open), tf(5, 'minutes'), open + 149_000);
    expect(state?.label).toBe('02:31');
    expect(state?.remainingMs).toBe(151_000);
  });

  it('never produces a countdown for closed bars (forming false or undefined)', () => {
    expect(barCountdown(closed(open), tf(1, 'minutes'), open + 1000)).toBeNull();
    expect(barCountdown({ ...forming(open), forming: false }, tf(1, 'minutes'), open + 1000)).toBeNull();
    expect(barCountdown({ time: open, open: 1, high: 1, low: 1, close: 1, volume: 1 }, tf(1, 'minutes'), open + 1000)).toBeNull();
    expect(barCountdown(null, tf(1, 'minutes'), open + 1000)).toBeNull();
    expect(barCountdown(undefined, tf(1, 'minutes'), open + 1000)).toBeNull();
  });

  it('is inactive for ticks and range bars even when flagged forming', () => {
    expect(barCountdown(forming(open), tf(100, 'ticks'), open + 1000)).toBeNull();
    expect(barCountdown(forming(open), range(10), open + 1000)).toBeNull();
    expect(countdownDisplay(forming(open), tf(1, 'ticks'), open + 1000)).toEqual({
      active: false, label: COUNTDOWN_INACTIVE_LABEL, endsAt: null,
    });
  });

  it('handles seconds, hours, days, weeks and months', () => {
    expect(barCountdown(forming(open), tf(1, 'seconds'), open + 250)?.label).toBe('00:01');
    expect(barCountdown(forming(open), tf(1, 'seconds'), open + 999)?.label).toBe('00:01');
    expect(barCountdown(forming(open), tf(1, 'seconds'), open + 1000)?.label).toBe('00:00');
    expect(barCountdown(forming(open), tf(4, 'hours'), open + 3_600_000)?.label).toBe('3:00:00');
    // 1D bucket at UTC midnight: full 24h, then 23:59:59 one second in; noon open has 12h left
    const midnight = Date.UTC(2027, 0, 2);
    expect(barCountdown(forming(midnight), tf(1, 'days'), midnight)?.label).toBe('1d 00:00:00');
    expect(barCountdown(forming(midnight), tf(1, 'days'), midnight + 1000)?.label).toBe('23:59:59');
    expect(barCountdown(forming(open), tf(1, 'days'), open)?.label).toBe('12:00:00');
    const thursday = Date.UTC(2027, 0, 7);
    expect(barCountdown(forming(thursday), tf(1, 'weeks'), thursday + 2 * 86_400_000 + 3_600_000)?.label).toBe('4d 23:00:00');
    const jan1 = Date.UTC(2027, 0, 1);
    expect(barCountdown(forming(jan1), tf(1, 'months'), Date.UTC(2027, 0, 30, 12))?.label).toBe('1d 12:00:00');
    expect(barCountdown(forming(jan1), tf(3, 'months'), jan1)?.label).toBe('90d 00:00:00');
    expect(barCountdown(forming(jan1), tf(3, 'months'), Date.UTC(2027, 2, 31, 23, 59, 30))?.label).toBe('00:30');
    // Leap-year February ends after 29 days
    const feb1 = Date.UTC(2028, 1, 1);
    expect(barCountdown(forming(feb1), tf(1, 'months'), feb1)?.label).toBe('29d 00:00:00');
  });

  it('clamps clock skew and stale forming bars instead of going negative or wrapping', () => {
    const early = barCountdown(forming(open), tf(1, 'minutes'), open - 10_000);
    expect(early?.remainingMs).toBe(60_000);
    expect(early?.label).toBe('01:00');
    const late = barCountdown(forming(open), tf(1, 'minutes'), open + 3 * 60_000);
    expect(late?.remainingMs).toBe(0);
    expect(late?.label).toBe('00:00');
    expect(barCountdown(forming(open), tf(1, 'minutes'), Number.NaN)).toBeNull();
  });

  it('countdownDisplay returns active label or dash', () => {
    expect(countdownDisplay(forming(open), tf(1, 'minutes'), open + 29_000)).toEqual({
      active: true, label: '00:31', endsAt: open + 60_000,
    });
    expect(countdownDisplay(closed(open), tf(1, 'minutes'), open + 29_000).label).toBe(COUNTDOWN_INACTIVE_LABEL);
  });

  it('validates every timeframe unit never throws', () => {
    const units: readonly AnyTimeframe[] = [
      tf(1, 'seconds'), tf(1, 'minutes'), tf(2, 'hours'), tf(1, 'days'), tf(1, 'weeks'),
      tf(1, 'months'), tf(3, 'months'), tf(10, 'ticks'), range(3),
    ];
    for (const timeframe of units) {
      expect(() => barCountdown(forming(open), timeframe, open + 1234)).not.toThrow();
    }
  });
});
