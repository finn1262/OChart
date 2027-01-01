import { describe, expect, it } from 'vitest';
import {
  bucketEndMs, bucketOpenMs, bucketOpens, formatTimeframe, parseTimeframe,
  TIMEFRAME_PRESETS, timeframeMs, tryParseTimeframe,
} from '../../src/data/timeframes.js';

describe('timeframes', () => {
  it('parses and formats all standard presets', () => {
    expect(TIMEFRAME_PRESETS.length).toBeGreaterThan(20);
    for (const tf of TIMEFRAME_PRESETS) {
      expect(formatTimeframe(parseTimeframe(formatTimeframe(tf)))).toBe(formatTimeframe(tf));
    }
    expect(parseTimeframe('1T')).toEqual({ id: '1T', value: 1, unit: 'ticks' });
    expect(parseTimeframe('1000T')).toEqual({ id: '1000T', value: 1000, unit: 'ticks' });
    expect(parseTimeframe('45s')).toEqual({ id: '45s', value: 45, unit: 'seconds' });
    expect(parseTimeframe('45m')).toEqual({ id: '45m', value: 45, unit: 'minutes' });
    expect(parseTimeframe('4h')).toEqual({ id: '4h', value: 4, unit: 'hours' });
    expect(parseTimeframe('1D')).toEqual({ id: '1D', value: 1, unit: 'days' });
    expect(parseTimeframe('1W')).toEqual({ id: '1W', value: 1, unit: 'weeks' });
    expect(parseTimeframe('1M')).toEqual({ id: '1M', value: 1, unit: 'months' });
    expect(parseTimeframe('12M')).toEqual({ id: '12M', value: 12, unit: 'months' });
  });

  it('distinguishes lowercase minutes from uppercase months', () => {
    expect(parseTimeframe('1m').unit).toBe('minutes');
    expect(parseTimeframe('1M').unit).toBe('months');
    expect(parseTimeframe('15m').unit).toBe('minutes');
  });

  it('rejects malformed and out-of-range timeframes', () => {
    for (const bad of ['', '0m', '46m', '46s', '5h', '13M', '1001T', '1x', 'm1', '-1m', '1.5m']) {
      expect(tryParseTimeframe(bad)).toBeNull();
      expect(() => parseTimeframe(bad)).toThrow(/Invalid timeframe/);
    }
  });

  it('aligns days at UTC midnight', () => {
    const t = Date.UTC(2023, 10, 14, 22, 13, 20, 777);
    const open = bucketOpenMs(t, parseTimeframe('1D'));
    expect(open).toBe(Date.UTC(2023, 10, 14));
    expect(new Date(open).getUTCHours()).toBe(0);
    expect(bucketEndMs(open, parseTimeframe('1D'))).toBe(Date.UTC(2023, 10, 15));
  });

  it('aligns weeks to epoch Thursdays 00:00 UTC', () => {
    const t = Date.UTC(2023, 10, 14, 22, 13, 20);
    const open = bucketOpenMs(t, parseTimeframe('1W'));
    expect(new Date(open).getUTCDay()).toBe(4);
    expect(new Date(open).getUTCHours()).toBe(0);
    expect(open).toBe(Date.UTC(2023, 10, 9));
    expect(bucketEndMs(open, parseTimeframe('1W'))).toBe(Date.UTC(2023, 10, 16));
  });

  it('aligns months to calendar UTC boundaries', () => {
    const t = Date.UTC(2023, 4, 17, 8, 0);
    expect(bucketOpenMs(t, parseTimeframe('1M'))).toBe(Date.UTC(2023, 4, 1));
    expect(bucketOpenMs(t, parseTimeframe('3M'))).toBe(Date.UTC(2023, 3, 1));
    expect(bucketEndMs(Date.UTC(2023, 3, 1), parseTimeframe('3M'))).toBe(Date.UTC(2023, 6, 1));
  });

  it('enumerates complete UTC-aligned bucket opens', () => {
    const opens = bucketOpens(Date.UTC(2023, 0, 1, 0, 10), Date.UTC(2023, 0, 1, 1, 10), parseTimeframe('15m'));
    expect(opens).toEqual([
      Date.UTC(2023, 0, 1, 0, 0),
      Date.UTC(2023, 0, 1, 0, 15),
      Date.UTC(2023, 0, 1, 0, 30),
      Date.UTC(2023, 0, 1, 0, 45),
      Date.UTC(2023, 0, 1, 1, 0),
    ]);
  });

  it('has no UTC bucket for tick timeframes', () => {
    expect(timeframeMs(parseTimeframe('10T'))).toBeNull();
    expect(() => bucketOpenMs(1700000000000, parseTimeframe('10T'))).toThrow(/no UTC-aligned bucket/);
    expect(() => bucketOpens(0, 1000, parseTimeframe('1T'))).toThrow(/no UTC-aligned bucket/);
  });
});