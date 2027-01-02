import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { BUILTIN_EXECUTORS, builtinPlugins, STYLE_INPUT_PREFIX } from '../../src/indicators/builtins.js';

function bar(index: number, close: number, volume = 10, down = false): Bar {
  return {
    time: 1_700_000_000_000 + index * 60_000,
    open: close + (down ? 0.5 : -0.5),
    high: close + 1,
    low: close - 1,
    close,
    volume,
  };
}

const linear = [1, 2, 3, 4, 5, 6].map((close, i) => bar(i, close));
const wilderCloses = [10, 12, 11, 13, 12, 14];
const wilder = wilderCloses.map((close, i) => bar(i, close));

function compute(id: string, bars: readonly Bar[], inputs: Record<string, number | boolean | string> = {}) {
  const executor = BUILTIN_EXECUTORS.find((candidate) => candidate.plugin.id === id);
  if (!executor) throw new Error(`Missing built-in ${id}`);
  return executor.compute(bars, inputs).plots;
}

const near = (actual: readonly (number | null)[], expected: readonly (number | null)[]) => {
  expect(actual.length).toBe(expected.length);
  for (let i = 0; i < expected.length; i++) {
    const a = actual[i];
    const e = expected[i];
    if (e === null) expect(a).toBeNull();
    else {
      expect(a).not.toBeNull();
      expect(a as number).toBeCloseTo(e as number, 9);
    }
  }
};

describe('built-in indicator golden values', () => {
  it('registers the documented built-ins with editable inputs, styles and categories', () => {
    expect(builtinPlugins().map((p) => p.id)).toEqual([
      'sma', 'ema', 'wma', 'hma', 'vwma', 'vwap', 'session-vwap', 'bollinger', 'keltner', 'donchian', 'supertrend', 'ichimoku', 'rsi', 'macd', 'stochastic', 'stoch-rsi', 'cci', 'williams-r', 'roc', 'adx', 'atr', 'obv', 'mfi', 'volume',
    ]);
    expect(builtinPlugins().every((p) => p.styles.length > 0)).toBe(true);
    expect(builtinPlugins().every((p) => typeof p.category === 'string' && p.category.length > 0)).toBe(true);
    expect(builtinPlugins().find((p) => p.id === 'sma')?.inputs[0]?.default).toBe(20);
  });

  it('SMA(3) and EMA(3) on closes 1..6', () => {
    near(compute('sma', linear, { period: 3 })[0]?.values ?? [], [null, null, 2, 3, 4, 5]);
    near(compute('ema', linear, { period: 3 })[0]?.values ?? [], [null, null, 2, 3, 4, 5]);
  });

  it('VWAP equals the volume-weighted typical price', () => {
    const bars = [bar(0, 10, 2), bar(1, 20, 2), bar(2, 30, 6)];
    // typical prices equal closes (high-1 / low+1 symmetric); weighted mean = (20 + 40 + 180)/10 = 24
    near(compute('vwap', bars)[0]?.values ?? [], [10, 15, 24]);
    near(compute('vwap', [bar(0, 10, 0)])[0]?.values ?? [], [null]);
  });

  it('Bollinger Bands emit a band plot with population std-dev upper/lower values2', () => {
    const plots = compute('bollinger', linear, { period: 3, stdDev: 1 });
    const band = plots.find((p) => p.kind === 'band');
    expect(band).toBeDefined();
    const sd = Math.sqrt(2 / 3);
    near(band?.values ?? [], [null, null, 2 + sd, 3 + sd, 4 + sd, 5 + sd]);
    near(band?.values2 ?? [], [null, null, 2 - sd, 3 - sd, 4 - sd, 5 - sd]);
    near(plots.find((p) => p.id === 'bollinger-basis')?.values ?? [], [null, null, 2, 3, 4, 5]);
  });

  it('RSI uses Wilder smoothing with analytically known values', () => {
    near(compute('rsi', wilder, { period: 3 })[0]?.values ?? [], [
      null, null, null, 80, 100 - 100 / 2.6, 100 - 100 / 4.4,
    ]);
  });

  it('MACD emits macd, signal and histogram plots', () => {
    const plots = compute('macd', linear, { fast: 2, slow: 3, signal: 2 });
    near(plots.find((p) => p.id === 'macd')?.values ?? [], [null, null, 0.5, 0.5, 0.5, 0.5]);
    near(plots.find((p) => p.id === 'macd-signal')?.values ?? [], [null, null, null, 0.5, 0.5, 0.5]);
    near(plots.find((p) => p.id === 'macd-histogram')?.values ?? [], [null, null, null, 0, 0, 0]);
    expect(plots.find((p) => p.id === 'macd-histogram')?.kind).toBe('histogram');
  });

  it('ATR uses true range and Wilder smoothing', () => {
    const bars = [bar(0, 10), { ...bar(1, 12), low: 8, high: 14 }, bar(2, 11), bar(3, 13)];
    // TR[0]=2, TR[1]=max(6, 4, 2)=6, TR[2]=max(2, 0, 2)=2, TR[3]=max(2, 3, 1)=3
    const seed = (2 + 6 + 2) / 3;
    near(compute('atr', bars, { period: 3 })[0]?.values ?? [], [null, null, seed, (seed * 2 + 3) / 3]);
  });

  it('Stochastic %K/%D over highest high / lowest low', () => {
    const plots = compute('stochastic', linear, { kPeriod: 3, dPeriod: 2 });
    near(plots.find((p) => p.id === 'stochastic-k')?.values ?? [], [null, null, 75, 75, 75, 75]);
    near(plots.find((p) => p.id === 'stochastic-d')?.values ?? [], [null, null, null, 75, 75, 75]);
  });

  it('Volume splits up and down bars into coloured histograms', () => {
    const bars = [bar(0, 10, 5, false), bar(1, 9, 7, true), bar(2, 12, 3, false)];
    const plots = compute('volume', bars);
    near(plots.find((p) => p.id === 'volume-up')?.values ?? [], [5, null, 3]);
    near(plots.find((p) => p.id === 'volume-down')?.values ?? [], [null, 7, null]);
  });

  it('honours editable style overrides', () => {
    const plots = compute('sma', linear, { period: 3, [`${STYLE_INPUT_PREFIX}line`]: '#123456' });
    expect(plots[0]?.color).toBe('#123456');
  });
});

const longSeries = Array.from({ length: 140 }, (_, i) =>
  bar(i, 100 + Math.sin(i / 5) * 8 + i * 0.15 + ((i * 7) % 5), 10 + ((i * 13) % 23), i % 3 === 0));

describe('incremental equals batch within 1e-9', () => {
  for (const plugin of builtinPlugins()) {
    it(`${plugin.id}: appending one bar leaves prior values unchanged`, () => {
      const inputs = Object.fromEntries(plugin.inputs.map((input) => [input.key, input.default]));
      const prefix = longSeries.slice(0, 110);
      const full = [...prefix, ...longSeries.slice(110, 140)];
      const before = compute(plugin.id, prefix, inputs);
      const after = compute(plugin.id, full, inputs);
      expect(after.length).toBe(before.length);
      for (let p = 0; p < before.length; p++) {
        const prev = before[p] as (typeof before)[number];
        const next = after[p] as (typeof after)[number];
        for (let i = 0; i < prev.values.length; i++) {
          const a = prev.values[i];
          const b = next.values[i];
          if (a === null || b === null) expect(a).toBe(b);
          else expect(Math.abs(a - b)).toBeLessThanOrEqual(1e-9 * Math.max(1, Math.abs(a)));
        }
        if (prev.values2 && next.values2) {
          for (let i = 0; i < prev.values2.length; i++) {
            const a = prev.values2[i];
            const b = next.values2[i];
            if (a === null || b === null) expect(a).toBe(b);
            else expect(Math.abs(a - b)).toBeLessThanOrEqual(1e-9 * Math.max(1, Math.abs(a)));
          }
        }
      }
    });
  }
});
