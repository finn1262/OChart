import { describe, expect, it } from 'vitest';
import { TIMEFRAME_PRESETS, formatInterval, formatTimeframe, parseInterval, parseTimeframe, sameTimeframe } from '../../src/ui/timeframes.js';

describe('timeframe presets and parsing', () => {
  it('provides tick, second, minute, hour and higher presets', () => {
    expect(TIMEFRAME_PRESETS.ticks.length).toBeGreaterThan(0);
    expect(TIMEFRAME_PRESETS.seconds.length).toBeGreaterThan(0);
    expect(TIMEFRAME_PRESETS.minutes.length).toBeGreaterThan(0);
    expect(TIMEFRAME_PRESETS.hours.length).toBeGreaterThan(0);
    expect(TIMEFRAME_PRESETS.higher.length).toBeGreaterThan(0);
    expect(formatTimeframe({ id: '', value: 5, unit: 'minutes' })).toBe('5m');
  });

  it('parses all supported units', () => {
    expect(parseTimeframe('100T')).toEqual({ id: '100T', value: 100, unit: 'ticks' });
    expect(parseTimeframe('15s')).toEqual({ id: '15s', value: 15, unit: 'seconds' });
    expect(parseTimeframe('5m')).toEqual({ id: '5m', value: 5, unit: 'minutes' });
    expect(parseTimeframe('4H')).toEqual({ id: '4H', value: 4, unit: 'hours' });
    expect(parseTimeframe('1D')).toEqual({ id: '1D', value: 1, unit: 'days' });
    expect(parseTimeframe('1W')).toEqual({ id: '1W', value: 1, unit: 'weeks' });
    expect(parseTimeframe('3M')).toEqual({ id: '3M', value: 3, unit: 'months' });
  });

  it('rejects malformed or out-of-range intervals', () => {
    expect(parseTimeframe('')).toBeNull();
    expect(parseTimeframe('0m')).toBeNull();
    expect(parseTimeframe('1001m')).toBeNull();
    expect(parseTimeframe('5x')).toBeNull();
    expect(parseTimeframe('1.5m')).toBeNull();
  });

  it('compares timeframe value and unit', () => {
    expect(sameTimeframe({ id: 'a', value: 5, unit: 'minutes' }, { id: 'b', value: 5, unit: 'minutes' })).toBe(true);
    expect(sameTimeframe({ id: 'a', value: 5, unit: 'minutes' }, { id: 'b', value: 5, unit: 'hours' })).toBe(false);
    expect(sameTimeframe({ id: '10R', value: 10, unit: 'ranges' }, { id: '10R', value: 10, unit: 'ranges' })).toBe(true);
    expect(sameTimeframe({ id: '10R', value: 10, unit: 'ranges' }, { id: '10T', value: 10, unit: 'ticks' })).toBe(false);
  });

  it('parses and formats range intervals alongside standard ones', () => {
    expect(parseInterval('10R')).toEqual({ id: '10R', value: 10, unit: 'ranges' });
    expect(parseInterval('1000R')).toEqual({ id: '1000R', value: 1000, unit: 'ranges' });
    expect(parseInterval('1001R')).toBeNull();
    expect(formatInterval(parseInterval('25R') as never)).toBe('25R');
    expect(formatInterval(parseTimeframe('1m') as never)).toBe('1m');
  });
});
