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

describe('Phase 1A regressions: trade-derived forming bars and live kline reconciliation', () => {
  it('updates a 2m forming bar on every trade frame and confirms closes from 1m klines', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('binance', mock.bridge);
    const bars: Bar[] = [];
    const statuses: string[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('2m'), (b) => bars.push(b), (s) => statuses.push(s));
    for (let i = 0; i < 6; i++) await Promise.resolve();
    expect(mock.sockets).toHaveLength(2);
    mock.emitStatus(0, 'OPEN');
    mock.emitStatus(1, 'OPEN');
    expect(statuses).toEqual(['LIVE']);

    const T0 = 1699999200000;
    const trade = (time: number, price: string, size: string, id: number) => JSON.stringify({
      e: 'trade', T: time, p: price, q: size, a: id,
    });
    const kline = (time: number, open: string, close: string, volume: string, x: boolean) => JSON.stringify({
      e: 'kline', s: 'simbtcusdt',
      k: { t: time, T: time + 59_999, s: 'simbtcusdt', i: '1m', o: open, h: close, l: open, c: close, v: volume, x },
    });

    // Three trades inside the first native 1m candle update the forming 2m bar immediately.
    mock.emitMessage(1, trade(T0 + 1000, '100.5', '0.25', 1));
    mock.emitMessage(1, trade(T0 + 2000, '101.0', '0.5', 2));
    mock.emitMessage(1, trade(T0 + 1500, '99.5', '0.25', 3));
    expect(bars).toHaveLength(3);
    expect(bars[2]).toMatchObject({
      time: T0, open: 100.5, high: 101, low: 99.5, close: 101, volume: 1, forming: true,
    });

    // Duplicate subscription frame is ignored.
    mock.emitMessage(1, trade(T0 + 2000, '101.0', '0.5', 2));
    expect(bars).toHaveLength(3);

    // First 1m kline closes; trade-derived forming bar remains authoritative for the 2m bucket.
    mock.emitMessage(0, kline(T0, '100', '100.5', '12.5', true));
    expect(bars).toHaveLength(3);

    // Second 1m kline closes and confirms the whole 2m bucket as closed.
    mock.emitMessage(0, kline(T0 + 60_000, '100.5', '101.5', '15', true));
    expect(bars).toHaveLength(4);
    expect(bars[3]).toMatchObject({ time: T0, open: 100, high: 101.5, low: 100, close: 101.5, volume: 27.5 });
    expect(bars[3]?.forming).toBeUndefined();

    // Stale trade inside the closed 2m bucket never rewrites closed history.
    mock.emitMessage(1, trade(T0 + 3000, '90', '10', 4));
    expect(bars).toHaveLength(4);

    // New trades in the next 2m bucket resume trade-derived forming updates.
    mock.emitMessage(1, trade(T0 + 120_000 + 1000, '102', '1', 5));
    expect(bars).toHaveLength(5);
    expect(bars[4]).toMatchObject({ time: T0 + 120_000, open: 102, high: 102, low: 102, close: 102, volume: 1, forming: true });
    expect(bars.every((b, i) => i === 0 || b.time >= (bars[i - 1] as Bar).time)).toBe(true);
    unsub();
    expect(mock.sockets[0]?.closed).toBe(true);
    expect(mock.sockets[1]?.closed).toBe(true);
  });

  it('reports an ERROR status instead of LIVE when a venue subscription is rejected', async () => {
    const mock = createMockBridge();
    const adapter = createAdapter('bybit', mock.bridge);
    const statuses: { state: string; detail?: string }[] = [];
    const unsub = adapter.subscribeBars('SIMBTCUSDT', parseTimeframe('1m'), () => undefined, (state, detail) => statuses.push({ state, detail }));
    for (let i = 0; i < 6; i++) await Promise.resolve();
    mock.emitStatus(0, 'OPEN');
    expect(statuses.some((s) => s.state === 'LIVE')).toBe(true);
    mock.emitMessage(0, JSON.stringify({ success: false, ret_msg: 'invalid kline topic', op: 'subscribe' }));
    expect(statuses.some((s) => s.state === 'ERROR' && s.detail?.includes('invalid kline topic'))).toBe(true);
    unsub();
  });
});