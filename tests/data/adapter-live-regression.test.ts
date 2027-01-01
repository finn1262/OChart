import { describe, expect, it, vi } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { createAdapter } from '../../src/data/adapters/index.js';
import { parseTimeframe } from '../../src/data/timeframes.js';
import { createMockBridge } from './helpers.js';

describe('review regressions: live finer-target accumulation', () => {
  it('accumulates native 1m Binance candles into a forming 2m target bucket', async () => {
    vi.useFakeTimers();
    try {
      const mock = createMockBridge();
      const adapter = createAdapter('binance', mock.bridge);
      const bars: Bar[] = [];
      const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('2m'), (b) => bars.push(b), () => undefined);
      await Promise.resolve();
      await Promise.resolve();
      const T0 = 1699999200000;
      const candle = (time: number, open: string, close: string, volume: string) => JSON.stringify({
        e: 'kline', s: 'simbtcusdt',
        k: { t: time, T: time + 59_999, s: 'simbtcusdt', i: '1m', o: open, h: close, l: open, c: close, v: volume, x: false },
      });
      mock.emitStatus(0, 'OPEN');
      mock.emitMessage(0, candle(T0, '100.00', '100.50', '12.5'));
      expect(bars).toHaveLength(1);
      expect(bars[0]).toMatchObject({ time: T0, open: 100, high: 100.5, low: 100, close: 100.5, volume: 12.5, forming: true });

      mock.emitMessage(0, candle(T0 + 60_000, '100.50', '101.50', '15.0'));
      expect(bars).toHaveLength(2);
      expect(bars[1]).toMatchObject({ time: T0, open: 100, high: 101.5, low: 100, close: 101.5, volume: 27.5, forming: true });

      mock.emitMessage(0, candle(T0 + 120_000, '101.50', '102.00', '18.25'));
      expect(bars).toHaveLength(4);
      expect(bars[2]).toMatchObject({ time: T0, open: 100, high: 101.5, low: 100, close: 101.5, volume: 27.5 });
      expect(bars[2]?.forming).toBeUndefined();
      expect(bars[3]).toMatchObject({ time: T0 + 120_000, open: 101.5, high: 102, low: 101.5, close: 102, volume: 18.25, forming: true });
      expect(bars.every((b) => b.time % 120_000 === 0)).toBe(true);
      unsub();
    } finally {
      vi.useRealTimers();
    }
  });
});