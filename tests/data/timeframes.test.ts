import { describe, expect, it } from 'vitest';
import {
  bucketEndMs, bucketOpenMs, bucketOpens, formatRangeTimeframe, formatTimeframe, parseRangeTimeframe,
  parseTimeframe, RANGE_PRESETS, TIMEFRAME_BOUNDS, TIMEFRAME_PRESETS, timeframeMs, tryParseTimeframe,
} from '../../src/data/timeframes.js';
import type { TimeframeUnit } from '../../src/shared/types.js';
import type { Bar } from '../../src/shared/types.js';
import { aggregateRangeBars, DataValidationError, LiveBarAggregator, LiveTickAggregator } from '../../src/data/aggregation.js';
import {
  FAVOURITES_STORAGE_KEY, loadFavouriteTimeframes, parseTimeframe as parseUiTimeframe,
  saveFavouriteTimeframes, TIMEFRAME_PRESETS as UI_PRESETS, toDataTimeframe, toggleFavouriteTimeframe,
} from '../../src/ui/timeframes.js';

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

  it('aligns weeks to Monday 00:00 UTC and supports venue anchors', () => {
    const t = Date.UTC(2023, 10, 14, 22, 13, 20);
    const open = bucketOpenMs(t, parseTimeframe('1W'));
    expect(new Date(open).getUTCDay()).toBe(1);
    expect(new Date(open).getUTCHours()).toBe(0);
    expect(open).toBe(Date.UTC(2023, 10, 13));
    expect(bucketEndMs(open, parseTimeframe('1W'))).toBe(Date.UTC(2023, 10, 20));
    // OKX daily/weekly/monthly buckets open at 00:00 UTC+8 = 16:00 UTC the previous day.
    const okx = { timezoneOffsetMs: 8 * 3_600_000 };
    expect(bucketOpenMs(Date.UTC(2023, 10, 14, 22), parseTimeframe('1D'), okx)).toBe(Date.UTC(2023, 10, 14, 16));
    expect(bucketOpenMs(Date.UTC(2023, 10, 15, 0), parseTimeframe('1W'), okx)).toBe(Date.UTC(2023, 10, 12, 16));
    expect(bucketOpenMs(Date.UTC(2023, 10, 15, 0), parseTimeframe('1M'), okx)).toBe(Date.UTC(2023, 9, 31, 16));
    // Kraken weekly opens Thursday 00:00 UTC.
    const kraken = { weekAnchorMs: 0 };
    expect(bucketOpenMs(Date.UTC(2023, 10, 14, 22), parseTimeframe('1W'), kraken)).toBe(Date.UTC(2023, 10, 9));
    // Deribit daily opens 08:00 UTC (UTC-8 local midnight).
    const deribit = { timezoneOffsetMs: -8 * 3_600_000 };
    expect(bucketOpenMs(Date.UTC(2023, 10, 14, 12), parseTimeframe('1D'), deribit)).toBe(Date.UTC(2023, 10, 14, 8));
    expect(bucketEndMs(Date.UTC(2023, 10, 14, 8), parseTimeframe('1D'), deribit)).toBe(Date.UTC(2023, 10, 15, 8));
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
describe('range timeframes and custom interval bounds', () => {
  it('parses 1R..1000R as a distinct range identity', () => {
    expect(parseRangeTimeframe('1R')).toEqual({ id: '1R', value: 1, unit: 'ranges' });
    expect(parseRangeTimeframe('1000R')).toEqual({ id: '1000R', value: 1000, unit: 'ranges' });
    expect(parseRangeTimeframe(' 25R ')).toEqual({ id: '25R', value: 25, unit: 'ranges' });
    expect(formatRangeTimeframe(parseRangeTimeframe('10R') as never)).toBe('10R');
    for (const bad of ['0R', '1001R', '1r', '1m', '1.5R', 'R1', '']) {
      expect(parseRangeTimeframe(bad)).toBeNull();
    }
    expect(RANGE_PRESETS.length).toBeGreaterThan(5);
    // Range identity is not a Timeframe and has no UTC bucket.
    expect(TIMEFRAME_PRESETS.some((tf) => tf.unit === 'ranges')).toBe(false);
  });

  it('shares per-unit custom bounds with the UI parser', () => {
    for (const tf of Object.values(UI_PRESETS).flat()) {
      expect(tryParseTimeframe(tf.id)).not.toBeNull();
      expect(tryParseTimeframe(toDataTimeframe(tf).id)).not.toBeNull();
    }
    for (const unit of Object.keys(TIMEFRAME_BOUNDS) as TimeframeUnit[]) {
      const { min, max } = TIMEFRAME_BOUNDS[unit];
      const suffix = unit === 'hours' ? 'H' : { ticks: 'T', seconds: 's', minutes: 'm', days: 'D', weeks: 'W', months: 'M' }[unit];
      expect(parseUiTimeframe(`${min}${suffix}`)).not.toBeNull();
      expect(parseUiTimeframe(`${max}${suffix}`)).not.toBeNull();
      expect(parseUiTimeframe(`${max + 1}${suffix}`)).toBeNull();
      expect(tryParseTimeframe(`${max + 1}${suffix}`)).toBeNull();
    }
    expect(tryParseTimeframe('4H')?.unit).toBe('hours');
    expect(toDataTimeframe({ id: '4H', value: 4, unit: 'hours' }).id).toBe('4h');
  });
});
describe('range bar and live tick aggregation', () => {
  it('builds range bars from raw trades with a forming tail and unique ascending times', () => {
    const trades = [
      { time: 1000, price: 100, size: 1 },
      { time: 1001, price: 100.5, size: 2 },
      { time: 1001, price: 101, size: 3 }, // reaches +1.0 from open -> closes bar 1
      { time: 1001, price: 100, size: 1 }, // -1.0 from bar 2 open -> closes bar 2 at same ms (nudged)
      { time: 1002, price: 100.25, size: 1 }, // forming
    ];
    const result = aggregateRangeBars(trades, parseRangeTimeframe('2R') as never, { minTick: 0.5 });
    expect(result.closed).toHaveLength(2);
    expect(result.closed[0]).toEqual({ time: 1000, open: 100, high: 101, low: 100, close: 101, volume: 6 });
    expect(result.closed[1]).toEqual({ time: 1001, open: 101, high: 101, low: 100, close: 100, volume: 4 });
    expect(result.forming).toEqual({ time: 1002, open: 100, high: 100.25, low: 100, close: 100.25, volume: 2, forming: true });    for (let i = 1; i < result.closed.length; i++) {
      expect((result.closed[i] as Bar).time).toBeGreaterThan((result.closed[i - 1] as Bar).time);
    }
  });

  it('rejects malformed trades, unsorted trades and invalid minTick', () => {
    const tf = parseRangeTimeframe('5R') as never;
    expect(aggregateRangeBars([], tf).closed).toEqual([]);
    expect(() => aggregateRangeBars([{ time: 2, price: 100, size: 1 }, { time: 1, price: 100, size: 1 }], tf)).toThrow(DataValidationError);
    expect(() => aggregateRangeBars([{ time: 1, price: Number.NaN, size: 1 }], tf)).toThrow(DataValidationError);
    expect(() => aggregateRangeBars([{ time: 1, price: 100, size: 1 }], tf, { minTick: 0 })).toThrow(/minTick/);
  });

  it('aggregates live trades into tick bars without rewriting closed history', () => {
    const agg = new LiveTickAggregator(parseTimeframe('2T'));
    expect(agg.pushTrade({ time: 10, price: 100, size: 1 })).toEqual([]);
    expect(agg.forming).toEqual({ time: 10, open: 100, high: 100, low: 100, close: 100, volume: 1, forming: true });
    const first = agg.pushTrade({ time: 11, price: 102, size: 2 });
    expect(first).toEqual([{ time: 10, open: 100, high: 102, low: 100, close: 102, volume: 3 }]);
    expect(agg.forming).toBeNull();
    expect(agg.pushTrade({ time: 9, price: 999, size: 1 })).toEqual([]); // late trade dropped
    expect(agg.pushTrade({ time: 12, price: 50, size: 1 })).toEqual([]);
    expect(agg.pushTrade({ time: 13, price: 51, size: 1 })).toEqual([{ time: 12, open: 50, high: 51, low: 50, close: 51, volume: 2 }]);
    expect(agg.lastClosedBarTime).toBe(12);
    expect(() => new LiveTickAggregator(parseTimeframe('1m'))).toThrow(/tick timeframe/);
  });
});
describe('favourite interval storage helpers', () => {
  it('normalizes, toggles and persists starred intervals with corrupt-entry quarantine', () => {
    const data: Record<string, string> = {};
    const store = {
      getItem: (key: string): string | null => data[key] ?? null,
      setItem: (key: string, value: string): void => { data[key] = value; },
    };
    expect(loadFavouriteTimeframes(store)).toEqual(['1m', '5m', '15m', '1H', '1D']);
    data[FAVOURITES_STORAGE_KEY] = '{"broken":true}';
    expect(loadFavouriteTimeframes(store)).toEqual(['1m', '5m', '15m', '1H', '1D']);

    const saved = saveFavouriteTimeframes(['1m', '1m', '1000R', 'bad', '4H', '1001T'], store);
    expect(saved).toEqual(['1m', '1000R', '4H']);
    expect(loadFavouriteTimeframes(store)).toEqual(saved);
    expect(toggleFavouriteTimeframe(saved, '4H')).toEqual(['1m', '1000R']);
    expect(toggleFavouriteTimeframe(saved, '15s')).toEqual(['1m', '1000R', '4H', '15s']);
    expect(saveFavouriteTimeframes([], store)).toEqual([]);
    expect(loadFavouriteTimeframes(store)).toEqual([]);
  });

  it('falls back to defaults when storage throws', () => {
    const broken = {
      getItem: (): string | null => { throw new Error('blocked'); },
      setItem: (): void => { throw new Error('blocked'); },
    };
    expect(loadFavouriteTimeframes(broken)).toEqual(['1m', '5m', '15m', '1H', '1D']);
    expect(saveFavouriteTimeframes(['1m'], broken)).toEqual(['1m']);
  });
});
describe('closed-input guard for LiveBarAggregator', () => {
  it('rejects forming bars just like aggregateBars', () => {
    const agg = new LiveBarAggregator(parseTimeframe('5m'), parseTimeframe('1m'));
    const forming: Bar = { time: 0, open: 100, high: 101, low: 99, close: 100, volume: 1, forming: true };
    expect(() => agg.push(forming)).toThrow(DataValidationError);
    expect(agg.push({ ...forming, forming: false })).toHaveLength(1);
  });
});